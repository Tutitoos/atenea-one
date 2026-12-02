// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Incorporación del dispositivo sin transmitir sus claves privadas.
use atenea_crypto::hex;
use atenea_identity::DeviceBundle;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `https` siempre; `http` solo hacia loopback o con `--insecure-http` (laboratorio). El token de
/// enrolamiento y la topología no deben viajar en claro por una red real.
fn base_url(url: &str, insecure_http: bool) -> Result<&str, String> {
    let uri: ureq::http::Uri = url.parse().map_err(|_| "URL inválida")?;
    let loopback = uri.host().is_some_and(|h| {
        h == "localhost"
            || h.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if !(uri.scheme_str() == Some("https")
        || (uri.scheme_str() == Some("http") && (loopback || insecure_http)))
        || uri.host().is_none()
        || uri.authority().is_some_and(|a| a.as_str().contains('@'))
        || uri.query().is_some()
        || url.contains('#')
    {
        return Err("se exige una URL https (http solo en loopback o con --insecure-http) sin credenciales, query ni fragmento".into());
    }
    Ok(url.trim_end_matches('/'))
}

fn bundle(dir: &Path) -> Result<DeviceBundle, String> {
    let bytes = std::fs::read(dir.join("bundle.bin")).map_err(|e| format!("bundle.bin: {e}"))?;
    let bundle = DeviceBundle::parse(&bytes).map_err(|_| "bundle.bin inválido")?;
    bundle
        .verify()
        .map_err(|_| "prueba de posesión del bundle inválida")?;
    Ok(bundle)
}

/// `insecure_http` del `agent.toml` de la red (solo laboratorio); falso si no hay fichero.
fn config_insecure_http(dir: &Path) -> Result<bool, String> {
    let config = dir.join("agent.toml");
    if !config.exists() {
        return Ok(false);
    }
    let text =
        std::fs::read_to_string(&config).map_err(|e| format!("{}: {e}", config.display()))?;
    let table: toml::Table = toml::from_str(&text).map_err(|e| format!("agent.toml: {e}"))?;
    Ok(table
        .get("sync")
        .and_then(|s| s.get("insecure_http"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false))
}

/// Respuesta del control plane a una petición firmada.
pub struct Reply {
    pub status: u16,
    pub body: String,
}

/// Petición con la firma `AtDevice` que usa el agente. `path` incluye la query y `body` va tal cual firmado.
/// El cuerpo de la respuesta se limita a 1 MiB.
pub fn signed(
    url: &str,
    device: &str,
    dir: &Path,
    method: &str,
    path: &str,
    body: &[u8],
) -> Result<Reply, String> {
    let url = format!("{}{path}", base_url(url, config_insecure_http(dir)?)?);
    let uri: ureq::http::Uri = url.parse().map_err(|_| "URL inválida")?;
    let key = crate::issue::read_seed(&dir.join("identity.key"))?;
    let id = hex::decode::<16>(&device.replace('-', "")).ok_or("id del dispositivo inválido")?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let mut nonce = [0; 16];
    nonce.copy_from_slice(&atenea_identity::generate_seed()[..16]);
    let auth = atenea_identity::api_auth::sign_request(
        &key,
        id,
        method,
        uri.path_and_query().ok_or("URL inválida")?.as_str(),
        body,
        ts,
        nonce,
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut request = ureq::http::Request::builder()
        .method(method)
        .uri(&url)
        .header("Authorization", &auth);
    if !body.is_empty() {
        request = request.header("Content-Type", "application/json");
    }
    let request = request.body(body).map_err(|e| e.to_string())?;
    let mut response = agent
        .run(request)
        .map_err(|e| format!("no se pudo contactar con el servidor: {e}"))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(1 << 20)
        .read_to_string()
        .unwrap_or_default();
    Ok(Reply { status, body })
}

/// Retira el dispositivo con la misma firma de petición que usa el agente.
pub fn leave(url: &str, device: &str, dir: &Path) -> Result<(), String> {
    let reply = signed(url, device, dir, "POST", "/api/v1/device/leave", b"")?;
    if reply.status != 200 {
        return Err(format!(
            "el servidor rechazó la revocación (HTTP {})",
            reply.status
        ));
    }
    Ok(())
}

fn http_error(status: u16, body: &str) -> String {
    let code = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error")?.get("code")?.as_str().map(str::to_owned));
    match (status, code.as_deref()) {
        (401, Some("invalid_token")) => "token inválido, caducado o ya utilizado".into(),
        (404, _) => "no encontrado: si es una solicitud de unión, la red no admite solicitudes; pide un código con token al administrador".into(),
        (429, Some("too_many_pending")) => "la red tiene demasiadas solicitudes pendientes; avisa a su administrador".into(),
        (401, _) => "enrolamiento no autorizado".into(),
        (403, _) => "enrolamiento denegado".into(),
        (409, _) => "conflicto: dispositivo o claves ya registrados, o red sin capacidad".into(),
        (429, _) => "demasiadas peticiones; inténtalo más tarde".into(),
        (400 | 422, _) => "solicitud de enrolamiento inválida".into(),
        (500..=599, _) => "control plane no disponible".into(),
        _ => format!("respuesta HTTP inesperada: {status}"),
    }
}

#[derive(Deserialize)]
struct Enrolled {
    device_id: String,
    network_id: String,
    status: String,
}

/// Resultado de registrar el dispositivo en el servidor.
pub struct Registered {
    pub device_id: String,
    pub network_id: String,
    pub status: String,
}

/// Error de `register`; `accepted` indica que el servidor ya respondió 201 (hay estado remoto).
pub struct RegisterError {
    pub message: String,
    pub accepted: bool,
}

fn rejected(message: impl Into<String>) -> RegisterError {
    RegisterError {
        message: message.into(),
        accepted: false,
    }
}

/// `POST {url}{path}` con el bundle público de `dir`. `token` solo viaja en el cuerpo de la petición.
pub fn register(
    url: &str,
    path: &str,
    token: Option<&str>,
    dir: &Path,
    name: Option<&str>,
    insecure_http: bool,
) -> Result<Registered, RegisterError> {
    let url = format!("{}{path}", base_url(url, insecure_http).map_err(rejected)?);
    let bundle = bundle(dir).map_err(rejected)?;
    // Sin --name: el nombre del sistema, que el control plane mantiene al día mientras nadie lo
    // fije a mano (ADR-012).
    let (name, auto) = match name {
        Some(name) => (name.to_string(), false),
        None => (
            crate::names::system_name()
                .ok_or_else(|| rejected("no se pudo leer el nombre del sistema: indica --name"))?,
            true,
        ),
    };
    let mut body = serde_json::json!({"bundle": hex::encode(&bundle.encode()), "name": name, "config_v3": true});
    if let Some(token) = token {
        body["token"] = token.into();
    }
    if auto {
        body["name_auto"] = true.into();
    }
    let body = body.to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(&url)
        .header("Content-Type", "application/json")
        .send(&body)
        .map_err(|_| rejected("no se pudo contactar con el control plane"))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(16384)
        .read_to_string()
        .map_err(|_| rejected("respuesta ilegible o demasiado grande"))?;
    if status != 201 {
        return Err(rejected(http_error(status, &text)));
    }
    serde_json::from_str::<Enrolled>(&text)
        .map(|e| Registered {
            device_id: e.device_id,
            network_id: e.network_id,
            status: e.status,
        })
        .map_err(|_| RegisterError {
            message: "respuesta de enrolamiento inválida".into(),
            accepted: true,
        })
}

pub fn enroll(
    url: &str,
    token: &str,
    dir: &Path,
    name: Option<&str>,
    insecure_http: bool,
) -> Result<(), String> {
    let enrolled = register(url, "/api/v1/enroll", Some(token), dir, name, insecure_http)
        .map_err(|e| e.message)?;
    println!(
        "device_id={}\nnetwork_id={}\nstatus={}",
        enrolled.device_id, enrolled.network_id, enrolled.status
    );
    Ok(())
}

/// `[coordinator]` del `agent.toml`. Su origen es el bloque de conectividad del código de
/// unión (ADR-018) o, con prioridad, `--stun-host`/`--relay-ca`: quien ejecuta el comando manda, nunca el servidor.
/// La URL es la del propio código.
pub struct Coordinator {
    stun: [String; 2],
    relay_ca: Option<PathBuf>,
}

impl Coordinator {
    /// `stun_host`: nombre o IPv4 sin puerto; el agente exige los dos puertos del mismo servidor (3478 y 3479).
    pub fn new(stun_host: &str, relay_ca: Option<PathBuf>) -> Result<Self, String> {
        // Misma regla que el bloque del código de unión: no pueden divergir.
        if !atenea_identity::join_code::valid_stun_host(stun_host) {
            return Err("--stun-host: se espera un nombre o una IPv4 sin puerto".into());
        }
        if let Some(ca) = &relay_ca {
            if !ca.is_absolute() {
                return Err(
                    "--relay-ca: debe ser una ruta absoluta (el servicio no hereda tu directorio)"
                        .into(),
                );
            }
            if !ca.is_file() {
                return Err(format!("--relay-ca: {} no es un fichero", ca.display()));
            }
        }
        Ok(Self {
            stun: [format!("{stun_host}:3478"), format!("{stun_host}:3479")],
            relay_ca,
        })
    }

    /// Desde el bloque del código de unión (ADR-018). El host ya lo validó el formato del código.
    pub fn from_code(c: &atenea_identity::join_code::Connectivity) -> Self {
        Self {
            stun: [
                format!("{}:3478", c.stun_host),
                format!("{}:3479", c.stun_host),
            ],
            relay_ca: None,
        }
    }

    /// Fija la CA ya descargada y verificada: el código lleva su hash, nunca una ruta.
    pub fn with_relay_ca(mut self, path: PathBuf) -> Self {
        self.relay_ca = Some(path);
        self
    }
}

/// Un único certificado PEM → (PEM canónico, SHA-256 del DER). El PEM se re-emite a partir del DER, de modo que lo que
/// se escribe en disco es exactamente lo que se hasheó. Es la misma lógica que `RelayCa::from_pem` del control plane.
///
/// shortcut: solo se comprueba que el DER sea una secuencia íntegra, no que sea un X.509 válido (el agente lo valida
/// al cargarlo como raíz del relay); subir si el CLI llegara a usar la CA para algo más que fijar su ruta.
pub fn relay_ca_from_pem(text: &str) -> Result<(String, [u8; 32]), &'static str> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    const ONE: &str = "debe contener exactamente un certificado PEM";
    if text.matches(BEGIN).count() != 1 || text.matches(END).count() != 1 {
        return Err(ONE);
    }
    let (_, rest) = text.split_once(BEGIN).ok_or(ONE)?;
    let (body, _) = rest.split_once(END).ok_or(ONE)?;
    let body: String = body.split_whitespace().collect();
    let der = STANDARD.decode(body).map_err(|_| "no es base64 válido")?;
    if !der_sequence(&der) {
        return Err("no es un certificado DER íntegro");
    }
    let mut pem = format!("{BEGIN}\n");
    for line in STANDARD.encode(&der).as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).expect("base64 es ASCII"));
        pem.push('\n');
    }
    pem.push_str(END);
    pem.push('\n');
    Ok((pem, Sha256::digest(&der).into()))
}

/// `SEQUENCE` DER con la longitud declarada igual a los bytes que hay (forma corta o larga de hasta 4 bytes).
fn der_sequence(der: &[u8]) -> bool {
    let [0x30, first, rest @ ..] = der else {
        return false;
    };
    let (len, header) = if *first < 0x80 {
        (usize::from(*first), 2)
    } else {
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 4 || rest.len() < n {
            return false;
        }
        (
            rest[..n]
                .iter()
                .fold(0usize, |a, b| (a << 8) | usize::from(*b)),
            2 + n,
        )
    };
    len > 0 && der.len() == header + len
}

/// Descarga la CA del relay de `GET {url}/api/v1/relay-ca` y **solo la acepta si su SHA-256 (del DER) coincide con el
/// del código de unión**: la confianza sigue anclada en el canal del código, no en lo que el servidor sirva después.
/// Devuelve el PEM canónico; no escribe nada.
pub fn fetch_relay_ca(
    url: &str,
    expected: &[u8; 32],
    insecure_http: bool,
) -> Result<String, String> {
    let url = format!("{}/api/v1/relay-ca", base_url(url, insecure_http)?);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(&url)
        .call()
        .map_err(|_| "no se pudo contactar con el control plane para descargar la CA del relay")?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!(
            "el servidor no sirve la CA del relay (HTTP {status}); no se une a la red"
        ));
    }
    let text = response
        .body_mut()
        .with_config()
        .limit(16384)
        .read_to_string()
        .map_err(|_| "la CA del relay es ilegible o demasiado grande")?;
    let (pem, hash) =
        relay_ca_from_pem(&text).map_err(|e| format!("la CA del relay no es válida: {e}"))?;
    if &hash != expected {
        return Err(
            "la CA que sirve el servidor no coincide con el hash (SHA-256) del código: no se une a la red"
                .into(),
        );
    }
    Ok(pem)
}

/// Genera el `agent.toml` de una red con la raíz fijada por quien llama (nunca por el servidor).
#[allow(clippy::too_many_arguments)]
pub fn pinned_config(
    url: &str,
    network_id: &str,
    root_anchor: &str,
    dir: &Path,
    out: &Path,
    interface: &str,
    port: u16,
    ipc_socket: &Path,
    status_socket: &Path,
    status_gid: Option<u32>,
    insecure_http: bool,
    coordinator: Option<&Coordinator>,
) -> Result<(), String> {
    let join = Join {
        url: url.into(),
        network_id: network_id.into(),
        root_anchor: root_anchor.into(),
    };
    let args = AgentConfigArgs {
        join: String::new(),
        dir: dir.into(),
        out: out.into(),
        interface: interface.into(),
        listen: std::net::SocketAddr::from(([0, 0, 0, 0], port)),
        handshake_cookie_threshold_per_second: std::num::NonZeroU32::new(100).expect("no cero"),
        state_dir: None,
        config_file: None,
        ipc_socket: Some(ipc_socket.into()),
        advertise_routes: Vec::new(),
        status_socket: Some(status_socket.into()),
        status_gid,
        insecure_http,
        stun_host: None,
        relay_ca_sha256: None,
    };
    let mut table: toml::Table = toml::from_str(&render(&join, &args, &bundle(dir)?.device_id)?)
        .map_err(|e| e.to_string())?;
    let net = network_id.replace('-', "");
    hex::decode::<16>(&net).ok_or("network_id inválido")?;
    table.insert("resolver_owner".into(), net[24..].into());
    if let Some(c) = coordinator {
        insert_coordinator(&mut table, url, c, insecure_http)?;
    }
    crate::issue::write_secret(out, &toml::to_string(&table).map_err(|e| e.to_string())?)
}

/// Añade `[coordinator]` al `agent.toml`; lo comparten `network join` (Unix) y `agent-config` (Windows incluido).
fn insert_coordinator(
    table: &mut toml::Table,
    url: &str,
    c: &Coordinator,
    insecure_http: bool,
) -> Result<(), String> {
    let mut section = toml::Table::new();
    section.insert("url".into(), url.into());
    section.insert(
        "stun".into(),
        toml::Value::Array(c.stun.iter().cloned().map(toml::Value::String).collect()),
    );
    if let Some(ca) = &c.relay_ca {
        section.insert(
            "relay_ca_file".into(),
            ca.to_str().ok_or("ruta no UTF-8")?.into(),
        );
    }
    if insecure_http {
        section.insert("insecure_http".into(), true.into());
    }
    table.insert("coordinator".into(), toml::Value::Table(section));
    Ok(())
}

#[derive(Deserialize)]
struct Join {
    url: String,
    network_id: String,
    root_anchor: String,
}

fn parse_join(text: &str, insecure_http: bool) -> Result<Join, String> {
    let join: Join = serde_json::from_str(text).map_err(|_| "join: JSON inválido")?;
    base_url(&join.url, insecure_http)?;
    let network = join.network_id.replace('-', "");
    hex::decode::<16>(&network).ok_or("join.network_id: UUID o 32 dígitos hex requeridos")?;
    hex::decode::<32>(&join.root_anchor).ok_or("join.root_anchor: se esperan 64 dígitos hex")?;
    Ok(Join {
        network_id: network,
        ..join
    })
}

#[derive(clap::Args)]
pub struct AgentConfigArgs {
    #[arg(long)]
    join: String,
    #[arg(long)]
    dir: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value = "atenea0")]
    interface: String,
    #[arg(long, default_value = "0.0.0.0:51820")]
    listen: std::net::SocketAddr,
    /// INIT con MAC1 válido por segundo antes de exigir cookie; siempre positivo.
    #[arg(long, default_value = "100")]
    handshake_cookie_threshold_per_second: std::num::NonZeroU32,
    #[arg(long)]
    state_dir: Option<PathBuf>,
    #[arg(long)]
    config_file: Option<PathBuf>,
    #[arg(long)]
    ipc_socket: Option<PathBuf>,
    /// Solicita una subred privada (repetible, máximo ocho); requiere aprobación administrativa.
    #[arg(long = "advertise-route")]
    advertise_routes: Vec<String>,
    /// Socket opcional de solo lectura, distinto del socket de control.
    #[arg(long)]
    status_socket: Option<PathBuf>,
    /// Grupo numérico autorizado a consultar el socket de estado.
    #[arg(long, requires = "status_socket")]
    status_gid: Option<u32>,
    /// Solo laboratorio: acepta una URL `http://` que no sea loopback y la deja anotada en el TOML.
    #[arg(long)]
    insecure_http: bool,
    /// Servidor STUN/relay (nombre o IPv4 sin puerto): escribe `[coordinator]` con los puertos 3478 y 3479.
    /// Sin él el agente no hace rendezvous, STUN ni relay (es el `stun_host` del código de unión, ADR-018).
    #[arg(long)]
    stun_host: Option<String>,
    /// SHA-256 (hex del DER) de la CA del relay, del código de unión. Descarga `GET /api/v1/relay-ca` y solo la
    /// acepta si el hash coincide; se guarda en `--dir/relay-ca.pem`. Sin él, el relay usa una CA pública.
    #[arg(long, requires = "stun_host")]
    relay_ca_sha256: Option<String>,
}

fn render(join: &Join, args: &AgentConfigArgs, device: &[u8; 16]) -> Result<String, String> {
    let mut table = toml::Table::new();
    for (key, value) in [
        ("interface", args.interface.clone()),
        ("listen", args.listen.to_string()),
        ("network_id", join.network_id.clone()),
        ("device_id", hex::encode(device)),
        ("trust_anchor", join.root_anchor.clone()),
    ] {
        table.insert(key.into(), value.into());
    }
    table.insert(
        "handshake_cookie_threshold_per_second".into(),
        i64::from(args.handshake_cookie_threshold_per_second.get()).into(),
    );
    for (key, path) in [
        ("noise_key_file", args.dir.join("noise.key")),
        ("identity_key_file", args.dir.join("identity.key")),
        (
            "state_dir",
            args.state_dir
                .clone()
                .unwrap_or_else(|| args.dir.join("state")),
        ),
        (
            "config_file",
            args.config_file
                .clone()
                .unwrap_or_else(|| args.dir.join("config.bin")),
        ),
        (
            "ipc_socket",
            args.ipc_socket.clone().unwrap_or_else(|| {
                if cfg!(windows) {
                    PathBuf::from(r"\\.\pipe\atenea-control")
                } else {
                    args.dir.join("agent.sock")
                }
            }),
        ),
    ] {
        table.insert(key.into(), path.to_str().ok_or("ruta no UTF-8")?.into());
    }
    table.insert(
        "advertise_routes".into(),
        toml::Value::Array(
            args.advertise_routes
                .iter()
                .cloned()
                .map(toml::Value::String)
                .collect(),
        ),
    );
    if let Some(path) = &args.status_socket {
        table.insert(
            "status_socket".into(),
            path.to_str().ok_or("ruta no UTF-8")?.into(),
        );
    }
    if let Some(gid) = args.status_gid {
        table.insert("status_gid".into(), i64::from(gid).into());
    }
    let mut sync = toml::Table::new();
    sync.insert("url".into(), join.url.clone().into());
    if args.insecure_http {
        sync.insert("insecure_http".into(), true.into());
    }
    table.insert("sync".into(), toml::Value::Table(sync));
    toml::to_string(&table).map_err(|e| format!("TOML: {e}"))
}

pub fn agent_config(mut args: AgentConfigArgs) -> Result<(), String> {
    let text = if args.join.trim_start().starts_with('{') {
        args.join.clone()
    } else {
        std::fs::read_to_string(&args.join).map_err(|e| format!("join: {e}"))?
    };
    let join = parse_join(&text, args.insecure_http)?;
    args.dir = std::fs::canonicalize(&args.dir).map_err(|e| format!("dir: {e}"))?;
    let bundle = bundle(&args.dir)?;
    let mut table: toml::Table =
        toml::from_str(&render(&join, &args, &bundle.device_id)?).map_err(|e| e.to_string())?;
    // Todo lo que puede fallar sin tocar el disco va antes de escribir nada.
    let mut coordinator = args
        .stun_host
        .as_deref()
        .map(|host| Coordinator::new(host, None))
        .transpose()?;
    let ca = match args.relay_ca_sha256.as_deref() {
        Some(hash) => {
            let hash = hex::decode::<32>(hash)
                .ok_or("--relay-ca-sha256: se esperan 64 dígitos hex (SHA-256 del DER de la CA)")?;
            Some(fetch_relay_ca(&join.url, &hash, args.insecure_http)?)
        }
        None => None,
    };
    if args.out.exists() {
        return Err(format!("{}: ya existe", args.out.display()));
    }
    if let (Some(c), Some(pem)) = (coordinator.as_mut(), ca) {
        // La CA verificada queda junto a las claves del dispositivo, con permisos privados.
        let path = args.dir.join("relay-ca.pem");
        crate::issue::write_secret(&path, pem.trim_end())?;
        c.relay_ca = Some(path);
    }
    if let Some(c) = &coordinator {
        insert_coordinator(&mut table, &join.url, c, args.insecure_http)?;
    }
    crate::issue::write_secret(
        &args.out,
        &toml::to_string(&table).map_err(|e| e.to_string())?,
    )
}

#[cfg(test)]
#[path = "../../../crates/core/src/config.rs"]
#[allow(dead_code)]
pub(crate) mod agent_config_contract;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn join_and_generated_toml_match_agent() {
        let input = format!(
            r#"{{"url":"https://example.test","network_id":"00112233-4455-6677-8899-aabbccddeeff","root_anchor":"{}","token":"NO_GUARDAR"}}"#,
            "01".repeat(32)
        );
        let join = parse_join(&input, false).unwrap();
        let mut args = AgentConfigArgs {
            join: input,
            dir: "/tmp/device".into(),
            out: "unused".into(),
            interface: "atenea0".into(),
            listen: "0.0.0.0:51820".parse().unwrap(),
            handshake_cookie_threshold_per_second: std::num::NonZeroU32::new(7).unwrap(),
            state_dir: None,
            config_file: None,
            ipc_socket: None,
            advertise_routes: vec!["192.168.10.0/24".into(), "fd12:3456::/32".into()],
            status_socket: Some(
                if cfg!(windows) {
                    r"\\.\pipe\atenea-status"
                } else {
                    "/run/atenea/status.sock"
                }
                .into(),
            ),
            status_gid: Some(545),
            insecure_http: false,
            stun_host: None,
            relay_ca_sha256: None,
        };
        let text = render(&join, &args, &[2; 16]).unwrap();
        let cfg = agent_config_contract::Config::parse(&text).unwrap();
        assert_eq!(cfg.trust_anchor, [1; 32]);
        assert_eq!(cfg.device_id, [2; 16]);
        assert_eq!(cfg.advertise_routes, args.advertise_routes);
        assert_eq!(cfg.status_socket, args.status_socket);
        assert_eq!(cfg.status_gid, Some(545));
        assert_eq!(cfg.handshake_cookie_threshold_per_second.get(), 7);
        assert_eq!(cfg.sync.unwrap().interval_secs, 60);
        assert!(!text.contains("NO_GUARDAR"));
        args.advertise_routes.clear();
        args.status_socket = None;
        args.status_gid = None;
        args.handshake_cookie_threshold_per_second = std::num::NonZeroU32::new(100).unwrap();
        let default_text = render(&join, &args, &[2; 16]).unwrap();
        let defaults = agent_config_contract::Config::parse(&default_text).unwrap();
        assert!(defaults.advertise_routes.is_empty());
        assert!(defaults.status_socket.is_none());
        assert!(defaults.status_gid.is_none());
        assert_eq!(defaults.handshake_cookie_threshold_per_second.get(), 100);
        assert!(parse_join("{}", false).is_err());
        assert!(
            parse_join(
                &args
                    .join
                    .replace("https://example.test", "ftp://example.test"),
                false
            )
            .is_err()
        );
        let plain = args
            .join
            .replace("https://example.test", "http://198.51.100.7:8080");
        assert!(parse_join(&plain, false).is_err());
        assert!(parse_join(&plain.replace("198.51.100.7", "127.0.0.1"), false).is_ok());
        let join = parse_join(&plain, true).unwrap();
        args.insecure_http = true;
        let text = render(&join, &args, &[2; 16]).unwrap();
        assert!(
            agent_config_contract::Config::parse(&text)
                .unwrap()
                .sync
                .unwrap()
                .insecure_http
        );
    }
    #[test]
    fn errors_never_echo_remote_secrets() {
        assert!(
            http_error(
                401,
                r#"{"error":{"code":"invalid_token","message":"SECRET"}}"#
            )
            .contains("caducado")
        );
        for status in [400, 401, 403, 409, 422, 429, 500, 502, 200] {
            assert!(!http_error(status, "SECRET").contains("SECRET"));
        }
        assert!(http_error(409, "{}").contains("conflicto"));
    }
}

#[cfg(test)]
mod relay_ca_tests {
    use super::*;
    use atenea_identity::join_code::Connectivity;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};

    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";

    /// DER SINTÉTICO (no es X.509): se exige una secuencia íntegra y se calcula su SHA-256.
    fn der() -> Vec<u8> {
        let mut d = vec![0x30, 10, 0x02, 0x01, 0x01, 0x04, 0x05];
        d.extend_from_slice(b"ca-ok");
        d
    }
    fn pem(der: &[u8]) -> String {
        format!("{BEGIN}\n{}\n{END}\n", STANDARD.encode(der))
    }

    #[test]
    fn el_pem_se_reemite_canonico_y_el_hash_es_el_del_der() {
        let (a, hash) = relay_ca_from_pem(&pem(&der())).unwrap();
        assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(der())));
        // Texto antes y después, CRLF y líneas partidas: mismo hash y mismo PEM canónico.
        let b64 = STANDARD.encode(der());
        let sucio = format!(
            "# comentario\r\n{BEGIN}\r\n{}\r\n{}\r\n{END}\r\n\r\nresto\r\n",
            &b64[..4],
            &b64[4..]
        );
        let (b, hash_b) = relay_ca_from_pem(&sucio).unwrap();
        assert_eq!((a.as_str(), hash), (b.as_str(), hash_b));
        assert!(a.starts_with(BEGIN) && a.ends_with(&format!("{END}\n")));
        // Un DER largo se parte en líneas de 64 caracteres como mucho.
        let mut grande = vec![0x30, 0x82, 0x01, 0x00];
        grande.extend(std::iter::repeat_n(7u8, 256));
        let (c, _) = relay_ca_from_pem(&pem(&grande)).unwrap();
        assert!(c.lines().all(|l| l.len() <= 64));
    }

    #[test]
    fn rechaza_lo_que_no_es_un_unico_certificado_integro() {
        let ok = pem(&der());
        for malo in [
            String::new(),
            "sin pem".to_owned(),
            format!("{ok}{ok}"),
            format!("{BEGIN}\nno es base64 !!\n{END}\n"),
            format!("{BEGIN}\n{END}\n"),
            format!("{END}\n{BEGIN}\nAAAA\n"),
            pem(&[0x31, 3, 1, 2, 3]),
            pem(&[0x30, 5, 1, 2, 3]),
            pem(&[0x30, 2, 1, 2, 3]),
            pem(&[0x30, 0]),
            pem(&[0x30, 0x80, 1, 2]),
            pem(&[0x30, 0x85, 0, 0, 0, 0, 1]),
            pem(&[0x30]),
        ] {
            assert!(relay_ca_from_pem(&malo).is_err(), "{malo:?}");
        }
    }

    #[test]
    fn el_stun_del_codigo_se_convierte_en_los_dos_puertos_y_la_ca_se_fija_aparte() {
        let c = Coordinator::from_code(&Connectivity {
            stun_host: "stun.example.test".into(),
            relay_ca_sha256: Some([9; 32]),
        });
        assert_eq!(
            c.stun,
            [
                "stun.example.test:3478".to_string(),
                "stun.example.test:3479".to_string()
            ]
        );
        // El hash del código no es una ruta: la CA solo se fija cuando ya se descargó y verificó.
        assert_eq!(c.relay_ca, None);
        let c = c.with_relay_ca(PathBuf::from("/var/lib/atenea/ca.pem"));
        assert_eq!(c.relay_ca, Some(PathBuf::from("/var/lib/atenea/ca.pem")));
    }
}

#[cfg(test)]
mod agent_config_coordinator_tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};

    // DER SINTÉTICO (no es X.509): una secuencia íntegra basta para el CLI.
    const DER: [u8; 12] = [0x30, 10, 2, 1, 1, 4, 5, b'c', b'a', b'-', b'o', b'k'];

    fn pem() -> String {
        format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            STANDARD.encode(DER)
        )
    }

    /// Servidor HTTP de un solo uso en loopback que responde 200 con `body`; devuelve la URL.
    fn serve(body: String) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        url
    }

    /// Dispositivo y `join.json` sintéticos en un directorio temporal nuevo.
    fn setup(tag: &str, url: &str) -> (PathBuf, String) {
        let root = std::env::temp_dir().join(format!("atenea-cfg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::issue::device_create(&root.join("device")).unwrap();
        let join = format!(
            r#"{{"url":"{url}","network_id":"00112233-4455-6677-8899-aabbccddeeff","root_anchor":"{}"}}"#,
            "01".repeat(32)
        );
        (root, join)
    }

    fn args(root: &Path, join: String, stun: Option<&str>, sha: Option<String>) -> AgentConfigArgs {
        AgentConfigArgs {
            join,
            dir: root.join("device"),
            out: root.join("agent.toml"),
            interface: "atenea0".into(),
            listen: "0.0.0.0:51820".parse().unwrap(),
            handshake_cookie_threshold_per_second: std::num::NonZeroU32::new(100).unwrap(),
            state_dir: None,
            config_file: None,
            ipc_socket: None,
            advertise_routes: Vec::new(),
            status_socket: None,
            status_gid: None,
            insecure_http: false,
            stun_host: stun.map(str::to_owned),
            relay_ca_sha256: sha,
        }
    }

    #[test]
    fn sin_stun_host_no_hay_coordinator() {
        let (root, join) = setup("sin", "https://panel.example.org");
        agent_config(args(&root, join, None, None)).unwrap();
        let text = std::fs::read_to_string(root.join("agent.toml")).unwrap();
        assert!(!text.contains("[coordinator]"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stun_host_escribe_coordinator_con_los_dos_puertos() {
        let (root, join) = setup("stun", "https://panel.example.org");
        agent_config(args(&root, join, Some("stun.example.org"), None)).unwrap();
        let text = std::fs::read_to_string(root.join("agent.toml")).unwrap();
        // El contrato del agente valida la sección (dos puertos del mismo servidor, URL permitida).
        agent_config_contract::Config::parse(&text).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let c = table["coordinator"].as_table().unwrap();
        assert_eq!(c["url"].as_str(), Some("https://panel.example.org"));
        assert_eq!(
            c["stun"].as_array().unwrap(),
            &["stun.example.org:3478", "stun.example.org:3479"].map(toml::Value::from)
        );
        assert!(!c.contains_key("relay_ca_file"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn la_ca_se_acepta_solo_con_el_hash_del_codigo() {
        let hash = hex::encode(&<[u8; 32]>::from(Sha256::digest(DER)));
        let url = serve(pem());
        let (root, join) = setup("ca", &url);
        agent_config(args(&root, join, Some("198.51.100.7"), Some(hash))).unwrap();
        let ca = root.join("device").join("relay-ca.pem");
        assert_eq!(
            std::fs::read_to_string(&ca).unwrap().trim_end(),
            pem().trim_end()
        );
        let text = std::fs::read_to_string(root.join("agent.toml")).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let c = table["coordinator"].as_table().unwrap();
        assert_eq!(
            c["relay_ca_file"].as_str().unwrap(),
            std::fs::canonicalize(&ca).unwrap().to_str().unwrap()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn entradas_invalidas_se_rechazan_sin_tocar_el_disco() {
        // CA con otro hash: el servidor no manda.
        let url = serve(pem());
        let (root, join) = setup("mal", &url);
        let e = agent_config(args(
            &root,
            join.clone(),
            Some("198.51.100.7"),
            Some("ab".repeat(32)),
        ))
        .unwrap_err();
        assert!(e.contains("no coincide"), "{e}");
        // Host STUN con puerto y hash que no es hex.
        for (stun, sha) in [
            ("host:3478", None),
            ("198.51.100.7", Some("xyz".to_owned())),
        ] {
            assert!(agent_config(args(&root, join.clone(), Some(stun), sha)).is_err());
        }
        assert!(!root.join("agent.toml").exists());
        assert!(!root.join("device").join("relay-ca.pem").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
