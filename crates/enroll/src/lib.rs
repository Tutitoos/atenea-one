// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Alta del dispositivo sin transmitir sus claves privadas. Sin consola, sin `clap` y sin elevación:
//! lo usan la CLI y el cliente móvil.
pub mod admin;
mod files;
mod info;
mod panel;
mod publish;
// Mismo código que el agente: el nombre del sistema se lee igual al enrolar y al informar.
#[path = "../../core/src/names.rs"]
mod names;

pub use files::{device_create, read_seed, seal_existing, write_new, write_secret};
pub use info::{CodeInfo, ConnectivityInfo, State, code_info, server_of, state_from_status, uuid};
pub use panel::{panel_url, service_url, valid_uuid};
pub use publish::set_publish;

use atenea_one_crypto::hex;
use atenea_one_identity::DeviceBundle;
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

pub fn bundle(dir: &Path) -> Result<DeviceBundle, String> {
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
    let key = read_seed(&dir.join("identity.key"))?;
    let id = hex::decode::<16>(&device.replace('-', "")).ok_or("id del dispositivo inválido")?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let mut nonce = [0; 16];
    nonce.copy_from_slice(&atenea_one_identity::generate_seed()[..16]);
    let auth = atenea_one_identity::api_auth::sign_request(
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
            names::system_name()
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

/// `[coordinator]` del `agent.toml`. Su origen es el bloque de conectividad del código de
/// unión (ADR-018) o, con prioridad, `--stun-host`/`--relay-ca`: quien ejecuta el comando manda, nunca el servidor.
/// La URL es la del propio código.
pub struct Coordinator {
    pub stun: [String; 2],
    pub relay_ca: Option<PathBuf>,
}

impl Coordinator {
    /// `stun_host`: nombre o IPv4 sin puerto; el agente exige los dos puertos del mismo servidor (3478 y 3479).
    pub fn new(stun_host: &str, relay_ca: Option<PathBuf>) -> Result<Self, String> {
        // Misma regla que el bloque del código de unión: no pueden divergir.
        if !atenea_one_identity::join_code::valid_stun_host(stun_host) {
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
    pub fn from_code(c: &atenea_one_identity::join_code::Connectivity) -> Self {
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
    let b64 = STANDARD.encode(&der);
    for start in (0..b64.len()).step_by(64) {
        pem.push_str(&b64[start..(start + 64).min(b64.len())]);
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
    let args = ConfigParams {
        dir: dir.into(),
        interface: interface.into(),
        listen: std::net::SocketAddr::from(([0, 0, 0, 0], port)),
        handshake_cookie_threshold_per_second: DEFAULT_COOKIE_THRESHOLD,
        state_dir: None,
        config_file: None,
        ipc_socket: Some(ipc_socket.into()),
        advertise_routes: Vec::new(),
        status_socket: Some(status_socket.into()),
        status_gid,
        insecure_http,
    };
    let mut table: toml::Table = toml::from_str(&render(&join, &args, &bundle(dir)?.device_id)?)
        .map_err(|e| e.to_string())?;
    let net = network_id.replace('-', "");
    hex::decode::<16>(&net).ok_or("network_id inválido")?;
    table.insert("resolver_owner".into(), net[24..].into());
    if let Some(c) = coordinator {
        insert_coordinator(&mut table, url, c, insecure_http)?;
    }
    write_secret(out, &toml::to_string(&table).map_err(|e| e.to_string())?)
}

/// Añade `[coordinator]` al `agent.toml`; lo comparten `network join` (Unix) y `agent-config` (Windows incluido).
pub fn insert_coordinator(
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

/// Código de unión ya validado.
#[derive(Deserialize)]
pub struct Join {
    pub url: String,
    pub network_id: String,
    pub root_anchor: String,
}

pub fn parse_join(text: &str, insecure_http: bool) -> Result<Join, String> {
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

/// Umbral de cookies de handshake por segundo con el que se enrola un dispositivo.
pub const DEFAULT_COOKIE_THRESHOLD: std::num::NonZeroU32 =
    std::num::NonZeroU32::MIN.saturating_add(99);

/// Parámetros del `agent.toml` que no vienen del código de unión.
pub struct ConfigParams {
    pub dir: PathBuf,
    pub interface: String,
    pub listen: std::net::SocketAddr,
    /// INIT con MAC1 válido por segundo antes de exigir cookie; siempre positivo.
    pub handshake_cookie_threshold_per_second: std::num::NonZeroU32,
    pub state_dir: Option<PathBuf>,
    pub config_file: Option<PathBuf>,
    pub ipc_socket: Option<PathBuf>,
    pub advertise_routes: Vec<String>,
    pub status_socket: Option<PathBuf>,
    pub status_gid: Option<u32>,
    /// Solo laboratorio: acepta una URL `http://` que no sea loopback y la deja anotada en el TOML.
    pub insecure_http: bool,
}

pub fn render(join: &Join, args: &ConfigParams, device: &[u8; 16]) -> Result<String, String> {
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
                    PathBuf::from(r"\\.\pipe\atenea-one-control")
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

#[cfg(test)]
mod tests {
    use super::*;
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
    use atenea_one_identity::join_code::Connectivity;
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
        let c = c.with_relay_ca(PathBuf::from("/var/lib/atenea-one/ca.pem"));
        assert_eq!(
            c.relay_ca,
            Some(PathBuf::from("/var/lib/atenea-one/ca.pem"))
        );
    }
}

#[cfg(test)]
mod alta_completa_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    /// Servidor loopback de un solo hilo: guarda cada petición entera y responde con `(estado, cuerpo)` según la ruta.
    fn fake(
        reply: impl Fn(&str) -> (u16, String) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let store = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = s.read(&mut chunk).unwrap_or(0);
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    let Some(end) = text.find("\r\n\r\n") else {
                        if n == 0 {
                            break;
                        }
                        continue;
                    };
                    let length = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap_or(0))
                        })
                        .unwrap_or(0usize);
                    if buf.len() >= end + 4 + length || n == 0 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let (status, body) = reply(text.lines().next().unwrap_or_default());
                store.lock().unwrap().push(text);
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, seen)
    }

    static NEXT: AtomicU32 = AtomicU32::new(0);

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir() -> Dir {
        let d = std::env::temp_dir().join(format!(
            "ae-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    const DEVICE: &str = "11111111-2222-3333-4444-555555555555";
    const NET: &str = "07070707-0707-0707-0707-070707070707";

    #[test]
    fn alta_con_token_y_baja_firmada_contra_un_coordinador_de_mentira() {
        let (url, seen) = fake(|line| {
            if line.contains("/device/leave") {
                (200, "{}".into())
            } else {
                (
                    201,
                    format!(
                        r#"{{"device_id":"{DEVICE}","network_id":"{NET}","status":"pending"}}"#
                    ),
                )
            }
        });
        let d = dir();
        let (_, _, fingerprint) = device_create(&d.0).unwrap();
        let reg = register(
            &url,
            "/api/v1/enroll",
            Some("TOKEN-DE-UN-USO"),
            &d.0,
            Some("Móvil"),
            false,
        )
        .map_err(|e| e.message)
        .unwrap();
        assert_eq!(
            (
                reg.device_id.as_str(),
                reg.network_id.as_str(),
                reg.status.as_str()
            ),
            (DEVICE, NET, "pending")
        );

        let request = seen.lock().unwrap()[0].clone();
        assert!(request.starts_with("POST /api/v1/enroll "), "{request}");
        let body: serde_json::Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["token"], "TOKEN-DE-UN-USO");
        assert_eq!(body["name"], "Móvil");
        // Lo que viaja es el bundle público: el que hay en disco, con su prueba de posesión.
        assert_eq!(body["bundle"], hex::encode(&bundle(&d.0).unwrap().encode()));
        assert!(fingerprint.len() > 8);
        // Ningún fichero del dispositivo guarda el token.
        for entry in std::fs::read_dir(&d.0).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("TOKEN-DE-UN-USO"));
        }

        leave(&url, DEVICE, &d.0).unwrap();
        let request = seen.lock().unwrap()[1].clone();
        assert!(
            request.starts_with("POST /api/v1/device/leave "),
            "{request}"
        );
        assert!(
            request.to_lowercase().contains("authorization: atdevice"),
            "{request}"
        );
    }

    #[test]
    fn un_rechazo_del_servidor_no_cuenta_como_aceptado_y_una_respuesta_rota_si() {
        let d = dir();
        device_create(&d.0).unwrap();
        let (url, _) = fake(|_| {
            (
                401,
                r#"{"error":{"code":"invalid_token","message":"SECRETO"}}"#.into(),
            )
        });
        let e = register(&url, "/api/v1/enroll", Some("t"), &d.0, Some("m"), false)
            .err()
            .unwrap();
        assert!(!e.accepted && e.message.contains("caducado") && !e.message.contains("SECRETO"));

        let (url, _) = fake(|_| (201, "no es JSON".into()));
        let e = register(&url, "/api/v1/enroll", Some("t"), &d.0, Some("m"), false)
            .err()
            .unwrap();
        assert!(
            e.accepted,
            "el servidor ya aceptó: hay estado remoto que el usuario debe poder revocar"
        );

        // Sin claves en disco no se llega a contactar con el servidor.
        let vacio = dir();
        let e = register(&url, "/api/v1/enroll", None, &vacio.0, Some("m"), false)
            .err()
            .unwrap();
        assert!(!e.accepted && e.message.contains("bundle.bin"));
    }

    #[test]
    fn leave_falla_si_el_servidor_no_responde_200() {
        let d = dir();
        device_create(&d.0).unwrap();
        let (url, _) = fake(|_| (403, "{}".into()));
        let e = leave(&url, DEVICE, &d.0).unwrap_err();
        assert!(e.contains("HTTP 403"), "{e}");
    }
}
