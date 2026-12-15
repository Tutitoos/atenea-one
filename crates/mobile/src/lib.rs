// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! API que ven las apps de Android e iPhone (ADR-035). UniFFI genera de aquí los enlaces de Kotlin y Swift.
//!
//! La app crea un [`TunChannels`], lo conecta a su lado nativo (`packetFlow` en iOS) y llama a
//! [`start`]. El motor corre en un hilo propio con su runtime de Tokio; la app solo lee estado
//! con [`Session::status`] y [`Session::network_state`], y aplica la red que el motor pide.

use atenea_one_core::{CHANNEL_DEPTH, MobileNetwork, NetworkState, TunDevice, run};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

mod health;
mod notify;
mod ops;
mod ping;
pub use ops::install_storage_key;

uniffi::setup_scaffolding!();

const SOCKET_NAME: &str = "a.sock";
/// `sun_path` mide 104 bytes en iOS y macOS y `bind` exige que quepa el NUL: 103 de ruta.
const MAX_SOCKET_PATH: usize = 103;
/// Lo que el IPC añade al directorio de estado: `/.<8 hex>/s` del directorio temporal donde crea el
/// socket antes de renombrarlo a `a.sock` (ver `local_ipc::bind`); `/a.sock` es más corto.
const SOCKET_EXTRA: usize = 12;
const STOP_DEADLINE: Duration = Duration::from_secs(5);
const INTERFACE: &str = "atenea0";

/// Solo puede haber un motor a la vez por proceso: comparte el puerto y los ficheros de estado.
static ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, uniffi::Error)]
pub enum MobileError {
    AlreadyRunning,
    NotRunning,
    StateDirTooLong,
    StopTimedOut,
    InvalidConfig {
        reason: String,
    },
    /// Una operación de la interfaz falló; `reason` es el texto para el usuario.
    Operation {
        reason: String,
    },
}

impl std::fmt::Display for MobileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyRunning => f.write_str("ya hay una sesión en marcha"),
            Self::NotRunning => f.write_str("no hay ninguna sesión en marcha"),
            Self::StateDirTooLong => write!(
                f,
                "la ruta del directorio de estado es demasiado larga para el socket local (máximo {} bytes)",
                MAX_SOCKET_PATH - SOCKET_EXTRA
            ),
            Self::StopTimedOut => f.write_str("el motor no terminó a tiempo"),
            Self::InvalidConfig { reason } => write!(f, "configuración inválida: {reason}"),
            // El texto ya es lo que ve el usuario: la SPA lo muestra tal cual.
            Self::Operation { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for MobileError {}

/// `config_toml` lleva los campos del agente salvo `interface`, `ipc_socket`, `state_dir`,
/// `noise_key_file`, `identity_key_file` y `config_file`, que fija el propio `start` dentro de
/// `state_dir` (`noise.key`, `identity.key`, `config.bin`).
#[derive(uniffi::Record)]
pub struct MobileConfig {
    pub state_dir: String,
    pub config_toml: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StatusSnapshot {
    Stopped,
    Starting,
    Running,
    Failed { reason: String },
}

/// Lo que el motor pide aplicar en la VPN del sistema.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct NetworkSnapshot {
    /// `ip/longitud`, p. ej. `10.1.0.2/32`.
    pub addrs: Vec<String>,
    pub routes: Vec<String>,
    pub dns_servers: Vec<String>,
    pub dns_domains: Vec<String>,
    pub mtu: u32,
}

impl From<NetworkState> for NetworkSnapshot {
    fn from(s: NetworkState) -> Self {
        let dns = s.dns.unwrap_or_default();
        Self {
            addrs: s
                .addrs
                .iter()
                .map(|(ip, len)| format!("{ip}/{len}"))
                .collect(),
            routes: s.routes,
            dns_servers: dns.servers.iter().map(ToString::to_string).collect(),
            dns_domains: dns.domains,
            mtu: u32::try_from(s.mtu).unwrap_or(u32::MAX),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Los valores guardados son simples: tras un pánico en otro hilo siguen siendo coherentes.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Extremos que usa el motor: lo que entra de la app y lo que sale hacia ella.
type EngineSide = (mpsc::Receiver<Vec<u8>>, mpsc::Sender<Vec<u8>>);

/// Paquetes IP entre el lado nativo y el motor. Se crea uno por sesión.
#[derive(uniffi::Object)]
pub struct TunChannels {
    to_engine: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    from_engine: Mutex<mpsc::Receiver<Vec<u8>>>,
    engine_side: Mutex<Option<EngineSide>>,
    /// Ping en curso: sus respuestas no se entregan al lado nativo.
    tap: Mutex<Option<ping::Tap>>,
}

#[uniffi::export]
impl TunChannels {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        let (to_engine, engine_rx) = mpsc::channel(CHANNEL_DEPTH);
        let (engine_tx, from_engine) = mpsc::channel(CHANNEL_DEPTH);
        Arc::new(Self {
            to_engine: Mutex::new(Some(to_engine)),
            from_engine: Mutex::new(from_engine),
            engine_side: Mutex::new(Some((engine_rx, engine_tx))),
            tap: Mutex::new(None),
        })
    }

    /// Entrega al motor un paquete que sale de la app. Si la cola está llena se descarta, como haría
    /// una interfaz saturada; nunca bloquea.
    pub fn push_packet(&self, packet: Vec<u8>) {
        if let Some(tx) = lock(&self.to_engine).as_ref() {
            let _ = tx.try_send(packet);
        }
    }

    /// El lado nativo avisa de que su origen de paquetes terminó (el `packetFlow` o el descriptor se
    /// cerró): el motor deja la sesión en `Failed`. Soltar el objeto sin llamarlo no cierra nada.
    pub fn end_input(&self) {
        lock(&self.to_engine).take();
    }

    /// Espera el siguiente paquete que el motor manda a la app. Bloquea el hilo que lo llama (la app
    /// lo hace desde uno propio); devuelve `None` cuando la sesión termina.
    pub fn next_outbound(&self) -> Option<Vec<u8>> {
        loop {
            let packet = lock(&self.from_engine).blocking_recv()?;
            let tapped = lock(&self.tap).as_ref().is_some_and(|t| t.take(&packet));
            if !tapped {
                return Some(packet);
            }
        }
    }
}

impl TunChannels {
    fn set_tap(&self, tap: Option<ping::Tap>) {
        *lock(&self.tap) = tap;
    }

    /// Instala el tap solo si no hay otro ping en curso.
    fn set_tap_if_free(&self, tap: ping::Tap) -> bool {
        let mut slot = lock(&self.tap);
        slot.is_none() && {
            *slot = Some(tap);
            true
        }
    }
}

struct Shared {
    status: Mutex<StatusSnapshot>,
    net: MobileNetwork,
}

impl Shared {
    fn set(&self, s: StatusSnapshot) {
        *lock(&self.status) = s;
    }
}

/// Libera el derecho a arrancar otro motor cuando el hilo termina, sea cual sea la causa.
struct ActiveGuard;

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

#[derive(uniffi::Object)]
pub struct Session {
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Mantiene vivos los canales mientras dure la sesión, aunque la app suelte su referencia.
    _tun: Arc<TunChannels>,
    socket: std::path::PathBuf,
    notify: Mutex<notify::State>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Una sesión abandonada no debe dejar el motor ocupando el puerto y el derecho de arranque.
        let _ = self.stop.send(true);
    }
}

#[uniffi::export]
impl Session {
    pub fn status(&self) -> StatusSnapshot {
        lock(&self.shared.status).clone()
    }

    pub fn network_state(&self) -> NetworkSnapshot {
        self.shared.net.snapshot().into()
    }

    /// Avisos que merece el estado actual del agente (red caída o recuperada, par por relay, certificado por
    /// caducar). La capa nativa lo llama cada pocos segundos y entrega cada texto al sistema si el usuario
    /// activó los avisos; la primera llamada solo toma la referencia y no avisa de nada.
    pub fn notices(&self) -> Vec<String> {
        let status = ops::ask(&self.socket, "status")
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        lock(&self.notify).sample(status.as_ref(), now)
    }

    /// La capa nativa entrega los prefijos (`10.0.0.0/24`, `fd00::/64`) de las redes locales del teléfono: el
    /// motor los trata como rutas de otra interfaz, así que una ruta aprobada que solape una LAN local queda
    /// en `conflict` (la LAN gana) y no la tapa. Se puede llamar en cualquier momento: el cambio se aplica en
    /// el siguiente refresco de la configuración. Un prefijo mal escrito rechaza toda la lista.
    pub fn set_local_prefixes(&self, prefixes: Vec<String>) -> Result<(), MobileError> {
        let parsed = prefixes
            .iter()
            .map(|text| parse_prefix(text))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| MobileError::Operation {
                reason: "prefijo local no válido".into(),
            })?;
        self.shared.net.set_host_routes(parsed);
        Ok(())
    }

    /// Pide la parada y espera hasta cinco segundos a que el motor libere sus recursos. Tras `StopTimedOut` el hilo
    /// sigue registrado: otra llamada vuelve a esperar a que termine en vez de responder `NotRunning`.
    pub fn stop(&self) -> Result<(), MobileError> {
        let mut slot = lock(&self.thread);
        if slot.is_none() {
            return Err(MobileError::NotRunning);
        }
        let _ = self.stop.send(true);
        join_within(&mut slot, STOP_DEADLINE)
    }

    /// `device_ping`: cinco ecos ICMP al par cuya dirección de túnel es `address`, por el túnel de esta
    /// sesión. Devuelve el resumen en JSON (el que valida `pingResult` de la SPA). Bloquea unos 5 s.
    pub fn ping(&self, address: String) -> Result<String, MobileError> {
        let fail = |reason: &str| {
            Err(MobileError::Operation {
                reason: reason.into(),
            })
        };
        let Ok(peer) = address.parse::<std::net::Ipv4Addr>() else {
            return fail("dirección IPv4 no válida");
        };
        let status =
            ops::ask(&self.socket, "status").map_err(|reason| MobileError::Operation { reason })?;
        let status: serde_json::Value = serde_json::from_str(&status).unwrap_or_default();
        let is_peer = status["peers"].as_array().is_some_and(|peers| {
            peers.iter().any(|p| {
                p["addrs"].as_array().is_some_and(|addrs| {
                    addrs
                        .iter()
                        .any(|a| a.as_str().and_then(|a| a.parse().ok()) == Some(peer))
                })
            })
        });
        if !is_peer {
            return fail("la dirección no pertenece a un par de esta red");
        }
        let Some(me) = self.network_state().addrs.iter().find_map(|a| {
            a.split('/')
                .next()
                .and_then(|ip| ip.parse::<std::net::Ipv4Addr>().ok())
        }) else {
            return fail("el túnel aún no tiene dirección");
        };
        ping::run(&self._tun, me, peer, ping::SLOT)
            .map_err(|reason| MobileError::Operation { reason })
    }
}

/// Espera a que termine el hilo del hueco y solo entonces lo retira; si no termina a tiempo lo deja donde está.
fn join_within(
    slot: &mut Option<std::thread::JoinHandle<()>>,
    limit: Duration,
) -> Result<(), MobileError> {
    let deadline = Instant::now() + limit;
    while slot.as_ref().is_some_and(|h| !h.is_finished()) {
        if Instant::now() >= deadline {
            // El hilo sigue y conserva `ACTIVE` hasta que termine de verdad.
            return Err(MobileError::StopTimedOut);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(handle) = slot.take() {
        let _ = handle.join();
    }
    Ok(())
}

fn socket_path_len(state_dir: &str) -> usize {
    state_dir.len() + SOCKET_EXTRA
}

fn toml_string(path: &Path) -> String {
    // Una cadena literal TOML con comillas básicas: se escapan barra invertida y comillas.
    let s = path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{s}\"")
}

fn parse_prefix(text: &str) -> Option<atenea_one_identity::Prefix> {
    let (addr, len) = text.split_once('/')?;
    let addr: std::net::IpAddr = addr.parse().ok()?;
    let len: u8 = len.parse().ok()?;
    (len <= if addr.is_ipv4() { 32 } else { 128 })
        .then_some(atenea_one_identity::Prefix { addr, len })
}

#[uniffi::export]
pub fn start(config: MobileConfig, tun: Arc<TunChannels>) -> Result<Arc<Session>, MobileError> {
    ops::vault_ready()?;
    if socket_path_len(&config.state_dir) > MAX_SOCKET_PATH {
        return Err(MobileError::StateDirTooLong);
    }
    if ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(MobileError::AlreadyRunning);
    }
    // Desde aquí, cualquier salida anticipada libera el derecho al soltar `guard`.
    let guard = ActiveGuard;
    let dir = Path::new(&config.state_dir);
    std::fs::create_dir_all(dir).map_err(|e| MobileError::InvalidConfig {
        reason: format!("state_dir: {e}"),
    })?;
    // El motor se niega a usar un directorio de estado que no sea solo del propietario; el que crea la
    // app (o `run-as` en el laboratorio) suele nacer con permisos de grupo.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| {
            MobileError::InvalidConfig {
                reason: format!("state_dir: {e}"),
            }
        })?;
    }
    let path = dir.join("agent.toml");
    let fixed = format!(
        "interface = \"{INTERFACE}\"\nipc_socket = {}\nstate_dir = {}\nnoise_key_file = {}\nidentity_key_file = {}\nconfig_file = {}\n",
        toml_string(&dir.join(SOCKET_NAME)),
        toml_string(dir),
        toml_string(&dir.join("noise.key")),
        toml_string(&dir.join("identity.key")),
        toml_string(&dir.join("config.bin")),
    );
    std::fs::write(&path, format!("{fixed}{}", config.config_toml)).map_err(|e| {
        MobileError::InvalidConfig {
            reason: format!("agent.toml: {e}"),
        }
    })?;
    run::check_config(&path).map_err(|reason| MobileError::InvalidConfig { reason })?;

    let (engine_rx, engine_tx) =
        lock(&tun.engine_side)
            .take()
            .ok_or_else(|| MobileError::InvalidConfig {
                reason: "este TunChannels ya se usó; crea uno nuevo por sesión".into(),
            })?;

    let shared = Arc::new(Shared {
        status: Mutex::new(StatusSnapshot::Starting),
        net: MobileNetwork::default(),
    });
    let (stop_tx, stop_rx) = watch::channel(false);
    let device = TunDevice::from_channels(INTERFACE, engine_rx, engine_tx);
    let thread = {
        let shared = shared.clone();
        let net = shared.net.clone();
        std::thread::Builder::new()
            .name("atenea-one-engine".into())
            .spawn(move || {
                let _guard = guard;
                let result = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .map_err(|e| format!("runtime: {e}"))
                    .and_then(|rt| {
                        let ready = shared.clone();
                        let result =
                            rt.block_on(run::run_with(path, device, net, stop_rx, move || {
                                ready.set(StatusSnapshot::Running);
                            }));
                        // El HTTP síncrono de las tareas no se cancela: no esperar a esos hilos.
                        rt.shutdown_timeout(Duration::from_secs(2));
                        result
                    });
                shared.set(match result {
                    Ok(()) => StatusSnapshot::Stopped,
                    Err(reason) => StatusSnapshot::Failed { reason },
                });
            })
            .map_err(|e| MobileError::InvalidConfig {
                reason: format!("hilo del motor: {e}"),
            })?
    };
    Ok(Arc::new(Session {
        shared,
        stop: stop_tx,
        thread: Mutex::new(Some(thread)),
        _tun: tun,
        socket: dir.join(SOCKET_NAME),
        notify: Mutex::default(),
    }))
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    #[test]
    fn a_timed_out_stop_keeps_the_thread_so_a_later_stop_still_waits_for_it() {
        let mut slot = Some(std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(400));
        }));
        assert!(matches!(
            join_within(&mut slot, Duration::from_millis(40)),
            Err(MobileError::StopTimedOut)
        ));
        assert!(slot.is_some(), "el hilo sigue registrado tras el plazo");
        assert!(join_within(&mut slot, Duration::from_secs(5)).is_ok());
        assert!(slot.is_none());
    }
}
