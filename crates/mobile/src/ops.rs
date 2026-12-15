// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Operaciones que la interfaz (la SPA de escritorio dentro de un WebView, ADR-036) pide al núcleo.
//!
//! Cada una devuelve el mismo JSON que la orden equivalente del escritorio (`atenea-one … --json` o el
//! estado del agente con su salud), de modo que la SPA las valida con los mismos esquemas. Ninguna
//! devuelve ni escribe fuera de `root` una clave privada.
//!
//! Disposición en disco: una carpeta por red, `<root>/<id sin guiones>/`, con `network.json` (público),
//! las claves del dispositivo, `config.toml` (lo que `start` mezcla con lo fijo) y el socket `a.sock`
//! del motor. Esa misma carpeta es el `state_dir` de [`crate::start`].

use crate::{MobileConfig, MobileError, SOCKET_NAME, health};
use atenea_one_crypto::hex;
use atenea_one_enroll::{
    Coordinator, State, code_info, device_create, fetch_relay_ca, insert_coordinator, leave,
    parse_join, register, render, seal_existing, server_of, state_from_status, uuid, write_new,
    write_secret,
};
use atenea_one_identity::anchor_fingerprint;
use atenea_one_identity::join_code::JoinCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

type Res<T> = Result<T, MobileError>;

/// Ficheros privados de cada red que el motor lee y escribe (los demás de la carpeta no son secretos).
const SEALED_FILES: [&str; 4] = ["noise.key", "identity.key", "state.bin", "config.bin"];

/// Marca de que los ficheros de la red ya se migraron a cifrado (ADR-037): desde entonces uno en claro no se
/// cifra «por si acaso», se rechaza.
const SEALED_MARK: &str = ".sealed";

/// En Android e iOS ninguna operación que toque claves corre sin la clave de almacenamiento del sistema:
/// sin ella los ficheros quedarían en claro. En el resto (laboratorio, tests) no hay nada que custodiar.
pub(crate) fn vault_ready() -> Res<()> {
    if cfg!(any(target_os = "android", target_os = "ios")) && !atenea_one_crypto::vault::installed()
    {
        return fail("el almacén de claves del sistema no está inicializado");
    }
    Ok(())
}

/// La capa nativa entrega aquí, una vez por proceso, la clave de 32 bytes que custodia el Keystore de
/// Android o el Keychain de iOS (ADR-037). Desde entonces las claves privadas y el estado de cada red se
/// escriben cifrados. Los que ya existían en claro se cifran solo la primera vez que se ve la red; después, un
/// fichero en claro es una sustitución y es un error, no algo que cifrar.
#[uniffi::export]
pub fn install_storage_key(root: String, key: Vec<u8>) -> Res<()> {
    let root = Path::new(&root);
    refuse_other_key(root, &key)?;
    atenea_one_crypto::vault::install(&key).or_else(|e| fail(e.to_string()))?;
    for meta in read_metas(root) {
        let dir = net_dir(root, &meta.network_id);
        let mark = dir.join(SEALED_MARK);
        let migrated = mark.exists();
        for name in SEALED_FILES {
            let path = dir.join(name);
            if migrated {
                refuse_plaintext(&path)?;
            } else {
                seal_existing(&path).or_else(fail)?;
            }
        }
        if !migrated {
            write_new(&mark, b"").or_else(fail)?;
        }
    }
    Ok(())
}

/// Falla si hay redes ya cifradas y `key` no abre ninguno de sus ficheros: el elemento del Keychain o el envoltorio del
/// Keystore se perdió y la capa nativa trae otra clave. Instalarla haría fallar después cada red con errores de lectura,
/// y ya no se podría instalar la buena en este proceso. Un solo fichero dañado no la descarta si abre los demás.
fn refuse_other_key(root: &Path, key: &[u8]) -> Res<()> {
    let mut sealed = 0;
    for meta in read_metas(root) {
        let dir = net_dir(root, &meta.network_id);
        if !dir.join(SEALED_MARK).exists() {
            continue;
        }
        for name in SEALED_FILES {
            let Ok(blob) = std::fs::read(dir.join(name)) else {
                continue;
            };
            if !atenea_one_crypto::vault::is_sealed(&blob) {
                continue;
            }
            sealed += 1;
            if atenea_one_crypto::vault::opens_with(key, name, &blob)
                .or_else(|e| fail(e.to_string()))?
            {
                return Ok(());
            }
        }
    }
    if sealed == 0 {
        return Ok(());
    }
    fail(
        "la clave de almacenamiento del sistema no abre los datos de las redes guardadas (ADR-037): \
         no es la que los cifró; borra los datos de la app y únete de nuevo",
    )
}

/// Falla si `path` existe y no lleva la marca de cifrado (solo mira sus primeros bytes).
fn refuse_plaintext(path: &Path) -> Res<()> {
    use std::io::Read;

    let mut head = Vec::new();
    match std::fs::File::open(path) {
        Ok(file) => file
            .take(4)
            .read_to_end(&mut head)
            .map(drop)
            .or_else(|e| fail(e.to_string()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return fail(format!("{}: {e}", path.display())),
    }
    if atenea_one_crypto::vault::is_sealed(&head) {
        return Ok(());
    }
    fail(format!(
        "{}: fichero sin cifrar tras la migración (ADR-037): borra los datos de la app y únete de nuevo",
        path.display()
    ))
}

fn fail<T>(reason: impl Into<String>) -> Res<T> {
    Err(MobileError::Operation {
        reason: reason.into(),
    })
}

/// Claves del `agent.toml` que fija `start` dentro del directorio de estado.
const FIXED_KEYS: [&str; 6] = [
    "interface",
    "ipc_socket",
    "state_dir",
    "noise_key_file",
    "identity_key_file",
    "config_file",
];

/// Metadatos NO secretos de una red unida (`network.json`). Nunca contienen el token.
#[derive(Serialize, Deserialize, Clone)]
struct Meta {
    network_id: String,
    name: String,
    server: String,
    url: String,
    root_anchor_fingerprint: String,
    device_id: String,
    device_fingerprint: String,
    interface: String,
    listen_port: u16,
    created: u64,
    /// `pendiente_de_aprobacion` o `aprobada`.
    join_status: String,
}

/// Caracteres mínimos del nombre de la carpeta de una red (16 bits de identificador: la colisión se comprueba al unirse).
const MIN_DIR_NAME: usize = 4;

/// La carpeta de cada red es el `state_dir` del motor y su socket (`a.sock`) tiene que caber en `sun_path`
/// (104 bytes en iOS): el nombre usa tantos dígitos del id como dejen la ruta de datos de la app (hasta 32).
fn dir_name_len(root: &Path) -> usize {
    (crate::MAX_SOCKET_PATH - crate::SOCKET_EXTRA)
        .saturating_sub(root.as_os_str().len() + 1)
        .min(32)
}

fn net_dir(root: &Path, network_id: &str) -> PathBuf {
    let id = network_id.replace('-', "");
    root.join(&id[..dir_name_len(root).min(id.len())])
}

fn read_metas(root: &Path) -> Vec<Meta> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut metas: Vec<Meta> = entries
        .flatten()
        .filter_map(|e| std::fs::read(e.path().join("network.json")).ok())
        .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
        .collect();
    metas.sort_by(|a, b| {
        a.created
            .cmp(&b.created)
            .then(a.network_id.cmp(&b.network_id))
    });
    metas
}

/// Id completo, prefijo o final único (≥ 4 caracteres) o nombre único.
fn resolve<'a>(metas: &'a [Meta], query: &str) -> Res<&'a Meta> {
    let q = query.trim().to_lowercase();
    let compact = q.replace('-', "");
    let found: Vec<&Meta> = metas
        .iter()
        .filter(|m| {
            let id = m.network_id.replace('-', "");
            id == compact
                || (compact.len() >= 4 && (id.starts_with(&compact) || id.ends_with(&compact)))
                || m.name.to_lowercase() == q
        })
        .collect();
    match found.as_slice() {
        [m] => Ok(m),
        [] => fail(format!("ninguna red coincide con «{query}»")),
        _ => fail(format!("«{query}» es ambiguo: usa el id de la red")),
    }
}

/// Una línea de petición al motor por su socket local y una línea de respuesta.
#[cfg(unix)]
pub(crate) fn ask(socket: &Path, request: &str) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    let mut stream =
        UnixStream::connect(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    writeln!(stream, "{request}").map_err(|e| e.to_string())?;
    // Mismo tope que el cliente del escritorio (ADR-011 §2): una respuesta mayor falla por JSON truncado.
    let mut line = String::new();
    BufReader::new(std::io::Read::take(stream, 4 << 20))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let reply: Value =
        serde_json::from_str(&line).map_err(|_| "respuesta vacía o JSON inválido".to_string())?;
    if let Some(error) = reply.get("error") {
        return Err(format!(
            "agente: {}",
            error.as_str().unwrap_or("orden rechazada")
        ));
    }
    Ok(line.trim().to_owned())
}

#[cfg(not(unix))]
pub(crate) fn ask(_socket: &Path, _request: &str) -> Result<String, String> {
    Err("IPC local no soportado en este sistema".into())
}

/// Nadie escucha en un socket huérfano: la red está detenida. Un agente cargado que no contesta a tiempo sigue
/// en marcha.
fn probe(dir: &Path) -> State {
    let socket = dir.join(SOCKET_NAME);
    if !socket.exists() {
        return State::Stopped;
    }
    match ask(&socket, "status") {
        Ok(text) => state_from_status(&text),
        Err(e) if e.contains("Connection refused") || e.contains("No such file") => State::Stopped,
        Err(_) => State::Unknown("el agente no respondió".into()),
    }
}

/// El sistema, si la aplicación puede gestionar redes en él y si el núcleo está (siempre, va dentro de la app).
#[uniffi::export]
pub fn client_status() -> String {
    let os = if cfg!(target_os = "android") {
        "android"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else {
        std::env::consts::OS
    };
    json!({"os": os, "supported": true, "can_join": true, "installed": true}).to_string()
}

/// Una entrada por red unida con su estado.
#[uniffi::export]
pub fn network_list(root: String) -> Res<String> {
    let root = Path::new(&root);
    let metas = read_metas(root);
    // Cada sondeo espera hasta 5 s a su agente: en serie se sumarían (la CLI de escritorio también los lanza juntos).
    let states: Vec<State> = std::thread::scope(|s| {
        let handles: Vec<_> = metas
            .iter()
            .map(|m| s.spawn(|| probe(&net_dir(root, &m.network_id))))
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| State::Unknown("el sondeo falló".into()))
            })
            .collect()
    });
    let entries: Vec<Value> = metas
        .iter()
        .zip(states)
        .map(|(m, state)| {
            let mut v = serde_json::to_value(m).or_else(|e| fail(e.to_string()))?;
            v["state"] = state.code().into();
            if let State::Conflict(d) | State::Unknown(d) = &state {
                v["detail"] = d.clone().into();
            }
            Ok(v)
        })
        .collect::<Res<_>>()?;
    Ok(Value::Array(entries).to_string())
}

/// Lo que dice un código de unión, sin tocar disco ni red y sin su token.
#[uniffi::export]
pub fn network_inspect(code: String) -> Res<String> {
    let code = match JoinCode::decode(&code) {
        Ok(code) => code,
        Err(e) => return fail(format!("código no válido: {e}")),
    };
    serde_json::to_string(&code_info(&code)).or_else(|e| fail(e.to_string()))
}

/// Estado del agente de una red y su salud (`{status, health}`), tal como lo compone el escritorio.
#[uniffi::export]
pub fn network_status(root: String, network: String) -> Res<String> {
    let root = Path::new(&root);
    let metas = read_metas(root);
    let meta = resolve(&metas, &network)?;
    let text = ask(&net_dir(root, &meta.network_id).join(SOCKET_NAME), "status").or_else(fail)?;
    let status: Value = serde_json::from_str(&text).or_else(|e| fail(e.to_string()))?;
    let a = health::assess(&status);
    Ok(json!({
        "status": status,
        "health": {"level": a.level(), "text": a.text, "reasons": a.reasons},
    })
    .to_string())
}

/// Une el dispositivo a la red de un código. `device_name` es el nombre que verá el administrador
/// (la app lo pasa: el sistema no siempre lo expone).
///
/// Devuelve las mismas líneas `clave=valor` que `atenea-one network join` (la SPA lee `huella_dispositivo`).
/// Si el servidor ya aceptó la solicitud y algo falla después, se conservan las claves y el error lo dice.
#[uniffi::export]
pub fn network_join(root: String, code: String, device_name: Option<String>) -> Res<String> {
    vault_ready()?;
    match JoinCode::decode(&code) {
        Ok(code) => join_code(Path::new(&root), &code, device_name),
        Err(e) => fail(format!("código no válido: {e}")),
    }
}

fn join_code(root: &Path, code: &JoinCode, device_name: Option<String>) -> Res<String> {
    let id = uuid(&code.network_id);
    let net_hex = hex::encode(&code.network_id);
    // Todo lo que puede fallar sin tocar el disco ni el servidor va antes.
    let metas = read_metas(root);
    if metas.iter().any(|m| m.network_id == id) {
        return fail(format!(
            "ya estás unido a esta red ({id}); no se ha cambiado nada"
        ));
    }
    if dir_name_len(root) < MIN_DIR_NAME {
        return fail("la ruta de datos de la app es demasiado larga para el socket local");
    }
    if let Some(other) = metas
        .iter()
        .find(|m| net_dir(root, &m.network_id) == net_dir(root, &id))
    {
        return fail(format!(
            "el identificador de esta red choca con el de «{}» en la carpeta de datos; no se ha cambiado nada",
            other.name
        ));
    }
    let coordinator = code.connectivity.as_ref().map(Coordinator::from_code);
    let ca_pem = match code.connectivity.as_ref().and_then(|c| c.relay_ca_sha256) {
        Some(hash) => Some(fetch_relay_ca(&code.url, &hash, false).or_else(fail)?),
        None => None,
    };
    let dir = net_dir(root, &id);
    std::fs::create_dir_all(root).or_else(|e| fail(format!("{}: {e}", root.display())))?;
    // Sin `network.json` (comprobado arriba con `read_metas`) esa carpeta es el resto de un alta que el servidor
    // aceptó y no se terminó aquí (la app murió, disco lleno…): no figura en la lista y se rehace con claves nuevas.
    if dir.exists() {
        std::fs::remove_dir_all(&dir).or_else(|e| fail(format!("{}: {e}", dir.display())))?;
    }
    if let Err(e) = create_private_dir(&dir) {
        return fail(e);
    }
    let result = provision(&dir, code, &id, &net_hex, coordinator, ca_pem, device_name);
    match result {
        Ok(meta) => Ok(format!(
            "red={id}\ndispositivo={}\nhuella_dispositivo={}\nestado={}",
            meta.device_id, meta.device_fingerprint, meta.join_status
        )),
        Err((message, false)) => {
            let _ = std::fs::remove_dir_all(&dir);
            fail(format!("{message} (no se ha dejado nada en el disco)"))
        }
        Err((message, true)) => fail(format!(
            "{message}. El servidor YA aceptó la solicitud y este dispositivo queda registrado allí sin terminar el alta aquí. \
             Si reintentas se rehace con claves nuevas y la solicitud anterior queda pendiente: pide al administrador que la rechace"
        )),
    }
}

/// `Err((mensaje, el servidor ya aceptó))`.
fn provision(
    dir: &Path,
    code: &JoinCode,
    id: &str,
    net_hex: &str,
    coordinator: Option<Coordinator>,
    ca_pem: Option<String>,
    device_name: Option<String>,
) -> Result<Meta, (String, bool)> {
    let before = |e: String| (e, false);
    let after = |e: String| (e, true);
    let (_, _, fingerprint) = device_create(dir).map_err(before)?;
    let coordinator = match (coordinator, ca_pem) {
        (Some(c), Some(pem)) => {
            let path = dir.join("relay-ca.pem");
            write_secret(&path, pem.trim_end()).map_err(before)?;
            Some(c.with_relay_ca(path))
        }
        (c, _) => c,
    };
    let (path, token) = match &code.token {
        Some(t) => ("/api/v1/enroll".to_owned(), Some(t.as_str())),
        None => (format!("/api/v1/networks/{id}/join-requests"), None),
    };
    // El `agent.toml` se genera antes de registrar: así un fallo aquí no deja al servidor con una solicitud huérfana.
    let join = parse_join(
        &json!({"url": code.url, "network_id": net_hex, "root_anchor": hex::encode(&code.root_anchor)})
            .to_string(),
        false,
    )
    .map_err(before)?;
    let bundle = atenea_one_enroll::bundle(dir).map_err(before)?;
    let params = atenea_one_enroll::ConfigParams {
        dir: dir.to_path_buf(),
        interface: "atenea0".into(),
        listen: std::net::SocketAddr::from(([0, 0, 0, 0], 0)),
        handshake_cookie_threshold_per_second: atenea_one_enroll::DEFAULT_COOKIE_THRESHOLD,
        state_dir: None,
        config_file: None,
        ipc_socket: None,
        advertise_routes: Vec::new(),
        status_socket: None,
        status_gid: None,
        insecure_http: false,
    };
    let mut table: toml::Table =
        toml::from_str(&render(&join, &params, &bundle.device_id).map_err(before)?)
            .map_err(|e| before(e.to_string()))?;
    if let Some(c) = &coordinator {
        insert_coordinator(&mut table, &code.url, c, false).map_err(before)?;
    }
    for key in FIXED_KEYS {
        table.remove(key);
    }
    let config = toml::to_string(&table).map_err(|e| before(e.to_string()))?;
    let registered = register(&code.url, &path, token, dir, device_name.as_deref(), false)
        .map_err(|e| (e.message, e.accepted))?;
    if registered.network_id.replace('-', "") != net_hex {
        return Err(after(
            "el servidor respondió con otra red distinta a la del código".into(),
        ));
    }
    write_secret(&dir.join("config.toml"), &config).map_err(after)?;
    let meta = Meta {
        network_id: id.to_owned(),
        name: code.name.clone(),
        server: server_of(&code.url),
        url: code.url.clone(),
        root_anchor_fingerprint: anchor_fingerprint(&code.root_anchor),
        device_id: registered.device_id,
        device_fingerprint: fingerprint,
        interface: "atenea0".into(),
        listen_port: 0,
        created: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        join_status: if registered.status == "approved" {
            "aprobada"
        } else {
            "pendiente_de_aprobacion"
        }
        .into(),
    };
    let json = serde_json::to_vec_pretty(&meta).map_err(|e| after(e.to_string()))?;
    write_new(&dir.join("network.json"), &json).map_err(after)?;
    Ok(meta)
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Saca el dispositivo de la red: lo revoca en el servidor (salvo `offline`) y borra su estado local.
/// Con la red conectada se niega: antes hay que pararla.
#[uniffi::export]
pub fn network_leave(root: String, network: String, offline: bool) -> Res<String> {
    vault_ready()?;
    let root = Path::new(&root);
    let metas = read_metas(root);
    let meta = resolve(&metas, &network)?;
    let dir = net_dir(root, &meta.network_id);
    if !matches!(probe(&dir), State::Stopped) {
        return fail("la red está en marcha: desconéctala antes de salir de ella");
    }
    if !offline {
        leave(&meta.url, &meta.device_id, &dir).or_else(fail)?;
    }
    std::fs::remove_dir_all(&dir).or_else(|e| fail(format!("{}: {e}", dir.display())))?;
    Ok(format!("red={}\nrevocado={}", meta.network_id, !offline))
}

/// Configuración con la que arrancar la red (`start`): su carpeta como `state_dir` y su `config.toml`.
#[uniffi::export]
pub fn network_start_config(root: String, network: String) -> Res<MobileConfig> {
    vault_ready()?;
    let root = Path::new(&root);
    let metas = read_metas(root);
    let meta = resolve(&metas, &network)?;
    let dir = net_dir(root, &meta.network_id);
    let config_toml = std::fs::read_to_string(dir.join("config.toml"))
        .or_else(|e| fail(format!("config.toml: {e}")))?;
    Ok(MobileConfig {
        state_dir: dir.to_string_lossy().into_owned(),
        config_toml,
    })
}

/// URL del panel web del servidor de una red unida; la capa nativa la abre en el navegador del sistema.
/// `device_id` solo se valida (el panel no tiene rutas por dispositivo).
#[uniffi::export]
pub fn network_panel_url(root: String, network: String, device_id: Option<String>) -> Res<String> {
    let root = Path::new(&root);
    let metas = read_metas(root);
    let meta = resolve(&metas, &network)?;
    atenea_one_enroll::panel_url(
        &meta.url,
        &meta.network_id,
        device_id.as_deref().unwrap_or(""),
    )
    .or_else(fail)
}

/// URL de un servicio que un par publica en ESA red, leída del estado del agente: la interfaz solo da el id
/// del par y el puerto, y el puerto debe estar publicado. La abre la capa nativa en el navegador.
#[uniffi::export]
pub fn network_service_url(
    root: String,
    network: String,
    device_id: String,
    port: u32,
) -> Res<String> {
    let root = Path::new(&root);
    let metas = read_metas(root);
    let meta = resolve(&metas, &network)?;
    let text = ask(&net_dir(root, &meta.network_id).join(SOCKET_NAME), "status").or_else(fail)?;
    let status: Value = serde_json::from_str(&text).or_else(|e| fail(e.to_string()))?;
    atenea_one_enroll::service_url(&status, &device_id, port).or_else(fail)
}

/// Sustituye un fichero de configuración de forma duradera: temporal nuevo (0600 en Unix), `sync_all`, renombrar
/// y limpiar el temporal si algo falla.
#[expect(
    clippy::disallowed_methods,
    reason = "reimplementa el reemplazo duradero (create_new, sync_all, rename) porque PrivateFiles es pub(crate) (ADR-008)"
)]
fn replace_text(path: &Path, text: &str) -> Res<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    // Un temporal que dejó una ejecución interrumpida no debe bloquear el `create_new` de abajo.
    let _ = std::fs::remove_file(&tmp);
    let write = || -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    write().or_else(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(format!("{}: {e}", path.display()))
    })
}

/// Activa o apaga la publicación de los servicios de este dispositivo en una red (`[services] publish`, ADR-024).
/// Edita `config.toml` (lo que `start` mezcla) y `agent.toml` (lo que relee el motor en marcha); si corre,
/// le pide `services-reload` y comprueba que lo adoptó; si no, deja los ficheros como estaban.
#[uniffi::export]
pub fn services_publish_set(root: String, network: String, on: bool) -> Res<()> {
    let root = Path::new(&root);
    let metas = read_metas(root);
    let meta = resolve(&metas, &network)?;
    let dir = net_dir(root, &meta.network_id);
    let socket = dir.join(SOCKET_NAME);
    let running = ask(&socket, "status").is_ok();
    let mut changed: Vec<(PathBuf, String)> = Vec::new();
    for name in ["config.toml", "agent.toml"] {
        let path = dir.join(name);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            // `agent.toml` nace en el primer arranque.
            Err(e) if name == "agent.toml" && e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return fail(format!("{name}: {e}")),
        };
        if let Some(new) = atenea_one_enroll::set_publish(&text, on).or_else(fail)? {
            replace_text(&path, &new)?;
            changed.push((path, text));
        }
    }
    if !running || changed.is_empty() {
        return Ok(());
    }
    let applied = ask(&socket, "services-reload").and_then(|_| {
        // La orden responde antes de aplicarla: el estado confirma que se adoptó.
        for _ in 0..25 {
            let status: Value = serde_json::from_str(&ask(&socket, "status")?).unwrap_or_default();
            if status["services_publish"].as_bool() == Some(on) {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        Err("el agente no adoptó el cambio".to_string())
    });
    if let Err(e) = applied {
        for (path, text) in &changed {
            replace_text(path, text)?;
        }
        return fail(format!("{e}; la configuración se ha dejado como estaba"));
    }
    Ok(())
}

/// Escritura de administración delegada (ADR-026) de la lista cerrada de la SPA, firmada con la identidad de
/// este dispositivo. `params` es el objeto JSON de la interfaz; devuelve el mismo texto que el escritorio.
#[uniffi::export]
pub fn admin_apply(root: String, network: String, op: String, params: String) -> Res<String> {
    let root = Path::new(&root);
    let metas = read_metas(root);
    let meta = resolve(&metas, &network)?;
    let params: atenea_one_enroll::admin::Params =
        serde_json::from_str(&params).or_else(|_| fail("parámetros no válidos"))?;
    let target = atenea_one_enroll::admin::Target {
        url: meta.url.clone(),
        device_id: meta.device_id.clone(),
        dir: net_dir(root, &meta.network_id),
    };
    atenea_one_enroll::admin::apply(&op, &target, &params).or_else(fail)
}

const NOTIFICATIONS_FILE: &str = "notifications.json";

/// Preferencia de avisos del sistema. A diferencia del escritorio nace apagada: en el móvil activarla es lo que
/// pide el permiso al sistema, y no debe aparecer ningún diálogo sin que el usuario lo haya pedido.
#[uniffi::export]
pub fn notifications_get(root: String) -> Res<bool> {
    match std::fs::read(Path::new(&root).join(NOTIFICATIONS_FILE)) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v["notifications"].as_bool())
            .map_or_else(|| fail("preferencia de notificaciones no válida"), Ok),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => fail(format!("{NOTIFICATIONS_FILE}: {e}")),
    }
}

#[uniffi::export]
pub fn notifications_set(root: String, on: bool) -> Res<()> {
    let root = Path::new(&root);
    std::fs::create_dir_all(root).or_else(|e| fail(e.to_string()))?;
    replace_text(
        &root.join(NOTIFICATIONS_FILE),
        &json!({ "notifications": on }).to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use atenea_one_identity::{generate_seed, signing_key};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    /// Coordinador de mentira en loopback: responde al alta con `enroll_status` y a la baja con 200.
    struct Fake {
        url: String,
        requests: Arc<Mutex<Vec<String>>>,
    }

    fn fake(enroll_status: u16, network_id: &str) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let network_id = network_id.to_owned();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                // Cabecera completa y, si la hay, el cuerpo.
                loop {
                    let n = s.read(&mut chunk).unwrap_or(0);
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf);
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
                let line = text.lines().next().unwrap_or_default().to_owned();
                seen.lock().unwrap().push(line.clone());
                let (status, body) = if line.contains("/device/leave") {
                    (200, "{}".to_owned())
                } else if enroll_status == 201 {
                    (
                        201,
                        format!(
                            r#"{{"device_id":"11111111-2222-3333-4444-555555555555","network_id":"{network_id}","status":"pending"}}"#
                        ),
                    )
                } else {
                    (
                        enroll_status,
                        r#"{"error":{"code":"x","message":"SECRETO"}}"#.to_owned(),
                    )
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Fake { url, requests }
    }

    static NEXT: AtomicU32 = AtomicU32::new(0);

    struct Root(PathBuf);
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn root() -> Root {
        let dir = std::env::temp_dir().join(format!(
            "ao-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        Root(dir)
    }

    fn code(url: &str, token: Option<&str>) -> JoinCode {
        JoinCode {
            url: url.into(),
            network_id: [7; 16],
            root_anchor: signing_key(generate_seed()).verifying_key().to_bytes(),
            name: "Casa".into(),
            token: token.map(str::to_owned),
            connectivity: None,
        }
    }

    const ID: &str = "07070707-0707-0707-0707-070707070707";

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn join_list_and_leave_follow_the_desktop_json_without_leaking_keys() {
        let server = fake(201, ID);
        let root = root();
        let root_s = root.0.to_string_lossy().into_owned();
        let out = join_code(
            &root.0,
            &code(&server.url, Some("TOKEN-SECRETO")),
            Some("Móvil".into()),
        )
        .unwrap();
        assert!(out.contains("huella_dispositivo="), "{out}");
        assert!(out.contains("estado=pendiente_de_aprobacion"), "{out}");

        // Misma forma que `atenea-one network list --json` (esquema `network` de la SPA).
        let list = json(&network_list(root_s.clone()).unwrap());
        let [net] = list.as_array().unwrap().as_slice() else {
            panic!("{list}")
        };
        for key in [
            "network_id",
            "name",
            "server",
            "url",
            "interface",
            "join_status",
            "state",
        ] {
            assert!(net[key].is_string(), "{key}: {net}");
        }
        assert!(net["listen_port"].is_u64());
        assert_eq!(net["network_id"], ID);
        assert_eq!(net["state"], "detenida");

        // Ninguna respuesta ni fichero público lleva el token ni las claves privadas.
        let dir = net_dir(&root.0, ID);
        let secrets: Vec<String> = ["noise.key", "identity.key"]
            .iter()
            .map(|f| {
                std::fs::read_to_string(dir.join(f))
                    .unwrap()
                    .trim()
                    .to_owned()
            })
            .collect();
        let status_err = network_status(root_s.clone(), "Casa".into())
            .unwrap_err()
            .to_string();
        let config = network_start_config(root_s.clone(), "Casa".into()).unwrap();
        for text in [
            out,
            list.to_string(),
            status_err,
            config.config_toml.clone(),
            std::fs::read_to_string(dir.join("network.json")).unwrap(),
        ] {
            assert!(!text.contains("TOKEN-SECRETO"), "{text}");
            for secret in &secrets {
                assert!(!text.contains(secret), "clave privada en {text}");
            }
        }
        // `start` fija lo suyo: el `config.toml` no puede repetirlo.
        let table: toml::Table = toml::from_str(&config.config_toml).unwrap();
        for key in FIXED_KEYS {
            assert!(!table.contains_key(key), "{key}");
        }
        assert_eq!(config.state_dir, dir.to_string_lossy());

        // Un segundo alta con el mismo código no cambia nada.
        let again = join_code(&root.0, &code(&server.url, Some("T")), None).unwrap_err();
        assert!(again.to_string().contains("ya estás unido"), "{again}");

        // Salir: revoca en el servidor y borra el estado.
        let left = network_leave(root_s.clone(), "0707".into(), false).unwrap();
        assert!(left.contains("revocado=true"), "{left}");
        assert!(!dir.exists());
        assert!(
            server
                .requests
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.contains("POST /api/v1/device/leave"))
        );
        assert_eq!(network_list(root_s).unwrap(), "[]");
    }

    #[test]
    fn a_rejected_join_leaves_nothing_and_never_echoes_the_server() {
        let server = fake(409, ID);
        let root = root();
        let e = join_code(&root.0, &code(&server.url, None), Some("Móvil".into()))
            .unwrap_err()
            .to_string();
        assert!(e.contains("no se ha dejado nada"), "{e}");
        assert!(!e.contains("SECRETO"), "{e}");
        assert!(std::fs::read_dir(&root.0).unwrap().next().is_none());
        assert!(
            server
                .requests
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.contains(&format!("/api/v1/networks/{ID}/join-requests")))
        );
    }

    #[test]
    fn a_server_answering_for_another_network_keeps_the_keys_and_says_so() {
        let server = fake(201, "99999999-9999-9999-9999-999999999999");
        let root = root();
        let e = join_code(&root.0, &code(&server.url, None), Some("Móvil".into()))
            .unwrap_err()
            .to_string();
        assert!(e.contains("YA aceptó"), "{e}");
        assert!(net_dir(&root.0, ID).join("identity.key").exists());
        // Sin `network.json` no figura como red unida: no hay estado a medias que listar.
        assert_eq!(
            network_list(root.0.to_string_lossy().into_owned()).unwrap(),
            "[]"
        );
    }

    #[test]
    fn retrying_after_a_half_finished_join_starts_over_with_new_keys() {
        let wrong = fake(201, "99999999-9999-9999-9999-999999999999");
        let root = root();
        join_code(&root.0, &code(&wrong.url, None), None).unwrap_err();
        let first = std::fs::read(net_dir(&root.0, ID).join("identity.key")).unwrap();
        let good = fake(201, ID);
        let out = join_code(&root.0, &code(&good.url, None), None).unwrap();
        assert!(out.contains("estado=pendiente_de_aprobacion"), "{out}");
        assert_ne!(
            std::fs::read(net_dir(&root.0, ID).join("identity.key")).unwrap(),
            first
        );
        let listed = network_list(root.0.to_string_lossy().into_owned()).unwrap();
        assert_eq!(json(&listed).as_array().unwrap().len(), 1);
    }

    #[test]
    fn inspect_and_client_status_match_the_spa_schemas() {
        let text = code("https://panel.example.test", Some("TOKEN-SECRETO"))
            .encode()
            .unwrap();
        let info = network_inspect(text).unwrap();
        assert!(!info.contains("TOKEN-SECRETO"));
        let v = json(&info);
        assert_eq!(v["has_token"], true);
        assert_eq!(v["network_id"], ID);
        assert_eq!(v["server"], "panel.example.test");
        for key in ["name", "root_fingerprint"] {
            assert!(v[key].is_string(), "{key}");
        }
        assert!(
            network_inspect("ATENEA1-nada".into())
                .unwrap_err()
                .to_string()
                .contains("código no válido")
        );
        let c = json(&client_status());
        assert!(c["os"].is_string());
        for key in ["supported", "can_join", "installed"] {
            assert_eq!(c[key], true, "{key}");
        }
    }

    #[test]
    fn unknown_networks_are_reported() {
        let root = root();
        let s = root.0.to_string_lossy().into_owned();
        assert!(
            network_status(s.clone(), "nada".into())
                .unwrap_err()
                .to_string()
                .contains("ninguna red")
        );
        assert!(network_leave(s, "nada".into(), true).is_err());
    }

    /// En iOS la ruta de datos ocupa casi todo `sun_path`: la carpeta de la red se acorta para que `start` la acepte,
    /// y dos redes que acabarían en la misma carpeta no se mezclan.
    #[test]
    fn network_folders_shrink_to_fit_the_socket_path_and_never_collide() {
        let base = root();
        // Ruta de datos de 86 bytes: quedan 4 caracteres para la carpeta.
        let pad = 86 - base.0.as_os_str().len() - 1;
        let long = base.0.join("x".repeat(pad));
        assert_eq!(long.as_os_str().len(), 86);
        assert_eq!(dir_name_len(&long), 4);
        assert_eq!(net_dir(&long, ID).file_name().unwrap(), "0707");
        assert_eq!(dir_name_len(&base.0), 32);
        let server = fake(201, ID);
        join_code(&long, &code(&server.url, None), Some("Móvil".into())).unwrap();
        let state_dir = network_start_config(long.to_string_lossy().into_owned(), ID.into())
            .unwrap()
            .state_dir;
        assert!(
            state_dir.len() + crate::SOCKET_EXTRA <= crate::MAX_SOCKET_PATH,
            "{state_dir}"
        );
        let mut other = code(&server.url, None);
        other.network_id[15] = 8;
        let e = join_code(&long, &other, None).unwrap_err().to_string();
        assert!(e.contains("choca"), "{e}");
        // Una ruta que no deja ni 4 caracteres se rechaza antes de tocar nada.
        let too_long = base.0.join("y".repeat(90 - base.0.as_os_str().len()));
        let e = join_code(&too_long, &other, None).unwrap_err().to_string();
        assert!(e.contains("demasiado larga"), "{e}");
        assert!(!too_long.exists());
    }

    /// Con el motor real: el `config.toml` que deja el alta lo acepta `start`, el estado sale con su salud y
    /// una red en marcha no se puede abandonar. Es la única prueba que arranca el motor en este binario.
    #[cfg(unix)]
    #[test]
    fn a_joined_network_starts_reports_health_and_cannot_be_left_while_running() {
        let server = fake(201, ID);
        let root = root();
        let s = root.0.to_string_lossy().into_owned();
        join_code(&root.0, &code(&server.url, None), Some("Móvil".into())).unwrap();
        let session = crate::start(
            network_start_config(s.clone(), ID.into()).unwrap(),
            crate::TunChannels::new(),
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let reply = loop {
            match network_status(s.clone(), ID.into()) {
                Ok(r) => break r,
                Err(e) => {
                    assert!(std::time::Instant::now() < deadline, "sin estado: {e}");
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        };
        let v = json(&reply);
        assert!(v["status"]["public_key"].is_string(), "{reply}");
        assert!(["ok", "degraded", "down"].contains(&v["health"]["level"].as_str().unwrap()));
        assert!(v["health"]["reasons"].is_array());
        assert_ne!(
            json(&network_list(s.clone()).unwrap())[0]["state"],
            "detenida"
        );
        let e = network_leave(s.clone(), ID.into(), true)
            .unwrap_err()
            .to_string();
        assert!(e.contains("en marcha"), "{e}");
        session.stop().unwrap();
        assert_eq!(
            json(&network_list(s.clone()).unwrap())[0]["state"],
            "detenida"
        );
        network_leave(s, ID.into(), true).unwrap();
    }

    fn env(name: &str) -> String {
        std::env::var(name).unwrap_or_else(|_| panic!("falta {name}"))
    }

    fn until<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        loop {
            if let Some(v) = f() {
                return v;
            }
            assert!(std::time::Instant::now() < end, "tiempo agotado: {what}");
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }

    /// Prueba de laboratorio (`tests/network-lab/e2e-mobile.sh`): alta con un coordinador real, aprobación fuera
    /// del proceso, túnel por canales y ping a un par real. No corre en `cargo test` normal.
    #[test]
    #[ignore = "necesita el laboratorio: tests/network-lab/run-e2e.sh e2e-mobile.sh"]
    fn lab_join_approve_tunnel_and_ping() {
        let out = PathBuf::from(env("ATENEA_ONE_E2E_OUT"));
        let root = env("ATENEA_ONE_E2E_ROOT");
        let net: [u8; 16] = hex::decode::<16>(&env("ATENEA_ONE_E2E_NET")).unwrap();
        let code = JoinCode {
            url: env("ATENEA_ONE_E2E_URL"),
            network_id: net,
            root_anchor: hex::decode::<32>(&env("ATENEA_ONE_E2E_ANCHOR")).unwrap(),
            name: "lab".into(),
            token: Some(env("ATENEA_ONE_E2E_TOKEN")),
            connectivity: None,
        };
        let joined = join_code(Path::new(&root), &code, Some("movil-lab".into())).unwrap();
        std::fs::write(out.join("joined.txt"), &joined).unwrap();
        let id = uuid(&net);
        let pending = network_list(root.clone()).unwrap();
        assert_eq!(json(&pending)[0]["join_status"], "pendiente_de_aprobacion");
        std::fs::write(out.join("list-pending.json"), &pending).unwrap();

        until("aprobación (fichero approved)", 120, || {
            out.join("approved").exists().then_some(())
        });
        let config = network_start_config(root.clone(), id.clone()).unwrap();
        let tun = crate::TunChannels::new();
        let session = crate::start(config, tun.clone()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = tun.clone();
        std::thread::spawn(move || {
            while let Some(p) = reader.next_outbound() {
                if tx.send(p).is_err() {
                    break;
                }
            }
        });
        let me = until("dirección del túnel", 90, || {
            session
                .network_state()
                .addrs
                .iter()
                .find(|a| !a.contains(':'))
                .map(|a| {
                    a.split('/')
                        .next()
                        .unwrap()
                        .parse::<std::net::Ipv4Addr>()
                        .unwrap()
                })
        });
        let peer: std::net::Ipv4Addr = env("ATENEA_ONE_E2E_PEER").parse().unwrap();
        let mut seq = 0u16;
        let ident = crate::ping::next_ident();
        until("eco ICMP del par", 60, || {
            seq += 1;
            tun.push_packet(crate::ping::echo_request(me, peer, ident, seq));
            let end = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
                let Ok(p) = rx.recv_timeout(left) else { break };
                // Respuesta: IPv4, protocolo 1, origen = par, tipo ICMP 0.
                if p.len() >= 28
                    && p[0] >> 4 == 4
                    && p[9] == 1
                    && p[12..16] == peer.octets()
                    && p[20] == 0
                {
                    return Some(());
                }
            }
            None
        });
        // El mismo camino que `device_ping`: eco con tap, validación del par y resumen.
        let summary = session.ping(peer.to_string()).unwrap();
        std::fs::write(out.join("ping.json"), &summary).unwrap();
        assert!(
            json(&summary)["received"].as_u64().unwrap() > 0,
            "{summary}"
        );
        let status = until("estado del agente", 10, || {
            network_status(root.clone(), id.clone()).ok()
        });
        std::fs::write(out.join("status.json"), &status).unwrap();
        std::fs::write(
            out.join("list-running.json"),
            network_list(root.clone()).unwrap(),
        )
        .unwrap();
        assert!(
            json(&status)["status"]["peers"]
                .as_array()
                .is_some_and(|p| !p.is_empty()),
            "{status}"
        );
        session.stop().unwrap();
        std::fs::write(
            out.join("left.txt"),
            network_leave(root.clone(), id, false).unwrap(),
        )
        .unwrap();
        assert_eq!(network_list(root).unwrap(), "[]");
    }

    /// Red unida de mentira bajo un `root` corto, con `config.toml` y `agent.toml`.
    fn publish_fixture(tag: &str) -> (String, PathBuf) {
        let root = std::env::temp_dir().join(format!("at-pub-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let id = "11111111-2222-3333-4444-555555555555";
        let dir = net_dir(&root, id);
        std::fs::create_dir_all(&dir).unwrap();
        let meta = Meta {
            network_id: id.into(),
            name: "casa".into(),
            server: "s".into(),
            url: "https://panel.example.org".into(),
            root_anchor_fingerprint: String::new(),
            device_id: String::new(),
            device_fingerprint: String::new(),
            interface: "atenea0".into(),
            listen_port: 0,
            created: 1,
            join_status: "aprobada".into(),
        };
        std::fs::write(dir.join("network.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        for f in ["config.toml", "agent.toml"] {
            std::fs::write(
                dir.join(f),
                "# nota\n[sync]\nurl = \"https://x.example.org\"\n",
            )
            .unwrap();
        }
        (root.to_string_lossy().into_owned(), dir)
    }

    #[test]
    fn publish_set_edits_both_files_when_stopped() {
        let (root, dir) = publish_fixture("stopped");
        services_publish_set(root.clone(), "casa".into(), true).unwrap();
        for f in ["config.toml", "agent.toml"] {
            let text = std::fs::read_to_string(dir.join(f)).unwrap();
            assert!(
                text.contains("# nota") && text.contains("publish = true"),
                "{text}"
            );
        }
        services_publish_set(root, "casa".into(), false).unwrap();
        assert!(
            std::fs::read_to_string(dir.join("config.toml"))
                .unwrap()
                .contains("publish = false")
        );
    }

    /// Fase 5 (`tests/network-lab/e2e-mobile-red.sh`): un núcleo móvil con configuración firmada recibe rutas
    /// aprobadas y DNS dividido, las rutas ceden ante una LAN local que las solapa, una configuración sin ellas
    /// las retira y un cambio de dirección de origen (Wi-Fi → otra red) no corta el túnel. El guion marca cada
    /// paso con ficheros en `ATENEA_ONE_E2E_OUT`.
    #[test]
    #[ignore = "necesita el laboratorio: tests/network-lab/run-mobile-red.sh"]
    fn lab_routes_dns_conflict_and_roaming() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        let out = PathBuf::from(env("ATENEA_ONE_E2E_OUT"));
        let state_dir = env("ATENEA_ONE_E2E_STATE");
        let socket = Path::new(&state_dir).join(SOCKET_NAME);
        let lan_host: std::net::Ipv4Addr = env("ATENEA_ONE_E2E_LAN_HOST").parse().unwrap();
        let router: std::net::Ipv4Addr = env("ATENEA_ONE_E2E_ROUTER").parse().unwrap();
        let tun = crate::TunChannels::new();
        let session = crate::start(
            MobileConfig {
                state_dir,
                config_toml: env("ATENEA_ONE_E2E_CONFIG_TOML"),
            },
            tun.clone(),
        )
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let reader = tun.clone();
        std::thread::spawn(move || {
            while let Some(p) = reader.next_outbound() {
                if tx.send(p).is_err() {
                    break;
                }
            }
        });
        let signal = |name: &str| std::fs::write(out.join(name), "").unwrap();
        let wait_file = |name: &str, secs: u64| {
            until(name, secs, || out.join(name).exists().then_some(()));
        };
        let has_route = |prefix: &str| session.network_state().routes.iter().any(|r| r == prefix);
        let route_state = |prefix: &str| -> Option<String> {
            let status: Value = serde_json::from_str(&ask(&socket, "status").ok()?).ok()?;
            status["routes"]
                .as_array()?
                .iter()
                .find(|r| r["prefix"] == prefix)
                .and_then(|r| r["state"].as_str().map(str::to_owned))
        };
        let me = until("dirección del túnel", 90, || {
            session.network_state().addrs.iter().find_map(|a| {
                a.split('/')
                    .next()
                    .and_then(|ip| ip.parse::<std::net::Ipv4Addr>().ok())
            })
        });
        // Un eco por segundo hasta recibir respuesta de `dst`; `false` si no llega en `secs`.
        let probe = |dst: std::net::Ipv4Addr, secs: u64| -> bool {
            let end = Instant::now() + Duration::from_secs(secs);
            let mut seq = 0u16;
            let ident = crate::ping::next_ident();
            while Instant::now() < end {
                seq += 1;
                tun.push_packet(crate::ping::echo_request(me, dst, ident, seq));
                let slot = Instant::now() + Duration::from_secs(1);
                while let Some(left) = slot.checked_duration_since(Instant::now()) {
                    let Ok(p) = rx.recv_timeout(left) else { break };
                    if crate::ping::echo_reply_seq(&p, dst, ident).is_some() {
                        return true;
                    }
                }
            }
            false
        };

        // 1. Rutas aprobadas y DNS dividido llegan a la capa nativa.
        until("rutas aprobadas", 90, || {
            has_route("192.168.50.0/24").then_some(())
        });
        assert!(has_route("fd50::/64"), "{:?}", session.network_state());
        let net = session.network_state();
        assert_eq!(net.dns_servers, ["10.77.0.2"], "{net:?}");
        assert_eq!(net.dns_domains, ["lab.internal"], "{net:?}");
        assert!(
            probe(lan_host, 60),
            "sin eco de la VM de la LAN por la ruta aprobada"
        );
        signal("routed");

        // 2. Una LAN local que solapa la ruta gana: la ruta queda en conflicto y se retira del sistema.
        session
            .set_local_prefixes(vec!["192.168.50.0/24".into()])
            .unwrap();
        until("ruta en conflicto", 60, || {
            (!has_route("192.168.50.0/24")).then_some(())
        });
        until("estado conflict en el informe del agente", 30, || {
            (route_state("192.168.50.0/24").as_deref() == Some("conflict")).then_some(())
        });
        // Aquí no se sondea: el motor encamina por la configuración firmada y esta prueba inyecta paquetes en los
        // canales sin pasar por la tabla de rutas del sistema; lo que corta el tráfico es que la app no declare la
        // ruta en la VPN, y eso es `network_state().routes` (ya comprobado arriba).
        // Al volver a una red sin solape, la ruta regresa sola.
        session.set_local_prefixes(vec![]).unwrap();
        until("ruta recuperada", 60, || {
            has_route("192.168.50.0/24").then_some(())
        });
        assert!(probe(lan_host, 30));
        assert!(
            session
                .set_local_prefixes(vec!["no es un prefijo".into()])
                .is_err()
        );
        signal("conflict-checked");

        // 3. Un cambio de dirección de origen (el guion lo hace) no corta el túnel; se anota lo que tarda.
        assert!(
            probe(router, 30),
            "sin eco del router antes del cambio de red"
        );
        signal("roam");
        wait_file("roamed", 30);
        let changed = Instant::now();
        assert!(
            probe(router, 60),
            "el túnel no se recuperó tras cambiar de red"
        );
        let ms = changed.elapsed().as_millis();
        std::fs::write(out.join("roam.ms"), ms.to_string()).unwrap();

        // 4. Una configuración nueva sin rutas ni DNS los retira.
        signal("roamed-ok");
        wait_file("retire", 60);
        until("rutas y DNS retirados", 90, || {
            let n = session.network_state();
            (n.routes.is_empty() && n.dns_servers.is_empty()).then_some(())
        });
        assert!(!probe(lan_host, 4), "sin ruta no debe haber eco de la LAN");
        signal("retired");
        session.stop().unwrap();
    }

    #[test]
    fn notifications_start_off_and_remember_the_choice() {
        let root = std::env::temp_dir()
            .join(format!("at-not-{}", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_dir_all(&root);
        assert!(!notifications_get(root.clone()).unwrap());
        notifications_set(root.clone(), true).unwrap();
        assert!(notifications_get(root.clone()).unwrap());
        notifications_set(root.clone(), false).unwrap();
        assert!(!notifications_get(root.clone()).unwrap());
        std::fs::write(std::path::Path::new(&root).join("notifications.json"), "{}").unwrap();
        assert!(
            notifications_get(root).is_err(),
            "un fichero ilegible no se toma por apagado"
        );
    }

    #[test]
    fn replace_text_keeps_the_file_private_and_leaves_no_temporary() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("at-rep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        // Un temporal abandonado por una ejecución anterior no impide el reemplazo.
        std::fs::write(dir.join("config.tmp"), "basura").unwrap();
        replace_text(&path, "uno").unwrap();
        replace_text(&path, "dos").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "dos");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!dir.join("config.tmp").exists());
    }

    #[test]
    fn publish_set_restores_files_when_the_agent_does_not_adopt_it() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::net::UnixListener;
        let (root, dir) = publish_fixture("rollback");
        let before = std::fs::read_to_string(dir.join("agent.toml")).unwrap();
        let listener = UnixListener::bind(dir.join(SOCKET_NAME)).unwrap();
        // Agente que acepta todo pero nunca cambia `services_publish`.
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                let mut line = String::new();
                BufReader::new(&s).read_line(&mut line).unwrap();
                let reply = if line.trim() == "status" {
                    r#"{"services_publish":false}"#
                } else {
                    r"{}"
                };
                writeln!(&s, "{reply}").unwrap();
            }
        });
        let err = services_publish_set(root, "casa".into(), true).unwrap_err();
        assert!(err.to_string().contains("como estaba"), "{err}");
        for f in ["config.toml", "agent.toml"] {
            assert_eq!(std::fs::read_to_string(dir.join(f)).unwrap(), before);
        }
    }
}
