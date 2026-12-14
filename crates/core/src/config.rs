// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Configuración local del agente (TOML, sin firmar): rutas y arranque inicial.
//! La autorización (peers, direcciones, ACL) viene de la configuración firmada (`config_file`).

use crate::platform::private_files::PrivateFiles;
use atenea_one_crypto::{StaticKeypair, hex};
use atenea_one_identity::{DeviceId, NetworkId, Prefix, PublicKey, SigningKey, signing_key};
use serde::Deserialize;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    interface: String,
    resolver_owner: Option<String>,
    listen: SocketAddr,
    #[serde(default = "default_cookie_threshold")]
    handshake_cookie_threshold_per_second: NonZeroU32,
    ipc_socket: PathBuf,
    status_socket: Option<PathBuf>,
    status_gid: Option<u32>,
    #[serde(default)]
    advertise_routes: Vec<String>,
    noise_key_file: PathBuf,
    identity_key_file: PathBuf,
    config_file: PathBuf,
    state_dir: PathBuf,
    /// Solo para el primer arranque; con estado existente se ignoran y se comprueban.
    network_id: String,
    device_id: String,
    trust_anchor: String,
    sync: Option<SyncConfig>,
    services: Option<ServicesConfig>,
    coordinator: Option<CoordinatorConfig>,
}

#[derive(Debug)]
pub struct Config {
    pub interface: String,
    /// Ausente conserva los resolutores legacy; id8 explícito para instancias por red.
    pub resolver_owner: Option<String>,
    pub listen: SocketAddr,
    pub handshake_cookie_threshold_per_second: NonZeroU32,
    pub ipc_socket: PathBuf,
    pub status_socket: Option<PathBuf>,
    pub status_gid: Option<u32>,
    pub advertise_routes: Vec<String>,
    pub noise_key_file: PathBuf,
    pub identity_key_file: PathBuf,
    pub config_file: PathBuf,
    pub state_dir: PathBuf,
    pub network_id: NetworkId,
    pub device_id: DeviceId,
    pub trust_anchor: PublicKey,
    pub sync: Option<SyncConfig>,
    pub coordinator: Option<CoordinatorConfig>,
    pub services: ServicesConfig,
}

/// Publicación de servicios (ADR-024, D1/D3/D4): apagada por defecto; nunca añade servicios, solo
/// quita (`exclude`) y rotula (`entry`) los detectados.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServicesConfig {
    #[serde(default)]
    pub publish: bool,
    #[serde(default)]
    pub exclude: Vec<u16>,
    #[serde(default)]
    pub entry: Vec<ServiceEntry>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceEntry {
    pub port: u16,
    pub label: Option<String>,
    #[serde(default)]
    pub scheme: crate::services::Scheme,
}

/// Mismo límite que el control plane para la etiqueta de un servicio.
const MAX_LABEL_CHARS: usize = 32;

impl ServicesConfig {
    fn validate(&self) -> Result<(), String> {
        if self.exclude.contains(&0) {
            return Err("services.exclude: los puertos van de 1 a 65535".into());
        }
        let mut ports = std::collections::HashSet::new();
        for e in &self.entry {
            if e.port == 0 || !ports.insert(e.port) {
                return Err("services.entry: puertos de 1 a 65535 y sin repetir".into());
            }
            if e.label.as_deref().is_some_and(|l| {
                crate::names::accept(l).is_none_or(|l| l.chars().count() > MAX_LABEL_CHARS)
            }) {
                return Err(format!(
                    "services.entry (puerto {}): label de 1 a {MAX_LABEL_CHARS} caracteres sin controles",
                    e.port
                ));
            }
        }
        Ok(())
    }

    /// Recarga en caliente (orden `services-reload`): relee el fichero con las mismas reglas que el
    /// arranque y adopta SOLO `[services]`; si algo no valida, `self` queda intacto.
    pub fn reload(&mut self, path: &Path) -> Result<(), String> {
        *self = Config::load(path)?.services;
        Ok(())
    }

    /// Lista a publicar: los detectados sin los excluidos, con etiqueta y esquema de su entrada.
    pub fn published(
        &self,
        detected: &[crate::services::Service],
    ) -> Vec<crate::services::PeerService> {
        detected
            .iter()
            .filter(|s| !self.exclude.contains(&s.port))
            .map(|s| {
                let entry = self.entry.iter().find(|e| e.port == s.port);
                crate::services::PeerService {
                    port: s.port,
                    proto: s.proto,
                    scheme: entry.map(|e| e.scheme).unwrap_or_default(),
                    label: entry
                        .and_then(|e| e.label.as_deref())
                        .and_then(crate::names::accept),
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncConfig {
    pub url: String,
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    /// Laboratorio: permite `http://` hacia un host que no sea loopback.
    #[serde(default)]
    pub insecure_http: bool,
}

fn default_interval() -> u64 {
    60
}

fn default_cookie_threshold() -> NonZeroU32 {
    atenea_one_crypto::cookie::DEFAULT_THRESHOLD
}

/// Coordinator y STUN propios (docs/protocol/coordinator-v1.md §4). No es de confianza: solo aporta pistas.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoordinatorConfig {
    pub url: String,
    /// Dos puertos del MISMO servidor STUN (`host:3478`, `host:3479`), en ese orden.
    pub stun: Vec<String>,
    #[serde(default)]
    pub relay_ca_file: Option<PathBuf>,
    #[serde(default = "default_relay")]
    pub relay: String,
    /// Laboratorio: permite `http://` hacia un host que no sea loopback.
    #[serde(default)]
    pub insecure_http: bool,
}

/// URL del plano de control: `https` siempre; `http` solo hacia loopback o con `insecure_http`.
fn control_url_ok(uri: &ureq::http::Uri, insecure_http: bool) -> bool {
    match uri.scheme_str() {
        Some("https") => true,
        Some("http") => {
            insecure_http
                || uri.host().is_some_and(|h| {
                    h == "localhost"
                        || h.trim_matches(['[', ']'])
                            .parse::<std::net::IpAddr>()
                            .is_ok_and(|ip| ip.is_loopback())
                })
        }
        _ => false,
    }
}

fn default_relay() -> String {
    "auto".into()
}

impl CoordinatorConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.relay.as_str(), "auto" | "off") {
            return Err("coordinator.relay: se espera auto u off".into());
        }
        if let Some(path) = &self.relay_ca_file {
            crate::relay::load_roots(Some(path))?;
        }
        let uri: ureq::http::Uri = self.url.parse().map_err(|_| "coordinator.url inválida")?;
        if !control_url_ok(&uri, self.insecure_http)
            || uri.host().is_none()
            || uri.authority().is_some_and(|a| a.as_str().contains('@'))
            || uri.query().is_some()
            || self.url.contains('#')
        {
            return Err("coordinator: URL https (http solo en loopback o con insecure_http) sin credenciales, query ni fragmento".into());
        }
        if self.stun.len() != 2
            || self.stun.iter().any(|s| {
                s.rsplit_once(':')
                    .is_none_or(|(h, p)| h.is_empty() || p.parse::<u16>().is_err())
            })
        {
            return Err("coordinator.stun: se esperan exactamente dos entradas host:puerto".into());
        }
        Ok(())
    }
}

impl SyncConfig {
    pub fn endpoint(&self) -> Result<String, String> {
        let uri: ureq::http::Uri = self.url.parse().map_err(|_| "sync.url inválida")?;
        if !control_url_ok(&uri, self.insecure_http)
            || uri.host().is_none()
            || uri.authority().is_some_and(|a| a.as_str().contains('@'))
            || uri.query().is_some()
            || self.url.contains('#')
            || self.interval_secs < 5
        {
            return Err(
                "sync: URL https (http solo en loopback o con insecure_http) sin credenciales, query ni fragmento e intervalo mínimo de 5 s"
                    .into(),
            );
        }
        Ok(format!(
            "{}/api/v1/device/config",
            self.url.trim_end_matches('/')
        ))
    }
}

/// Lee `agent.toml` en Unix y, desde el propio descriptor abierto (sin carrera entre comprobar y leer), exige
/// que lo escriba solo su dueño (root o el dueño del directorio) y no el grupo ni otros: el fichero fija el ancla
/// de confianza y qué comandos de red se aplican.
#[cfg(not(windows))]
fn read_trusted(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if !meta.is_file() {
            return Err(std::io::Error::other("no es un fichero regular"));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(std::io::Error::other(
                "escribible por el grupo u otros (se exige 0644 o más estricto)",
            ));
        }
        if meta.uid() != 0 && meta.uid() != std::fs::metadata(parent)?.uid() {
            return Err(std::io::Error::other(
                "su propietario no es root ni el del directorio",
            ));
        }
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        // En Windows el TOML lleva el ancla de confianza: exige DACL protegida y propietario SYSTEM/BA.
        #[cfg(windows)]
        let text = PrivateFiles::read(path)
            .and_then(|b| String::from_utf8(b).map_err(std::io::Error::other))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        #[cfg(not(windows))]
        let text = read_trusted(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let raw: RawConfig = toml::from_str(text).map_err(|e| e.to_string())?;
        if raw.resolver_owner.as_ref().is_some_and(|owner| {
            owner.len() != 8
                || !owner
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err("resolver_owner: se esperan 8 dígitos hex en minúsculas (id8)".into());
        }
        if raw.interface.is_empty()
            || raw.interface.len() > 15
            || raw.interface.starts_with('-')
            || !raw
                .interface
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(
                "interface: se esperan 1..15 caracteres ASCII alfanuméricos, _ o - (atenea-one<N>)"
                    .into(),
            );
        }
        if raw
            .status_socket
            .as_ref()
            .is_some_and(|path| path == &raw.ipc_socket)
        {
            return Err("status_socket debe ser distinto de ipc_socket".into());
        }
        if raw.status_gid.is_some() && raw.status_socket.is_none() {
            return Err("status_gid requiere status_socket".into());
        }
        if raw.advertise_routes.len() > 8 {
            return Err("advertise_routes: máximo 8 prefijos".into());
        }
        for route in &raw.advertise_routes {
            let prefix = route.split_once('/').and_then(|(addr, len)| {
                Some(Prefix {
                    addr: addr.parse().ok()?,
                    len: len.parse().ok()?,
                })
            });
            if prefix.is_none_or(|prefix| !prefix.valid_route()) {
                return Err(
                    "advertise_routes: se requieren prefijos privados canónicos según ADR-007"
                        .into(),
                );
            }
        }
        if let Some(sync) = &raw.sync {
            sync.endpoint()?;
        }
        if let Some(c) = &raw.coordinator {
            c.validate()?;
        }
        let services = raw.services.unwrap_or_default();
        services.validate()?;
        Ok(Config {
            network_id: hex::decode::<16>(&raw.network_id)
                .ok_or("network_id: se esperan 32 dígitos hex")?,
            device_id: hex::decode::<16>(&raw.device_id)
                .ok_or("device_id: se esperan 32 dígitos hex")?,
            trust_anchor: hex::decode::<32>(&raw.trust_anchor)
                .ok_or("trust_anchor: se esperan 64 dígitos hex")?,
            interface: raw.interface,
            resolver_owner: raw.resolver_owner,
            listen: raw.listen,
            handshake_cookie_threshold_per_second: raw.handshake_cookie_threshold_per_second,
            ipc_socket: raw.ipc_socket,
            status_socket: raw.status_socket,
            status_gid: raw.status_gid,
            advertise_routes: raw.advertise_routes,
            noise_key_file: raw.noise_key_file,
            identity_key_file: raw.identity_key_file,
            config_file: raw.config_file,
            state_dir: raw.state_dir,
            sync: raw.sync,
            services,
            coordinator: raw.coordinator,
        })
    }
}

/// Resuelve credenciales sin depender del entorno global en las pruebas.
fn resolve_key_path(path: &Path, directory: Option<&Path>) -> Result<PathBuf, String> {
    let Some(name) = path
        .to_str()
        .and_then(|path| path.strip_prefix("credential:"))
    else {
        return Ok(path.to_owned());
    };
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.contains("..") {
        return Err("credential: nombre vacío o inseguro".into());
    }
    let directory = directory
        .filter(|directory| !directory.as_os_str().is_empty())
        .ok_or("credential: CREDENTIALS_DIRECTORY no definido")?;
    Ok(directory.join(name))
}

/// Lee 32 bytes hex de una clave sin acceso a grupo/otros, incluidas credenciales de systemd.
fn load_seed(path: &Path) -> Result<Zeroizing<[u8; 32]>, String> {
    let directory = std::env::var_os("CREDENTIALS_DIRECTORY").map(PathBuf::from);
    load_seed_from_directory(path, directory.as_deref())
}

fn load_seed_from_directory(
    path: &Path,
    directory: Option<&Path>,
) -> Result<Zeroizing<[u8; 32]>, String> {
    let path = resolve_key_path(path, directory)?;
    let text = PrivateFiles::read_secret(&path)?;
    hex::decode::<32>(&text)
        .map(Zeroizing::new)
        .ok_or_else(|| format!("{}: se esperan 64 dígitos hex", path.display()))
}

pub fn load_noise_key(path: &Path) -> Result<StaticKeypair, String> {
    Ok(StaticKeypair::from_private(&*load_seed(path)?))
}

pub fn load_identity_key(path: &Path) -> Result<SigningKey, String> {
    Ok(signing_key(*load_seed(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_toml_with_inherited_acl_is_rejected() {
        let path = std::env::temp_dir().join(format!("atenea-one-cfg-{}.toml", std::process::id()));
        std::fs::write(&path, GOOD).unwrap();
        let result = Config::load(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(result.unwrap_err().contains("DACL"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_toml_writable_by_group_or_others_is_rejected() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("atenea-one-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent.toml");
        std::fs::write(&path, GOOD).unwrap();
        let load = |mode| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            Config::load(&path)
        };
        let (strict, shared, open) = (load(0o600), load(0o664), load(0o666));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(strict.is_ok());
        assert!(shared.unwrap_err().contains("escribible"));
        assert!(open.unwrap_err().contains("escribible"));
    }

    const GOOD: &str = r#"
interface = "atenea-one0"
listen = "0.0.0.0:51820"
ipc_socket = "/s"
noise_key_file = "/n"
identity_key_file = "/i"
config_file = "/c"
state_dir = "/d"
network_id = "00112233445566778899aabbccddeeff"
device_id = "ffeeddccbbaa99887766554433221100"
trust_anchor = "0000000000000000000000000000000000000000000000000000000000000001"
"#;

    #[test]
    fn parses_valid() {
        let c = Config::parse(GOOD).unwrap();
        assert_eq!(c.interface, "atenea-one0");
        assert_eq!(c.device_id[0], 0xff);
        assert!(c.advertise_routes.is_empty());
        assert!(c.status_socket.is_none());
        assert!(c.status_gid.is_none());
        assert_eq!(c.handshake_cookie_threshold_per_second.get(), 100);
    }

    #[test]
    fn services_default_to_not_publishing() {
        let s = Config::parse(GOOD).unwrap().services;
        assert!(!s.publish && s.exclude.is_empty() && s.entry.is_empty());
        assert!(
            !Config::parse(&format!("{GOOD}\n[services]"))
                .unwrap()
                .services
                .publish
        );
    }

    #[test]
    fn services_valid_configuration() {
        let c = Config::parse(&format!(
            "{GOOD}\n[services]\npublish = true\nexclude = [22, 5432]\n\
             [[services.entry]]\nport = 8080\nlabel = \"Panel\"\n\
             [[services.entry]]\nport = 8443\nscheme = \"https\"\n\
             [[services.entry]]\nport = 9000\nlabel = \"{}\"\n",
            "ñ".repeat(32)
        ))
        .unwrap()
        .services;
        assert!(c.publish);
        assert_eq!(c.exclude, [22, 5432]);
        assert_eq!(c.entry.len(), 3);
        assert_eq!(c.entry[0].scheme, crate::services::Scheme::Http);
        assert_eq!(c.entry[1].scheme, crate::services::Scheme::Https);
        assert!(c.entry[1].label.is_none());
    }

    #[test]
    fn services_invalid_configuration_is_rejected() {
        let entry = |body: &str| format!("{GOOD}\n[[services.entry]]\n{body}\n");
        for bad in [
            format!("{GOOD}\n[services]\nexclude = [0]"),
            format!("{GOOD}\n[services]\nexclude = [65536]"),
            format!("{GOOD}\n[services]\nsurprise = 1"),
            format!("{GOOD}\n[services]\npublish = \"yes\""),
            entry("port = 0"),
            entry("port = 65536"),
            entry("port = 80\nscheme = \"ftp\""),
            entry("port = 80\nproto = \"tcp\""),
            entry("port = 80\nlabel = \"\""),
            entry("port = 80\nlabel = \"   \""),
            entry(&format!("port = 80\nlabel = \"{}\"", "x".repeat(33))),
            entry("port = 80\nlabel = \"mal\\u202etexto\""),
            entry("port = 80\nlabel = \"salto\\nde línea\""),
            format!(
                "{}{}",
                entry("port = 80"),
                "[[services.entry]]\nport = 80\n"
            ),
        ] {
            assert!(Config::parse(&bad).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn services_reload_adopts_only_valid_services_and_keeps_the_rest_on_error() {
        let dir =
            std::env::temp_dir().join(format!("atenea-one-svc-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent.toml");
        let write = |extra: &str| std::fs::write(&path, format!("{GOOD}\n{extra}\n")).unwrap();
        write("");
        let mut services = Config::load(&path).unwrap().services;
        assert!(!services.publish);
        write("[services]\npublish = true\nexclude = [22]");
        services.reload(&path).unwrap();
        assert!(services.publish && services.exclude == [22]);
        // Inválida: error y estado intacto.
        write("[services]\npublish = false\nexclude = [0]");
        assert!(services.reload(&path).is_err());
        assert!(services.publish && services.exclude == [22]);
        // Fichero ausente: igual.
        std::fs::remove_file(&path).unwrap();
        assert!(services.reload(&path).is_err());
        assert!(services.publish);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resolver_owner_es_explicito_y_no_se_infiere_de_network_id() {
        assert!(Config::parse(GOOD).unwrap().resolver_owner.is_none());
        assert_eq!(
            Config::parse(&format!("{GOOD}\nresolver_owner = \"0000000a\""))
                .unwrap()
                .resolver_owner
                .as_deref(),
            Some("0000000a")
        );
        for owner in [
            "",
            "0000000",
            "000000000",
            "0000000A",
            "../red/a",
            "gggggggg",
        ] {
            assert!(Config::parse(&format!("{GOOD}\nresolver_owner = \"{owner}\"")).is_err());
        }
    }
    #[test]
    fn cookie_threshold_is_a_positive_u32() {
        for value in [1, 100, u32::MAX] {
            let cfg = Config::parse(&format!(
                "{GOOD}\nhandshake_cookie_threshold_per_second = {value}"
            ))
            .unwrap();
            assert_eq!(cfg.handshake_cookie_threshold_per_second.get(), value);
        }
        for value in ["0", "-1", "4294967296", "1.5", "\"100\""] {
            assert!(
                Config::parse(&format!(
                    "{GOOD}\nhandshake_cookie_threshold_per_second = {value}"
                ))
                .is_err()
            );
        }
    }

    #[test]
    fn routes_and_status_options_validate() {
        let text = format!(
            "{GOOD}\nstatus_socket = \"/status\"\nstatus_gid = 42\nadvertise_routes = [\"10.0.0.0/8\", \"172.16.0.0/12\", \"192.168.0.0/16\", \"100.64.0.0/10\", \"fd12:3456::/32\"]"
        );
        let cfg = Config::parse(&text).unwrap();
        assert_eq!(cfg.advertise_routes.len(), 5);
        assert_eq!(cfg.status_socket.as_deref(), Some(Path::new("/status")));
        assert_eq!(cfg.status_gid, Some(42));
        assert!(Config::parse(&format!("{GOOD}\nstatus_gid = 42")).is_err());
        assert!(Config::parse(&format!("{GOOD}\nstatus_socket = \"/s\"")).is_err());
        for route in [
            "0.0.0.0/0",
            "::/0",
            "8.8.8.0/24",
            "127.0.0.0/8",
            "169.254.0.0/16",
            "224.0.0.0/8",
            "192.0.2.0/24",
            "10.0.0.0/7",
            "172.0.0.0/8",
            "100.0.0.0/8",
            "fc00::/7",
            "fd00::/31",
            "fe80::/64",
            "2001:db8::/32",
            "192.168.1.1/24",
            "10.0.0.0/33",
            "invalid",
        ] {
            assert!(
                Config::parse(&format!("{GOOD}\nadvertise_routes = [\"{route}\"]")).is_err(),
                "{route}"
            );
        }
        assert!(
            Config::parse(&format!(
                "{GOOD}\nadvertise_routes = [{}]",
                ["\"10.0.0.0/8\""; 9].join(",")
            ))
            .is_err()
        );
        for interface in [
            "",
            ".",
            "..",
            "bad.name",
            "-bad",
            "bad name",
            "bad;name",
            "bad\nname",
            "á",
            "abcdefghijklmnop",
        ] {
            assert!(
                Config::parse(&GOOD.replace("atenea-one0", interface)).is_err(),
                "{interface}"
            );
        }
    }

    #[test]
    fn optional_sync_defaults_and_validation() {
        assert!(Config::parse(GOOD).unwrap().sync.is_none());
        let text = format!("{GOOD}\n[sync]\nurl = \"https://example.test\"");
        let plain = text.replace("https://", "http://");
        assert!(Config::parse(&plain).is_err());
        assert!(Config::parse(&plain.replace("example.test", "127.0.0.1:8080")).is_ok());
        assert!(Config::parse(&plain.replace("example.test", "localhost")).is_ok());
        assert!(Config::parse(&format!("{plain}\ninsecure_http = true")).is_ok());
        assert_eq!(
            Config::parse(&text).unwrap().sync.unwrap().interval_secs,
            60
        );
        assert!(Config::parse(&format!("{text}\ninterval_secs = 4")).is_err());
        assert!(Config::parse(&format!("{text}\ninterval_secs = 5")).is_ok());
        assert!(Config::parse(&text.replace("https://", "ftp://")).is_err());
        assert!(Config::parse(&text.replace("example.test", "example.test/?token=x")).is_err());
    }

    #[test]
    fn rejects_invalid() {
        assert!(Config::parse(&GOOD.replace("00112233445566778899aabbccddeeff", "00")).is_err());
        assert!(
            Config::parse(&GOOD.replace("state_dir = \"/d\"", "state_dir = \"/d\"\nextra = 1"))
                .is_err()
        );
        assert!(Config::parse(&GOOD.replace("trust_anchor", "anchor")).is_err());
        assert!(Config::parse("").is_err());
    }

    #[test]
    fn relay_options_default_and_validate() {
        let base = format!(
            "{GOOD}\n[coordinator]\nurl = \"https://coord.test\"\nstun = [\"stun.test:1\", \"stun.test:2\"]"
        );
        let c = Config::parse(&base).unwrap().coordinator.unwrap();
        assert_eq!(c.relay, "auto");
        assert!(c.relay_ca_file.is_none());
        assert!(Config::parse(&format!("{base}\nrelay = \"off\"")).is_ok());
        assert!(Config::parse(&format!("{base}\nrelay = \"invalid\"")).is_err());
        assert!(
            Config::parse(&format!("{base}\nrelay_ca_file = \"/nonexistent/ca.pem\"")).is_err()
        );
        let plain = base.replace("https://", "http://");
        assert!(Config::parse(&plain).is_err());
        assert!(Config::parse(&format!("{plain}\ninsecure_http = true")).is_ok());
        assert!(Config::parse(&plain.replace("coord.test", "[::1]:8081")).is_ok());
    }
}

#[cfg(test)]
mod phase7_tests {
    use super::*;

    #[test]
    fn credentials_resolve_without_changing_environment() {
        let directory = Path::new("/run/credentials/atenea-one");
        assert_eq!(
            resolve_key_path(Path::new("credential:noise.key"), Some(directory)).unwrap(),
            directory.join("noise.key")
        );
        assert_eq!(
            resolve_key_path(Path::new("/etc/key"), None).unwrap(),
            Path::new("/etc/key")
        );
        assert!(resolve_key_path(Path::new("credential:key"), None).is_err());
        assert!(resolve_key_path(Path::new("credential:key"), Some(Path::new(""))).is_err());
        for name in [
            "",
            "../key",
            "/key",
            "key/name",
            "key..name",
            "..",
            r"key\name",
            r"C:\key",
            "key:stream",
        ] {
            assert!(
                resolve_key_path(Path::new(&format!("credential:{name}")), Some(directory))
                    .is_err()
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn credential_files_keep_strict_permissions() {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "atenea-one-credential-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("noise.key");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        file.write_all("01".repeat(32).as_bytes()).unwrap();
        assert_eq!(
            *load_seed_from_directory(Path::new("credential:noise.key"), Some(&directory)).unwrap(),
            [1; 32]
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(
            load_seed_from_directory(Path::new("credential:noise.key"), Some(&directory)).is_err()
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
