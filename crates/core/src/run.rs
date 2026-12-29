// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::print_stdout, clippy::print_stderr)] // salida de CLI/arranque intencionada
//! Bucle de E/S: TUN, UDP, temporizador, recarga de configuración firmada e IPC.
//! Toda la lógica de protocolo vive en `engine`; la verificación, en `atenea-one-identity`.

use crate::config::{Config, load_identity_key, load_noise_key};
use crate::engine::{Engine, NatStatus, Out};
use crate::net::{self, Stun, from_wire, to_wire};
use crate::platform::private_files::PrivateFiles;
use crate::platform::{HostNetwork, Lifecycle, Platform, TunDevice};
use crate::relay::{RelayClient, RelayClientConfig, RelayEvent};
use crate::state;
use atenea_one_identity::{AgentState, LocalKeys, verify_config};
use atenea_one_nat_traversal::looks_like_stun;
use atenea_one_policies::prefix_contains;
use clap::{Parser, Subcommand};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::Notify;

#[derive(Parser)]
#[command(name = "atenea-one-agent", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Ejecuta el agente en primer plano (requiere CAP_NET_ADMIN).
    Run {
        #[arg(short, long)]
        config: PathBuf,
        /// Se conecta al Service Control Manager de Windows.
        #[arg(long, hide = !cfg!(target_os = "windows"))]
        service: bool,
    },
    /// Retira lo que el agente instaló en el sistema: en Linux su tabla nftables (las rutas y el DNS caen con la
    /// interfaz); en macOS y Windows también el DNS y, en Windows, las rutas y el adaptador huérfano.
    Cleanup {
        #[arg(short, long)]
        config: PathBuf,
    },
    /// Con el agente parado: borra solo la hora máxima observada (tras un reloj mal ajustado).
    /// Conserva versión, serial y anclas del estado anti-rollback.
    ResetClock {
        #[arg(short, long)]
        config: PathBuf,
    },
}

pub fn main() -> ExitCode {
    let cmd = Cli::parse().cmd;
    #[cfg(target_os = "windows")]
    if let Cmd::Run {
        config,
        service: true,
    } = &cmd
    {
        if let Err(error) = crate::platform::service::init_logging(log_level(), config) {
            eprintln!("diagnóstico del servicio: {error}");
            return ExitCode::FAILURE;
        }
    } else {
        tracing_subscriber::fmt().with_max_level(log_level()).init();
    }
    #[cfg(not(target_os = "windows"))]
    tracing_subscriber::fmt().with_max_level(log_level()).init();
    let config = match cmd {
        Cmd::Run { config, service } => {
            #[cfg(target_os = "windows")]
            if service {
                return match crate::platform::service::run_service(config) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        tracing::error!("{error}");
                        ExitCode::FAILURE
                    }
                };
            }
            #[cfg(not(target_os = "windows"))]
            if service {
                tracing::error!("--service sólo está disponible en Windows");
                return ExitCode::FAILURE;
            }
            config
        }
        Cmd::Cleanup { config } => {
            return match Config::load(&config).and_then(|cfg| {
                let mut netconf = crate::netconf::NetConf::new(
                    cfg.interface,
                    Default::default(),
                    cfg.resolver_owner,
                );
                netconf.cleanup()?;
                #[cfg(target_os = "windows")]
                netconf.remove_orphan_adapter()?;
                Ok(())
            }) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    tracing::error!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        Cmd::ResetClock { config } => {
            return match Config::load(&config).and_then(|cfg| state::reset_clock(&cfg.state_dir)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    tracing::error!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = rt.block_on(run(config));
    shutdown_runtime(rt);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Solo después de que `run` termine y libere TUN/red/IPC. Abortar una tarea
/// async no cancela su HTTP síncrono: no esperar indefinidamente a esos hilos.
pub(crate) fn shutdown_runtime(runtime: tokio::runtime::Runtime) {
    runtime.shutdown_timeout(Duration::from_secs(2));
}

/// Nivel desde `ATENEA_ONE_LOG` (error|warn|info|debug); por defecto info.
fn log_level() -> tracing::Level {
    match env_var_os("LOG").as_ref().and_then(|v| v.to_str()) {
        Some("error") => tracing::Level::ERROR,
        Some("warn") => tracing::Level::WARN,
        Some("debug") => tracing::Level::DEBUG,
        _ => tracing::Level::INFO,
    }
}

/// `ATENEA_ONE_<sufijo>`. Una `ATENEA_<sufijo>` antigua sin sustituta se ignora con aviso por la salida de error,
/// que es la del registro y existe antes de configurarlo (ADR-042).
pub(crate) fn env_var_os(suffix: &str) -> Option<std::ffi::OsString> {
    let new = std::env::var_os(format!("ATENEA_ONE_{suffix}"));
    if new.is_none() && std::env::var_os(format!("ATENEA_{suffix}")).is_some() {
        eprintln!(
            "aviso: ATENEA_{suffix} se ignora desde la versión de retirada: usa ATENEA_ONE_{suffix}"
        );
    }
    new
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Estado de ejecución que cambia con cada configuración aplicada.
struct Runtime<H: HostNetwork = Platform> {
    cfg: Config,
    local: LocalKeys,
    store: state::Store,
    /// Fin del lease de la última configuración verificada: tope de la hora observada.
    horizon: Option<u64>,
    tun: TunDevice,
    engine: Engine,
    /// (mtime, longitud) del último fichero de configuración procesado, para no reprocesarlo.
    seen: Option<(SystemTime, u64)>,
    /// Esperas entre reintentos cuando aplicar la configuración de `seen` falla.
    retry: ApplyRetry,
    /// MTU y direcciones ya instaladas en la interfaz.
    iface: Option<(usize, Vec<(IpAddr, u8)>)>,
    netconf: crate::netconf::NetConf<H>,
    resolved_endpoints: Option<Vec<IpAddr>>,
    routes_changed: bool,
    candidate_exclusions: Vec<atenea_one_identity::Prefix>,
    /// Red del túnel, rutas de los pares y subredes servidas: no son destinos de relay.
    tunnel_only: Vec<atenea_one_identity::Prefix>,
}

fn read_signed_config(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    // En móvil config.bin está sellado; en escritorio se admiten configuraciones firmadas públicas.
    if atenea_one_crypto::vault::installed() {
        PrivateFiles::read(path)
    } else {
        std::fs::read(path)
    }
}

impl<H: HostNetwork> Runtime<H> {
    /// Lee, verifica, persiste y aplica la configuración firmada si el fichero cambió.
    /// Un rechazo no revoca la vigente: sigue hasta que caduque su lease. Si el rechazo puede dejar de serlo con el
    /// mismo fichero (reloj, disco, estado de la red del equipo), reintenta con espera creciente (`ApplyRetry`) en
    /// lugar de repetir el pase entero cada segundo o, peor, esperar a que cambie el fichero.
    fn poll_config(&mut self, unix: u64) {
        let Ok(meta) = std::fs::metadata(&self.cfg.config_file) else {
            return;
        };
        let key = (meta.modified().unwrap_or(UNIX_EPOCH), meta.len());
        if self.seen == Some(key) && !self.retry.due(key, Instant::now()) {
            return;
        }
        self.seen = Some(key);
        if meta.len() as usize > crate::sync::RESPONSE_LIMIT {
            self.reject(key, "too_large");
            return;
        }
        let bytes = match read_signed_config(&self.cfg.config_file) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!("configuración ilegible: {e}");
                self.retry.failed(key, Instant::now());
                return;
            }
        };
        let v = match verify_config(&bytes, &self.local, self.store.state(), unix) {
            Ok(v) => v,
            Err(e) => {
                self.reject(key, e.code());
                return;
            }
        };
        // Se persiste ANTES de aplicar y el estado en memoria cambia a la vez (`commit`): un fallo
        // posterior no aplica nada, conserva la configuración anterior y no hace retroceder el estado.
        if v.state != *self.store.state()
            && let Err(e) = self.store.commit(v.state, unix)
        {
            tracing::error!("no se pudo persistir el estado: {e}");
            self.reject(key, "state_persist_failed");
            return;
        }
        self.horizon = Some(v.config.not_after);
        let addrs: Vec<(IpAddr, u8)> = v
            .config
            .tunnel_addrs
            .iter()
            .filter_map(|a| {
                v.config
                    .network_prefixes
                    .iter()
                    .find(|p| prefix_contains(p, a))
                    .map(|p| (*a, p.len))
            })
            .collect();
        let wanted = (usize::from(v.config.mtu), addrs);
        match self.netconf.dns_domain_conflict(&v.config) {
            Ok(None) => {}
            Ok(Some(detail)) => {
                tracing::warn!(%detail, "configuración rechazada: dns_domain_conflict");
                self.engine
                    .note_config_error("dns_domain_conflict", Some(detail));
                // Desaparece si el equipo deja de tener ese dominio en otra interfaz.
                self.retry.failed(key, Instant::now());
                return;
            }
            Err(e) => {
                tracing::error!("no se pudo comprobar conflictos DNS: {e}");
                self.reject(key, "network_failed");
                return;
            }
        }
        if self.iface.as_ref() != Some(&wanted) {
            // Antes de tocar la interfaz o las rutas; una falsa seguridad aquí sería peor que no aplicar.
            match self.netconf.overlap_with_host(&v.config) {
                Ok(None) => {}
                Ok(Some(detail)) => {
                    tracing::warn!(%detail, "configuración rechazada: network_overlap");
                    self.engine
                        .note_config_error("network_overlap", Some(detail));
                    // Desaparece si el equipo deja de tener esa red en otra interfaz.
                    self.retry.failed(key, Instant::now());
                    return;
                }
                Err(e) => {
                    tracing::error!("no se pudo comprobar solapes de red: {e}");
                    self.reject(key, "network_failed");
                    return;
                }
            }
            if let Err(e) = self.netconf.configure_link(wanted.0, &wanted.1) {
                tracing::error!("configurando la interfaz: {e}");
                self.reject(key, "interface_failed");
                return;
            }
            self.iface = Some(wanted);
        }
        self.netconf
            .endpoints_resolved(self.resolved_endpoints.is_some());
        let protected = self.resolved_endpoints.clone().unwrap_or_default();
        if let Err(e) = self.netconf.apply(&v.config, &protected) {
            tracing::error!("configurando la red: {e}");
            self.reject(key, "network_failed");
            return;
        }
        self.retry.succeeded();
        self.routes_changed = true;
        self.candidate_exclusions = v
            .config
            .network_prefixes
            .iter()
            .cloned()
            .chain(v.config.advertised.iter().map(|r| r.prefix.clone()))
            .collect();
        self.tunnel_only = self
            .candidate_exclusions
            .iter()
            .cloned()
            .chain(v.config.peers.iter().flat_map(|p| p.routes.iter().cloned()))
            .collect();
        self.engine.apply_config(&v.config);
        tracing::info!(
            version = v.config.config_version,
            noop = v.noop,
            "configuración aplicada"
        );
    }

    fn reject(&mut self, key: (SystemTime, u64), code: &'static str) {
        tracing::warn!(code, "configuración rechazada");
        self.engine.note_config_error(code, None);
        if retryable(code) {
            self.retry.failed(key, Instant::now());
        }
    }

    /// Mantiene la hora máxima observada (anti-rollback de reloj), acotada por el lease validado.
    fn housekeeping(&mut self, unix: u64) {
        self.store.tick(unix, self.horizon);
    }
}

/// ¿Puede el mismo fichero valer más tarde? Sí si el rechazo depende del reloj (atrasado, adelantado o corregido),
/// del disco o de la red del equipo; no si el fichero en sí es inválido (firma, formato, alcance, retroceso).
fn retryable(code: &str) -> bool {
    matches!(
        code,
        "not_yet_valid"
            | "cert_not_yet_valid"
            | "expired"
            | "cert_expired"
            | "clock_anomaly"
            | "state_persist_failed"
            | "network_failed"
            | "interface_failed"
    )
}

/// Reintentos del mismo fichero tras un rechazo pasajero (`retryable`, o no poder leerlo): 1, 2, 4… hasta 30 s
/// entre intentos mientras el fichero sea el mismo; uno nuevo no espera.
#[derive(Default)]
struct ApplyRetry {
    file: Option<(SystemTime, u64)>,
    failures: u32,
    /// Instante del próximo intento; `None` si no hay ninguno pendiente.
    at: Option<Instant>,
}

impl ApplyRetry {
    /// ¿Toca reintentar `file`? Consume la espera: si el intento vuelve a fallar, `failed` programa otra.
    fn due(&mut self, file: (SystemTime, u64), now: Instant) -> bool {
        let due = self.file == Some(file) && self.at.is_some_and(|at| now >= at);
        if due {
            self.at = None;
        }
        due
    }

    fn failed(&mut self, file: (SystemTime, u64), now: Instant) {
        self.failures = if self.file == Some(file) {
            self.failures.saturating_add(1)
        } else {
            1
        };
        self.file = Some(file);
        self.at = Some(now + Duration::from_secs((1u64 << (self.failures - 1).min(5)).min(30)));
    }

    fn succeeded(&mut self) {
        *self = Self::default();
    }
}

/// Lo que el motor necesita del host y que cambia entre el agente nativo y el cliente móvil.
struct Parts<H: HostNetwork> {
    tun: TunDevice,
    netconf: crate::netconf::NetConf<H>,
    stop: Stop,
}

/// Quién pide la parada: las señales del sistema (agente) o un canal que cierra la app (móvil).
enum Stop {
    Signals(Lifecycle),
    Injected(tokio::sync::watch::Receiver<bool>),
}

impl Stop {
    /// Se puede cancelar dentro de `select!`. Un emisor soltado cuenta como parada.
    async fn wait(&mut self) {
        match self {
            Stop::Signals(lifecycle) => lifecycle.wait().await,
            Stop::Injected(rx) => loop {
                if *rx.borrow_and_update() || rx.changed().await.is_err() {
                    return;
                }
            },
        }
    }
}

/// Registra lo que tarda cada fase del arranque y reinicia el cronómetro. En Windows el agente de una red llegó a tardar
/// ~60 s en estar en marcha sin que el registro dijera dónde se iba el tiempo.
fn boot_phase(phase: &str, since: &mut Instant) {
    tracing::info!(
        fase = phase,
        elapsed_ms = since.elapsed().as_millis() as u64,
        "arranque"
    );
    *since = Instant::now();
}

/// Lo mismo para la parada: en Windows una parada llegó a quedarse en `Stop Pending` sin que el registro dijera qué esperaba.
fn stop_phase(phase: &str, since: &mut Instant) {
    tracing::info!(
        fase = phase,
        elapsed_ms = since.elapsed().as_millis() as u64,
        "parada"
    );
    *since = Instant::now();
}

pub(crate) async fn run(path: PathBuf) -> Result<(), String> {
    let mut mark = Instant::now();
    let cfg = Config::load(&path)?;
    if !cfg.advertise_routes.is_empty()
        && !Platform::new(cfg.interface.clone(), Default::default()).supports_subnet_routing()
    {
        return Err(
            "advertise_routes no soportado: esta plataforma no admite servir subredes".into(),
        );
    }
    Platform::ensure_available()?;
    boot_phase("configuracion_y_plataforma", &mut mark);
    run_loop(
        path,
        cfg,
        |cfg| {
            // Antes de crear TUN, sockets o DNS: una parada que llegue durante el arranque (la primera aplicación de la
            // configuración puede tardar más de un segundo) debe esperar al bucle y limpiar, no matar el proceso a medias.
            let mut mark = Instant::now();
            let lifecycle = Lifecycle::new().map_err(|e| e.to_string())?;
            boot_phase("ciclo_de_vida", &mut mark);
            let tun = TunDevice::open(&cfg.interface, cfg.network_id)
                .map_err(|e| format!("TUN {}: {e}", cfg.interface))?;
            boot_phase("tun_open", &mut mark);
            let netconf = crate::netconf::NetConf::new(
                tun.name().into(),
                Default::default(),
                cfg.resolver_owner.clone(),
            );
            Ok(Parts {
                tun,
                netconf,
                stop: Stop::Signals(lifecycle),
            })
        },
        || {},
    )
    .await
}

/// Punto de entrada del cliente móvil (ADR-035): el TUN y la red los aporta la app, y la parada
/// llega por `stop` en vez de por señales. Solo cliente: `advertise_routes` se rechaza.
pub async fn run_with(
    path: PathBuf,
    tun: TunDevice,
    host: crate::platform::mobile::Network,
    stop: tokio::sync::watch::Receiver<bool>,
    on_ready: impl FnOnce(),
) -> Result<(), String> {
    let cfg = Config::load(&path)?;
    if !cfg.advertise_routes.is_empty() && !host.supports_subnet_routing() {
        return Err(
            "advertise_routes no soportado: el cliente móvil no admite servir subredes".into(),
        );
    }
    run_loop(
        path,
        cfg,
        move |_| {
            Ok(Parts {
                tun,
                netconf: crate::netconf::NetConf::with_host(host),
                stop: Stop::Injected(stop),
            })
        },
        on_ready,
    )
    .await
}

/// Valida el fichero de configuración sin arrancar nada; el cliente móvil lo usa para informar
/// de un error al instante en vez de dejarlo en el estado `Failed`.
pub fn check_config(path: &std::path::Path) -> Result<(), String> {
    Config::load(path).map(|_| ())
}

async fn run_loop<H: HostNetwork>(
    path: PathBuf,
    cfg: Config,
    open: impl FnOnce(&Config) -> Result<Parts<H>, String>,
    on_ready: impl FnOnce(),
) -> Result<(), String> {
    let mut mark = Instant::now();
    let boot = mark;
    let noise = load_noise_key(&cfg.noise_key_file)?;
    let identity = load_identity_key(&cfg.identity_key_file)?;
    let local = LocalKeys {
        noise_pub: noise.public,
        identity_pub: identity.verifying_key().to_bytes(),
    };
    // Hasta el final del agente: `reset-clock` y un segundo agente con el mismo estado esperan fuera.
    let _state_lock = state::lock(&cfg.state_dir)?;
    let state = match state::load(&cfg.state_dir)? {
        Some(s) if s.network_id == cfg.network_id && s.device_id == cfg.device_id => s,
        Some(_) => return Err("el estado persistido pertenece a otra red o dispositivo".into()),
        None => {
            let s = AgentState::new(cfg.network_id, cfg.device_id, cfg.trust_anchor);
            state::save(&cfg.state_dir, &s).map_err(|e| format!("estado inicial: {e}"))?;
            s
        }
    };
    let store = state::Store::new(cfg.state_dir.clone(), state, unix_now());
    boot_phase("claves_y_estado", &mut mark);
    // Antes de crear TUN, sockets o DNS: una parada que llegue durante el arranque (la primera aplicación de la
    // configuración puede tardar más de un segundo) debe esperar al bucle y limpiar, no matar el proceso a medias.
    let Parts {
        tun,
        mut netconf,
        mut stop,
    } = open(&cfg)?;
    boot_phase("apertura_tun", &mut mark);
    let udp = UdpSocket::bind(cfg.listen)
        .await
        .map_err(|e| format!("UDP {}: {e}", cfg.listen))?;
    boot_phase("udp", &mut mark);
    let ipc = crate::ipc::bind(&cfg.ipc_socket, None, false)?;
    let status_ipc = cfg
        .status_socket
        .as_ref()
        .map(|p| crate::ipc::bind(p, cfg.status_gid, true))
        .transpose()?;
    boot_phase("ipc", &mut mark);
    // Limpieza de restos de una ejecución anterior: si el sistema no responde, se avisa y se arranca igualmente.
    if let Err(e) = netconf.cleanup() {
        tracing::warn!(error = %e, "limpieza de red al arrancar fallida; se continúa");
    }
    boot_phase("netconf_cleanup", &mut mark);
    let resolved_endpoints = if cfg.sync.is_none() && cfg.coordinator.is_none() {
        Some(Vec::new())
    } else {
        None
    };
    netconf.endpoints_resolved(resolved_endpoints.is_some());
    // Cada cambio de red o despertar (ADR-030) incrementa el contador: las tareas lo escuchan para no esperar a su ciclo.
    let (net_tx, net_rx) = tokio::sync::watch::channel(0u64);
    let (sync_tx, sync_rx) =
        tokio::sync::watch::channel(cfg.sync.as_ref().map(|s| crate::sync::Status {
            url: s.url.clone(),
            ..Default::default()
        }));
    let report_tx = sync_tx.clone();
    let sync_task = cfg.sync.clone().map(|sync| {
        let path = cfg.config_file.clone();
        let device = cfg.device_id;
        let identity = identity.clone();
        let snapshots = store.subscribe();
        let mut network_changed = net_rx.clone();
        let (noise_pub, identity_pub) = (local.noise_pub, local.identity_pub);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(sync.interval_secs));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = interval.tick() => {}
                    // Red nueva o despertar: la configuración (y el lease, que pudo caducar durante el sueño) se pide ya.
                    changed = network_changed.changed() => {
                        if changed.is_err() { break; }
                        interval.reset();
                    }
                }
                let sync = sync.clone();
                let identity = identity.clone();
                let path = path.clone();
                let snapshot = snapshots.borrow().clone();
                let result = tokio::task::spawn_blocking(move || {
                    // Solo una configuración que verifica contra el estado vigente sustituye al fichero.
                    let keys = LocalKeys {
                        noise_pub,
                        identity_pub,
                    };
                    let verify = |body: &[u8]| {
                        verify_config(body, &keys, &snapshot, unix_now())
                            .map(|_| ())
                            .map_err(|e| e.code())
                    };
                    crate::sync::fetch(&sync, &identity, device, &path, unix_now(), &verify)
                })
                .await
                .unwrap_or(Err("fallo de la tarea de sincronización"));
                sync_tx.send_modify(|s| {
                    if let Some(s) = s {
                        s.record(result, unix_now());
                    }
                });
            }
        })
    });
    // Metadatos de presentación (ADR-012/014): sus fallos no alteran la sincronización ni las rutas.
    type Names = (Option<String>, crate::sync::PeerMetadata);
    let (names_tx, mut names_rx) = tokio::sync::watch::channel::<Names>((None, Default::default()));
    let names_task = cfg.sync.clone().map(|sync| {
        let (identity, device) = (identity.clone(), cfg.device_id);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(sync.interval_secs));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                let own = tokio::task::spawn_blocking(crate::names::system_name)
                    .await
                    .ok()
                    .flatten();
                let (sync, identity) = (sync.clone(), identity.clone());
                let peers = tokio::task::spawn_blocking(move || {
                    crate::sync::fetch_peer_metadata(&sync, &identity, device, unix_now())
                })
                .await;
                let peers = match peers {
                    Ok(Ok(peers)) => Some(peers),
                    Ok(Err(error)) => {
                        tracing::debug!(error, "metadatos de pares no disponibles");
                        None
                    }
                    Err(_) => None,
                };
                names_tx.send_modify(|names| {
                    names.0 = own;
                    if let Some(peers) = peers {
                        names.1 = peers;
                    }
                });
            }
        })
    });
    let (server_tx, server_rx) = tokio::sync::watch::channel::<Option<crate::server::Status>>(None);
    let server_task = cfg.sync.clone().map(|sync| {
        let (identity, device) = (identity.clone(), cfg.device_id);
        tokio::spawn(async move {
            // El primer tick es inmediato; una única lectura en vuelo, fuera del bucle de datos.
            let mut interval = tokio::time::interval(Duration::from_secs(300));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                let (sync, identity) = (sync.clone(), identity.clone());
                let result = tokio::task::spawn_blocking(move || {
                    crate::server::fetch(&sync, &identity, device, unix_now())
                })
                .await
                .unwrap_or(Err("lectura del servidor interrumpida"));
                let received_unix = unix_now();
                server_tx
                    .send_modify(|status| crate::server::record(status, result, received_unix));
            }
        })
    });
    // ADR-026: concesión de este dispositivo y lo que le deja ver; una lectura cada 30 s (hasta 3 peticiones, de las 30 por
    // minuto que admite el control plane por dispositivo), fuera del bucle de datos.
    let (admin_tx, admin_rx) = tokio::sync::watch::channel::<Option<crate::admin::Status>>(None);
    let admin_task = cfg.sync.clone().map(|sync| {
        let (identity, device) = (identity.clone(), cfg.device_id);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                let (sync, identity) = (sync.clone(), identity.clone());
                let result = tokio::task::spawn_blocking(move || {
                    crate::admin::fetch(&sync, &identity, device, unix_now())
                })
                .await
                .unwrap_or(Err("lectura de administración interrumpida"));
                admin_tx.send_modify(|status| crate::admin::record(status, result));
            }
        })
    });
    let mut engine = Engine::new(cfg.network_id, noise, unix_now());
    engine.set_cookie_threshold(cfg.handshake_cookie_threshold_per_second);
    engine.set_services_publish(cfg.services.publish);
    let dual = cfg.listen.is_ipv6();
    let device = cfg.device_id;

    // Coordinator (fase 4): anuncio de presencia, avisos de pares y descubrimiento de candidatos.
    let (msg_tx, mut msg_rx) = tokio::sync::mpsc::channel::<CoordMsg>(64);
    let vet_slots = Arc::new(tokio::sync::Semaphore::new(4));
    // Rendezvous en vuelo: cada uno ocupa un hilo bloqueante con su HTTP. Tras un cambio de red pueden pedirlo
    // cientos de pares a la vez; los que no caben esperan su turno en el motor.
    let rendezvous_slots = Arc::new(tokio::sync::Semaphore::new(MAX_RENDEZVOUS_IN_FLIGHT));
    let (cand_tx, cand_rx) = tokio::sync::watch::channel::<Vec<SocketAddr>>(Vec::new());
    let announce_now = Arc::new(Notify::new());
    // Sin lease no se anuncia (coordinator-v1 §4): el bucle principal lo actualiza y la tarea de presencia lo lee.
    let (lease_tx, lease_rx) = tokio::sync::watch::channel(false);
    let mut relay_requests = RelayRequests::default();
    let (coord_tx, coord_rx) =
        tokio::sync::watch::channel(cfg.coordinator.as_ref().map(|c| CoordStatus {
            url: c.url.clone(),
            ..Default::default()
        }));
    let mut coord_tasks = Vec::new();
    if let Some(c) = cfg.coordinator.clone() {
        let (c1, id1, path1, rx1, n1, tx1, lease1) = (
            c.clone(),
            identity.clone(),
            cfg.config_file.clone(),
            cand_rx.clone(),
            announce_now.clone(),
            coord_tx.clone(),
            lease_rx,
        );
        coord_tasks.push(tokio::spawn(async move {
            let mut agenda = AnnounceAgenda::new(Instant::now());
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(agenda.wake().into()) => {},
                    _ = n1.notified() => agenda.changed(),
                }
                let now = Instant::now();
                if !agenda.due(now, *lease1.borrow()) {
                    continue;
                }
                let Ok(bytes) = read_signed_config(&path1) else {
                    agenda.finished(now, false, None);
                    continue;
                };
                if !bytes.starts_with(b"AOCF") {
                    agenda.finished(now, false, None);
                    continue;
                }
                let cands = rx1.borrow().clone();
                let (c, k) = (c1.clone(), id1.clone());
                let res = tokio::task::spawn_blocking(move || {
                    crate::coord::announce(&c, &k, device, &bytes, &cands, unix_now())
                })
                .await
                .unwrap_or(Err("fallo de la tarea".into()));
                agenda.finished(
                    Instant::now(),
                    res.is_ok(),
                    res.as_ref().err().and_then(|e| e.retry_after),
                );
                tx1.send_modify(|s| {
                    if let Some(s) = s {
                        s.announces += 1;
                        match res {
                            Ok(()) => {
                                s.last_announce_ok_unix = Some(unix_now());
                                s.last_error = None;
                            }
                            Err(e) => s.last_error = Some(e.reason),
                        }
                    }
                });
            }
        }));
        let (c2, id2, tx2, ctx2, mut network_changed) = (
            c.clone(),
            identity.clone(),
            msg_tx.clone(),
            coord_tx.clone(),
            net_rx.clone(),
        );
        coord_tasks.push(tokio::spawn(async move {
            loop {
                let (c, k) = (c2.clone(), id2.clone());
                let poll = tokio::task::spawn_blocking(move || {
                    crate::coord::events(&c, &k, device, unix_now(), 25)
                });
                // Tras un cambio de red o un despertar la petición en curso viaja por una conexión que ya no existe y
                // esperaría hasta su plazo (35 s): se abandona (su hilo acaba solo) y se abre otra desde la red nueva.
                let res = tokio::select! {
                    r = poll => r.unwrap_or(Err("fallo de la tarea")),
                    changed = network_changed.changed() => {
                        if changed.is_err() { break; }
                        continue;
                    }
                };
                match res {
                    Ok(events) => {
                        for e in events {
                            ctx2.send_modify(|s| {
                                if let Some(s) = s {
                                    s.events += 1;
                                }
                            });
                            match e {
                                crate::coord::Event::Connect { peer, candidates } => {
                                    let _ = tx2.send(CoordMsg::Candidates(peer, candidates)).await;
                                }
                                crate::coord::Event::Relay { peer, grant } => {
                                    let _ = tx2.send(CoordMsg::Relay(peer, grant)).await;
                                }
                            }
                        }
                    }
                    // Aún sin presencia o coordinator caído: reintento con pausa.
                    Err(_) => {
                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                            changed = network_changed.changed() => {
                                if changed.is_err() { break; }
                            }
                        }
                    }
                }
            }
        }));
    }
    let relay_on = cfg.coordinator.as_ref().is_some_and(|c| c.relay != "off");
    let (relay, mut relay_rx) = RelayClient::new(
        RelayClientConfig {
            ca_file: cfg
                .coordinator
                .as_ref()
                .and_then(|c| c.relay_ca_file.clone()),
        },
        identity.clone(),
        device,
        cfg.network_id,
    );
    let mut stun = cfg.coordinator.as_ref().map(|c| Stun::new(c.stun.clone()));
    let mut stun_started: Option<Instant> = None;

    let mut rt = Runtime {
        cfg,
        local,
        store,
        horizon: None,
        tun,
        engine,
        seen: None,
        retry: ApplyRetry::default(),
        iface: None,
        netconf,
        resolved_endpoints,
        routes_changed: true,
        candidate_exclusions: Vec::new(),
        tunnel_only: Vec::new(),
    };
    boot_phase("preparacion_del_bucle", &mut mark);
    tracing::info!(interface = %rt.tun.name(), listen = %rt.cfg.listen, arranque_ms = boot.elapsed().as_millis() as u64, "agente en marcha; sin tráfico hasta cargar una configuración vigente");
    rt.poll_config(unix_now());
    on_ready();
    // Despertar y cambio de red (ADR-030): se muestrea cada segundo dentro del bucle, sin tarea ni dependencias.
    let mut netwatch = crate::netwatch::NetWatch::new(
        Instant::now(),
        SystemTime::now(),
        crate::netwatch::route_now(),
    );

    // Paso fino (250 ms) para el sondeo con jitter; lo caro (configuración, estado) cada segundo.
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut stun_refresh = tokio::time::interval(Duration::from_secs(30));
    let mut ticks: u64 = 0;
    let mut report_every = tokio::time::interval(Duration::from_secs(15));
    report_every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut report_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut route_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut last_declaration: Option<Instant> = None;
    let mut routes_declared = false;
    let mut endpoint_task: Option<tokio::task::JoinHandle<Result<Vec<IpAddr>, String>>> = None;
    let mut endpoint_started: Option<Instant> = None;
    let mut endpoints_ok_at: Option<Instant> = None;
    let mut tunnel_routes_task: Option<
        tokio::task::JoinHandle<Result<Vec<atenea_one_identity::Prefix>, String>>,
    > = None;
    let mut tunnel_routes_started: Option<Instant> = None;
    // Servicios TCP locales (ADR-024, fase 2): lectura cada 30 s en una tarea; un fallo conserva la lista.
    let mut services_task: Option<
        tokio::task::JoinHandle<Result<Vec<std::net::SocketAddr>, String>>,
    > = None;
    let mut services_started: Option<Instant> = None;
    let mut services_failing = false;
    let mut versions_task: Option<tokio::task::JoinHandle<Vec<crate::versions::ComponentVersion>>> =
        None;
    let mut versions_started: Option<Instant> = None;
    let mut snat_checked: Option<Instant> = None;
    let mut tun_buf = vec![0u8; 4096];
    let mut udp_buf = vec![0u8; 4096];

    let snapshot = || {
        std::sync::Arc::<str>::from(
            ipc_status(
                &rt,
                sync_rx.borrow().clone(),
                coord_rx.borrow().clone(),
                relay.status(),
                server_rx.borrow().clone(),
                admin_rx.borrow().clone(),
            )
            .to_string(),
        )
    };
    let (status_tx, status_rx) = tokio::sync::watch::channel(snapshot());
    let (action_tx, mut action_rx) = tokio::sync::mpsc::channel(16);
    let _ipc_server = crate::ipc::serve(
        ipc,
        rt.cfg.ipc_socket.clone(),
        false,
        status_rx.clone(),
        action_tx.clone(),
    );
    let _status_server = status_ipc
        .zip(rt.cfg.status_socket.clone())
        .map(|(listener, path)| crate::ipc::serve(listener, path, true, status_rx, action_tx));
    // Un fallo de lectura de la TUN termina el bucle por la misma vía que una parada: así se guardan el estado y se
    // borran los sockets antes de devolver el error (un `?` aquí se los saltaba).
    let mut failure = None;
    loop {
        let outs = tokio::select! {
            r = rt.tun.recv(&mut tun_buf) => match r {
                Ok(n) => rt.engine.on_tun(&tun_buf[..n], Instant::now(), unix_now()),
                Err(e) => match rt.engine.on_tun_error(e) {
                    Ok(outs) => outs,
                    Err(e) => {
                        failure = Some(format!("lectura TUN: {e}"));
                        break;
                    }
                },
            },
            r = udp.recv_from(&mut udp_buf) => match r {
                Ok((n, from)) => {
                    let data = &udp_buf[..n];
                    if looks_like_stun(data) {
                        // Respuesta STUN en el socket de datos compartido (ver nat-traversal).
                        if let Some(s) = stun.as_mut() {
                            s.on_response(data);
                        }
                        Vec::new()
                    } else {
                        rt.engine.on_udp(from_wire(from), data, Instant::now(), unix_now())
                    }
                }
                Err(e) => { tracing::debug!("recv_from: {e}"); continue }
            },
            _ = tick.tick() => {
                let unix = unix_now();
                let now = Instant::now();
                ticks += 1;
                if ticks.is_multiple_of(4) {
                    if let Some(event) = netwatch.sample(now, SystemTime::now(), crate::netwatch::route_now()) {
                        let slept = match event {
                            crate::netwatch::Event::Wake(slept) => Some(slept),
                            crate::netwatch::Event::Network => None,
                        };
                        tracing::info!(?event, "cambio de red o despertar: se reinician los caminos");
                        for peer in rt.engine.on_network_change(now, slept) {
                            relay.close(peer);
                            relay_requests.forget(peer);
                        }
                        // La dirección pública y los candidatos propios también cambiaron: STUN y presencia, ya.
                        if let Some(s) = stun.as_ref() {
                            let (names, tx) = (s.names(), msg_tx.clone());
                            tokio::spawn(async move {
                                let _ = tx.send(CoordMsg::StunResolved(net::resolve_stun(names).await)).await;
                            });
                        }
                        // Las conexiones guardadas son de la red anterior.
                        crate::http::reset();
                        announce_now.notify_one();
                        net_tx.send_modify(|generation| *generation = generation.wrapping_add(1));
                    }
                    if names_rx.has_changed().unwrap_or(false) {
                        let (own, peers) = names_rx.borrow_and_update().clone();
                        rt.engine.set_metadata(own, peers);
                    }
                    let mut snapshot = ipc_status(&rt, sync_rx.borrow().clone(), coord_rx.borrow().clone(), relay.status(), server_rx.borrow().clone(), admin_rx.borrow().clone());
                    relay_requests.renewals.write_to(&mut snapshot);
                    status_tx.send_replace(std::sync::Arc::<str>::from(snapshot.to_string()));
                    if endpoint_task.as_ref().is_some_and(|task| task.is_finished())
                        && let Some(task) = endpoint_task.take()
                    {
                        let result = task.await.ok().and_then(Result::ok);
                        if endpoints_after_resolution(&mut rt.resolved_endpoints, &mut endpoints_ok_at, result, now) {
                            rt.seen = None;
                        }
                    }
                    let refresh = endpoint_started.is_none_or(|started| now.duration_since(started) >= Duration::from_secs(10));
                    // Las IP conocidas solo se olvidan (y con ellas las rutas) si llevan más de `ENDPOINT_GRACE` sin renovarse.
                    if endpoints_expired(endpoints_ok_at, now) && rt.resolved_endpoints.take().is_some() {
                        rt.seen = None;
                    }
                    if refresh && endpoint_task.is_none() && (rt.cfg.sync.is_some() || rt.cfg.coordinator.is_some()) {
                        let sync = rt.cfg.sync.clone();
                        let coordinator = rt.cfg.coordinator.clone();
                        endpoint_task = Some(tokio::task::spawn_blocking(move || protected_endpoints(sync, coordinator)));
                        endpoint_started = Some(now);
                    }
                    let previous_config = rt.seen;
                    // La LAN del teléfono cambió: los conflictos de rutas se recalculan con la configuración vigente.
                    if rt.netconf.existing_routes_changed() {
                        rt.seen = None;
                    }
                    rt.poll_config(unix);
                    if rt.seen != previous_config { announce_now.notify_one(); }
                    let before = cand_tx.borrow().len();
                    cand_tx.send_modify(|cands| net::exclude_tunnel_candidates(cands, &rt.candidate_exclusions));
                    if cand_tx.borrow().len() != before { announce_now.notify_one(); }
                    // Rutas del host por otros túneles (otra red Atenea, VPN): un candidato directo ahí anidaría túneles.
                    if tunnel_routes_task.as_ref().is_some_and(|task| task.is_finished())
                        && let Some(task) = tunnel_routes_task.take()
                    {
                        match task.await {
                            Ok(Ok(routes)) => rt.engine.set_host_tunnel_routes(routes),
                            Ok(Err(e)) => tracing::debug!("no se pudieron leer las rutas de otros túneles: {e}"),
                            Err(_) => {}
                        }
                    }
                    if tunnel_routes_task.is_none() && tunnel_routes_started.is_none_or(|s| now.duration_since(s) >= Duration::from_secs(10)) {
                        let iface = rt.tun.name().to_owned();
                        tunnel_routes_task = Some(tokio::task::spawn_blocking(move || net::tunnel_routes(&iface)));
                        tunnel_routes_started = Some(now);
                    }
                    if services_task.as_ref().is_some_and(|task| task.is_finished())
                        && let Some(task) = services_task.take()
                    {
                        match task.await {
                            Ok(Ok(listening)) => {
                                services_failing = false;
                                rt.engine.set_services(crate::services::select_services(&listening, rt.engine.own_addrs(), &[rt.cfg.listen.port()]));
                            }
                            Ok(Err(e)) if !services_failing => {
                                services_failing = true;
                                tracing::warn!("no se pudieron leer los servicios TCP locales: {e}");
                            }
                            _ => {}
                        }
                    }
                    if services_task.is_none() && services_started.is_none_or(|s| now.duration_since(s) >= Duration::from_secs(30)) {
                        let iface = rt.tun.name().to_owned();
                        services_task = Some(tokio::spawn(async move { net::listening_tcp(&iface).await }));
                        services_started = Some(now);
                    }
                    // Versiones instaladas (ADR-025): al arrancar y cada 10 minutos, en un hilo aparte (cada `--version`
                    // tiene plazo). La lista solo se informa cuando ya hay una detección.
                    if versions_task.as_ref().is_some_and(|task| task.is_finished())
                        && let Some(task) = versions_task.take()
                        && let Ok(list) = task.await
                    {
                        rt.engine.set_versions(list);
                    }
                    if versions_task.is_none() && versions_started.is_none_or(|s| now.duration_since(s) >= Duration::from_secs(600)) {
                        versions_task = Some(tokio::task::spawn_blocking(|| crate::versions::installed(crate::versions::running_agent(env!("CARGO_PKG_VERSION"), crate::build_info::COMMIT))));
                        versions_started = Some(now);
                    }
                    // Un router con SNAT lo pierde si otro vacía nftables: cada 30 s se comprueba y se vuelve a crear.
                    if snat_checked.is_none_or(|s| now.duration_since(s) >= Duration::from_secs(30)) {
                        snat_checked = Some(now);
                        match rt.netconf.restore_snat() {
                            Ok(true) => tracing::warn!("la tabla nft de SNAT había desaparecido: se ha vuelto a crear"),
                            Ok(false) => {}
                            Err(e) => tracing::warn!("no se pudo restaurar el SNAT: {e}"),
                        }
                    }
                    rt.housekeeping(unix);
                    let elapsed = last_declaration.map_or(Duration::MAX, |last| now.duration_since(last));
                    if (!rt.cfg.advertise_routes.is_empty() || routes_declared)
                        && elapsed >= Duration::from_secs(5)
                        && (rt.routes_changed || elapsed >= Duration::from_secs(300))
                        && route_task.as_ref().is_none_or(|task| task.is_finished())
                        && let Some(sync) = rt.cfg.sync.clone()
                    {
                        let routes = rt.cfg.advertise_routes.clone();
                        let key = identity.clone();
                        let tx = report_tx.clone();
                        routes_declared = true;
                        rt.routes_changed = false;
                        last_declaration = Some(now);
                        route_task = Some(tokio::spawn(async move {
                            let result = tokio::task::spawn_blocking(move || crate::sync::declare_routes(&sync, &key, device, &routes, unix_now())).await;
                            if !matches!(result, Ok(Ok(()))) {
                                tx.send_modify(|s| {
                                    if let Some(s) = s { s.route_announce_errors = s.route_announce_errors.saturating_add(1); }
                                });
                            }
                        }));
                    }
                }
                // Sin lease no se anuncia (coordinator-v1 §4): la tarea de presencia lo lee y despierta al cambiar.
                let lease = rt.engine.lease_active(unix);
                if *lease_tx.borrow() != lease {
                    lease_tx.send_replace(lease);
                    announce_now.notify_one();
                }
                // STUN: tras la respuesta (o 3 s), recalcula candidatos y NAT y anuncia si cambian.
                if let (Some(s), Some(started)) = (stun.as_mut(), stun_started) {
                    s.expire(now, Duration::from_secs(3));
                    if s.complete() || now.duration_since(started) >= Duration::from_secs(3) {
                        stun_started = None;
                        let (mapping, reflexive) = s.result();
                        let local = net::local_addrs(rt.tun.name(), rt.cfg.listen.port(), &rt.candidate_exclusions).await;
                        let mut cands = net::announce_order(local, reflexive);
                        net::exclude_tunnel_candidates(&mut cands, &rt.candidate_exclusions);
                        rt.engine.set_nat(NatStatus {
                            mapping: match mapping { "independent" => "independent", "dependent" => "dependent", _ => "unknown" },
                            reflexive: reflexive.map(|r| r.to_string()),
                            candidates: cands.iter().map(|c| c.to_string()).collect(),
                        });
                        if *cand_tx.borrow() != cands {
                            tracing::info!(mapping, candidates = cands.len(), "candidatos propios actualizados");
                            let _ = cand_tx.send(cands);
                            announce_now.notify_one();
                        }
                    }
                }
                // Rendezvous pendientes (sin ruta confirmada y con tráfico o ruta perdida).
                if let Some(c) = rt.cfg.coordinator.clone() {
                    for peer in rt.engine.take_rendezvous(now, rendezvous_slots.available_permits()) {
                        // Solo este bucle toma plazas: las que había libres siguen libres.
                        let Ok(slot) = rendezvous_slots.clone().try_acquire_owned() else { break };
                        let (c, k, tx, st) = (c.clone(), identity.clone(), msg_tx.clone(), coord_tx.clone());
                        tokio::spawn(async move {
                            let _slot = slot;
                            let res = tokio::task::spawn_blocking(move || {
                                crate::coord::rendezvous(&c, &k, device, peer, unix_now())
                            })
                            .await
                            .unwrap_or(Err("fallo de la tarea"));
                            st.send_modify(|s| {
                                if let Some(s) = s {
                                    s.rendezvous += 1;
                                    if let Err(e) = &res {
                                        s.last_error = Some(e);
                                    }
                                }
                            });
                            if let Ok(cands) = res {
                                let _ = tx.send(CoordMsg::Candidates(peer, cands)).await;
                            }
                        });
                    }
                }
                // Relay: petición cuando el directo no llega; se libera cuando el directo es estable.
                if relay_on && rt.engine.lease_active(unix) && let Some(c) = rt.cfg.coordinator.clone() {
                    relay_requests.peers.retain(|peer, p| rt.engine.knows_peer(peer)
                        || p.in_flight || p.attempts.back().is_some_and(|t| now.duration_since(*t) < Duration::from_secs(60)));
                    for (peer, p) in &mut relay_requests.peers {
                        if !rt.engine.knows_peer(peer) { p.pending = false; }
                    }
                    for peer in rt.engine.take_relay_requests(now) {
                        if rt.engine.knows_peer(&peer) { relay_requests.want(peer); }
                    }
                    for peer in relay.renewal_requests(unix) {
                        if rt.engine.knows_peer(&peer) { relay_requests.want_renewal(peer); }
                    }
                    for peer in relay_requests.take(now) {
                        let (c, k, tx) = (c.clone(), identity.clone(), msg_tx.clone());
                        tokio::spawn(async move {
                            let res = tokio::task::spawn_blocking(move || {
                                crate::coord::relay(&c, &k, device, peer, unix_now())
                            })
                            .await
                            .unwrap_or(Err("fallo de la tarea".into()));
                            let _ = tx.send(CoordMsg::RelayRequestFinished(peer, res.is_ok(), res.as_ref().err().and_then(|e| e.retry_after))).await;
                            match res {
                                Ok(g) => {
                                    let _ = tx.send(CoordMsg::Relay(peer, g)).await;
                                }
                                Err(e) => tracing::debug!("relay {}: {}", atenea_one_crypto::hex::encode(&peer), e.reason),
                            }
                        });
                    }
                    for peer in rt.engine.take_relay_releases(now) {
                        relay.close(peer);
                        relay_requests.forget(peer);
                    }
                }
                rt.engine.on_tick(now, unix)
            },
            _ = report_every.tick(), if rt.cfg.sync.is_some() => {
                if report_task.as_ref().is_none_or(|task| task.is_finished())
                    && let Some(sync) = rt.cfg.sync.clone()
                    && let Some(mut report) = crate::sync::build_report(&rt.engine.status(Instant::now(), unix_now()), &relay.status(), &rt.cfg.services)
                {
                    report.network(&rt.netconf.status());
                    let key = identity.clone();
                    let tx = report_tx.clone();
                    report_task = Some(tokio::spawn(async move {
                        let result = tokio::task::spawn_blocking(move || {
                            crate::sync::send_report(&sync, &key, device, &report, unix_now())
                        })
                        .await
                        .unwrap_or(Err("fallo de la tarea de informe"));
                        if result.is_err() {
                            tx.send_modify(|status| {
                                if let Some(status) = status {
                                    status.report_errors = status.report_errors.saturating_add(1);
                                }
                            });
                        }
                    }));
                }
                Vec::new()
            },
            _ = stun_refresh.tick(), if stun.is_some() => {
                // El DNS se resuelve fuera del bucle: aquí pararía el plano de datos lo que tarde.
                if let Some(s) = stun.as_ref() {
                    let (names, tx) = (s.names(), msg_tx.clone());
                    tokio::spawn(async move {
                        let _ = tx.send(CoordMsg::StunResolved(net::resolve_stun(names).await)).await;
                    });
                }
                Vec::new()
            },
            Some(msg) = msg_rx.recv() => match msg {
                CoordMsg::StunResolved(addrs) => {
                    if let Some(s) = stun.as_mut() {
                        s.start(&udp, dual, Instant::now(), addrs).await;
                        stun_started = Some(Instant::now());
                    }
                    Vec::new()
                }
                CoordMsg::RelayRequestFinished(peer, success, retry_after) => {
                    relay_requests.finished(peer, Instant::now(), success, retry_after);
                    Vec::new()
                }
                CoordMsg::Candidates(peer, cands) => {
                    rt.engine.on_peer_candidates(&peer, cands, Instant::now(), unix_now())
                }
                CoordMsg::Relay(peer, grant) => {
                    // Las concesiones son pistas de un coordinator no fiable: solo para pares
                    // configurados, con pocas resoluciones simultáneas y sin tocar la red local.
                    if relay_on
                        && rt.engine.knows_peer(&peer)
                        && let Ok(permit) = vet_slots.clone().try_acquire_owned()
                    {
                        let (tx, tunnel_only) = (msg_tx.clone(), rt.tunnel_only.clone());
                        tokio::spawn(async move {
                            let relays = crate::coord::vet_relays(grant.relays, &tunnel_only).await;
                            drop(permit);
                            if !relays.is_empty() {
                                let _ = tx.send(CoordMsg::RelayVetted(peer, relays)).await;
                            }
                        });
                    }
                    Vec::new()
                }
                CoordMsg::RelayVetted(peer, relays) => {
                    if relay_on && rt.engine.lease_active(unix_now()) && rt.engine.knows_peer(&peer) { relay.open(peer, relays); }
                    Vec::new()
                }
            },
            Some(ev) = relay_rx.recv() => {
                let now = Instant::now();
                match ev {
                    RelayEvent::Ready { peer, relay_id, kind } => rt.engine.set_relay_ready(&peer, relay_id, kind, true, now),
                    RelayEvent::Down { peer, relay_id, kind } => rt.engine.set_relay_ready(&peer, relay_id, kind, false, now),
                    RelayEvent::Rx { peer, relay_id, kind, datagram } => {
                        rt.engine.on_relay_rx(&peer, relay_id, kind, &datagram, now, unix_now())
                    }
                    RelayEvent::Rtt { peer, relay_id, kind, ms } => {
                        rt.engine.set_relay_rtt(&peer, relay_id, kind, ms);
                        Vec::new()
                    }
                }
            },
            Some(action) = action_rx.recv() => {
                    match action {
                        crate::ipc::Action::Stop => break,
                        crate::ipc::Action::Reload => {
                            match Config::load(&path) {
                                Ok(cfg) => {
                                    if cfg.advertise_routes.is_empty()
                                        || rt.netconf.supports_subnet_routing()
                                    {
                                        rt.cfg.advertise_routes = cfg.advertise_routes;
                                    } else {
                                        tracing::warn!("advertise_routes rechazado: esta plataforma sólo admite clientes");
                                    }
                                }
                                Err(error) => tracing::warn!("recarga local rechazada: {error}"),
                            }
                            rt.seen = None; rt.routes_changed = true;
                        }
                        crate::ipc::Action::Cleanup => {
                            if let Err(error) = rt.netconf.cleanup() {
                                tracing::warn!(%error, "limpieza de red pedida por IPC fallida");
                            }
                            rt.seen = None;
                        }
                        // Solo `[services]`: sin tocar túnel, rutas ni configuración firmada. Si no valida, nada cambia.
                        crate::ipc::Action::ServicesReload => match rt.cfg.services.reload(&path) {
                            Ok(()) => {
                                rt.engine.set_services_publish(rt.cfg.services.publish);
                                tracing::info!(publish = rt.cfg.services.publish, "[services] recargado");
                            }
                            Err(error) => tracing::warn!("recarga de [services] rechazada: {error}"),
                        },
                        crate::ipc::Action::None => {}
                    }
                continue;
            }
            _ = stop.wait() => {
                tracing::info!("parada recibida por el bucle del agente");
                break;
            },
        };
        for o in outs {
            match o {
                Out::Udp(to, dg) => {
                    let Some(wire) = to_wire(to, dual) else {
                        continue;
                    };
                    if let Err(e) = udp.send_to(&dg, wire).await {
                        tracing::debug!("send_to {to}: {e}");
                    }
                }
                Out::Tun(p) => {
                    if let Err(e) = rt.tun.send(&p).await {
                        tracing::debug!("escritura TUN: {e}");
                    }
                }
                Out::Relay {
                    peer,
                    relay_id,
                    kind,
                    dg,
                } => relay.send(peer, relay_id, kind, dg),
            }
        }
    }
    let mut mark = Instant::now();
    if let Some(task) = sync_task {
        task.abort();
    }
    if let Some(task) = names_task {
        task.abort();
    }
    if let Some(task) = server_task {
        task.abort();
    }
    if let Some(task) = admin_task {
        task.abort();
    }
    if let Some(task) = report_task {
        task.abort();
    }
    if let Some(task) = route_task {
        task.abort();
    }
    for t in coord_tasks {
        t.abort();
    }
    stop_phase("tareas_detenidas", &mut mark);
    tracing::info!("cerrando: la interfaz y sus rutas se eliminan al cerrar la TUN");
    // Un fallo o un timeout aquí no debe saltarse el guardado del estado ni el borrado de los sockets.
    #[cfg(target_os = "windows")]
    if let Err(e) = rt.netconf.cleanup() {
        tracing::warn!(error = %e, "limpieza de red al parar fallida; se continúa");
    }
    stop_phase("netconf_cleanup", &mut mark);
    rt.store.flush();
    let _ = std::fs::remove_file(&rt.cfg.ipc_socket);
    if let Some(path) = &rt.cfg.status_socket {
        let _ = std::fs::remove_file(path);
    }
    stop_phase("estado_y_sockets", &mut mark);
    drop(rt);
    stop_phase("cierre_tun", &mut mark);
    tracing::info!("limpieza de red terminada");
    failure.map_or(Ok(()), Err)
}

fn jitter() -> Duration {
    Duration::from_millis(u64::from(atenea_one_identity::generate_seed()[0]) * 2)
}

struct AnnounceAgenda {
    pending: bool,
    next: Instant,
    periodic: Instant,
    failures: u32,
}
impl AnnounceAgenda {
    fn new(now: Instant) -> Self {
        Self {
            pending: true,
            next: now,
            periodic: now + Duration::from_secs(20),
            failures: 0,
        }
    }
    fn changed(&mut self) {
        self.pending = true;
    }
    fn wake(&self) -> Instant {
        if self.pending {
            self.next.min(self.periodic)
        } else {
            self.periodic
        }
    }
    /// Sin lease no se anuncia (coordinator-v1 §4): se descarta lo pendiente y `changed()` lo reactiva al
    /// llegar uno, de modo que la tarea no consulta a la red ni da vueltas en vacío mientras tanto.
    fn due(&mut self, now: Instant, lease: bool) -> bool {
        if now >= self.periodic {
            self.pending = true;
            self.periodic = now + Duration::from_secs(20);
        }
        if !lease {
            self.pending = false;
        }
        self.pending && now >= self.next
    }
    fn finished(&mut self, now: Instant, success: bool, retry_after: Option<Duration>) {
        self.pending = !success;
        self.failures = if success {
            0
        } else {
            (self.failures + 1).min(3)
        };
        let backoff = Duration::from_secs(2_u64.pow(self.failures.max(1)).min(10));
        self.next = now + backoff.max(retry_after.unwrap_or_default()) + jitter();
    }
}

#[derive(Default)]
struct RenewalCounters {
    attempts: u64,
    ok: u64,
    failed: u64,
    throttled: u64,
}
impl RenewalCounters {
    fn write_to(&self, status: &mut serde_json::Value) {
        for (name, value) in [
            ("relay_renewal_attempts", self.attempts),
            ("relay_renewal_ok", self.ok),
            ("relay_renewal_failed", self.failed),
            ("relay_renewal_throttled", self.throttled),
        ] {
            status["counters"][name] = value.into();
        }
    }
}

#[derive(Default)]
pub(crate) struct RelayRequests {
    peers: std::collections::BTreeMap<atenea_one_identity::DeviceId, RelayRequest>,
    attempts: std::collections::VecDeque<Instant>,
    renewals: RenewalCounters,
}
struct RelayRequest {
    pending: bool,
    in_flight: bool,
    pending_renewal: bool,
    in_flight_renewal: bool,
    renewal_throttled: bool,
    next: Option<Instant>,
    failures: u32,
    attempts: std::collections::VecDeque<Instant>,
}
impl RelayRequests {
    pub(crate) fn want(&mut self, peer: atenea_one_identity::DeviceId) {
        self.peers
            .entry(peer)
            .or_insert_with(|| RelayRequest {
                pending: true,
                in_flight: false,
                pending_renewal: false,
                in_flight_renewal: false,
                renewal_throttled: false,
                next: None,
                failures: 0,
                attempts: Default::default(),
            })
            .pending = true;
    }
    pub(crate) fn want_renewal(&mut self, peer: atenea_one_identity::DeviceId) {
        self.want(peer);
        if let Some(request) = self.peers.get_mut(&peer) {
            request.pending_renewal = true;
        }
    }
    pub(crate) fn take(&mut self, now: Instant) -> Vec<atenea_one_identity::DeviceId> {
        self.attempts
            .retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        let mut ready = Vec::new();
        for (peer, p) in &mut self.peers {
            p.attempts
                .retain(|t| now.duration_since(*t) < Duration::from_secs(60));
            // También los rechazos consumen presupuesto: no amplificar 429 con reintentos.
            if !p.pending || p.in_flight {
                continue;
            }
            if p.next.is_some_and(|t| now < t) || p.attempts.len() >= 2 || self.attempts.len() >= 10
            {
                if p.pending_renewal && !p.renewal_throttled {
                    self.renewals.throttled += 1;
                    p.renewal_throttled = true;
                }
                continue;
            }
            p.in_flight = true;
            p.pending = false;
            p.in_flight_renewal = p.pending_renewal;
            p.pending_renewal = false;
            p.renewal_throttled = false;
            if p.in_flight_renewal {
                self.renewals.attempts += 1;
            }
            p.attempts.push_back(now);
            self.attempts.push_back(now);
            ready.push(*peer);
        }
        ready
    }
    pub(crate) fn finished(
        &mut self,
        peer: atenea_one_identity::DeviceId,
        now: Instant,
        success: bool,
        retry_after: Option<Duration>,
    ) {
        if let Some(p) = self.peers.get_mut(&peer) {
            if p.in_flight_renewal {
                if success {
                    self.renewals.ok += 1;
                } else {
                    self.renewals.failed += 1;
                }
            }
            p.pending_renewal = !success && p.in_flight_renewal;
            p.in_flight_renewal = false;
            p.in_flight = false;
            p.pending = !success;
            p.failures = if success { 0 } else { (p.failures + 1).min(3) };
            let backoff =
                Duration::from_secs((5 * 2_u64.pow(p.failures.saturating_sub(1))).min(30));
            p.next = Some(now + backoff.max(retry_after.unwrap_or_default()) + jitter());
        }
    }
    fn forget(&mut self, peer: atenea_one_identity::DeviceId) {
        // Conservar ventanas de cuota aunque se libere la asignación.
        if let Some(p) = self.peers.get_mut(&peer) {
            p.pending = false;
            p.pending_renewal = false;
            p.renewal_throttled = false;
        }
    }
}

/// Mensajes de las tareas del coordinator hacia el bucle principal.
enum CoordMsg {
    /// Candidatos de un par (por rendezvous propio o por aviso del coordinator): solo pistas.
    Candidates(atenea_one_identity::DeviceId, Vec<SocketAddr>),
    /// Token de relay para un par (petición propia o aviso del coordinator).
    Relay(atenea_one_identity::DeviceId, crate::coord::RelayGrant),
    /// Relays de una concesión ya resueltos y verificados (IP literal).
    RelayVetted(
        atenea_one_identity::DeviceId,
        Vec<crate::relay::RelayEndpoint>,
    ),
    RelayRequestFinished(atenea_one_identity::DeviceId, bool, Option<Duration>),
    /// Direcciones de los servidores STUN, resueltas fuera del bucle principal.
    StunResolved([Option<SocketAddr>; 2]),
}

#[derive(Clone, Default, serde::Serialize)]
struct CoordStatus {
    url: String,
    last_announce_ok_unix: Option<u64>,
    last_error: Option<&'static str>,
    announces: u64,
    events: u64,
    rendezvous: u64,
}

/// Rendezvous simultáneos con el coordinator, como mucho (ver `rendezvous_slots`).
const MAX_RENDEZVOUS_IN_FLIGHT: usize = 8;

/// Cuánto se siguen dando por buenas las IP de los endpoints del plano de control cuando no se consigue renovarlas
/// (DNS lento o caído). Sus IP cambian en horas, no en segundos; pasado el plazo se retiran las rutas de subred.
const ENDPOINT_GRACE: Duration = Duration::from_secs(300);

/// Aplica el resultado de una resolución terminada: un éxito sustituye lo conocido; un fallo lo conserva (caduca por
/// tiempo, no por fallar). Devuelve si lo conocido cambió y hay que volver a aplicar la configuración.
fn endpoints_after_resolution(
    known: &mut Option<Vec<IpAddr>>,
    last_ok: &mut Option<Instant>,
    result: Option<Vec<IpAddr>>,
    now: Instant,
) -> bool {
    let Some(resolved) = result else {
        return false;
    };
    *last_ok = Some(now);
    if known.as_ref() == Some(&resolved) {
        return false;
    }
    *known = Some(resolved);
    true
}

/// ¿Lleva más de `ENDPOINT_GRACE` sin una resolución correcta? Sin ninguna previa no hay nada que caducar.
fn endpoints_expired(last_ok: Option<Instant>, now: Instant) -> bool {
    last_ok.is_some_and(|t| now.duration_since(t) >= ENDPOINT_GRACE)
}

#[cfg(test)]
mod endpoint_grace_tests {
    use super::*;

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([192, 0, 2, last])
    }

    #[test]
    fn a_slow_or_failed_resolution_keeps_the_known_endpoints_until_the_grace_ends() {
        let start = Instant::now();
        let (mut known, mut ok_at) = (None, None);
        assert!(endpoints_after_resolution(
            &mut known,
            &mut ok_at,
            Some(vec![ip(1)]),
            start
        ));
        // Un fallo no borra lo conocido ni mueve la marca de la última resolución buena.
        assert!(!endpoints_after_resolution(
            &mut known,
            &mut ok_at,
            None,
            start + Duration::from_secs(60)
        ));
        assert_eq!(known, Some(vec![ip(1)]));
        assert!(!endpoints_expired(
            ok_at,
            start + ENDPOINT_GRACE - Duration::from_secs(1)
        ));
        assert!(endpoints_expired(ok_at, start + ENDPOINT_GRACE));
        // Una resolución buena renueva el plazo; si trae las mismas IP no hay nada que reaplicar.
        let later = start + Duration::from_secs(250);
        assert!(!endpoints_after_resolution(
            &mut known,
            &mut ok_at,
            Some(vec![ip(1)]),
            later
        ));
        assert!(!endpoints_expired(ok_at, later + Duration::from_secs(250)));
        // Con IP distintas sí.
        assert!(endpoints_after_resolution(
            &mut known,
            &mut ok_at,
            Some(vec![ip(2)]),
            later
        ));
        assert_eq!(known, Some(vec![ip(2)]));
    }

    #[test]
    fn nothing_expires_before_the_first_successful_resolution() {
        assert!(!endpoints_expired(
            None,
            Instant::now() + Duration::from_secs(3600)
        ));
    }
}

fn protected_endpoints(
    sync: Option<crate::config::SyncConfig>,
    coordinator: Option<crate::config::CoordinatorConfig>,
) -> Result<Vec<IpAddr>, String> {
    use std::net::ToSocketAddrs;
    let mut ips = Vec::new();
    for url in sync
        .as_ref()
        .map(|c| c.url.as_str())
        .into_iter()
        .chain(coordinator.as_ref().map(|c| c.url.as_str()))
    {
        let uri: ureq::http::Uri = url.parse().map_err(|_| "URL inválida")?;
        let host = uri.host().ok_or("URL sin host")?;
        let port = uri
            .port_u16()
            .unwrap_or(if uri.scheme_str() == Some("https") {
                443
            } else {
                80
            });
        ips.extend(
            (host, port)
                .to_socket_addrs()
                .map_err(|_| "no se pudo resolver un endpoint del plano de control")?
                .map(|a| a.ip()),
        );
    }
    if let Some(coord) = &coordinator {
        for stun in &coord.stun {
            ips.extend(
                stun.to_socket_addrs()
                    .map_err(|_| "no se pudo resolver STUN")?
                    .map(|a| a.ip()),
            );
        }
    }
    Ok(ips)
}

fn ipc_status<H: HostNetwork>(
    rt: &Runtime<H>,
    sync: Option<crate::sync::Status>,
    coord: Option<CoordStatus>,
    relay: crate::relay::RelayStatus,
    server: Option<crate::server::Status>,
    admin: Option<crate::admin::Status>,
) -> serde_json::Value {
    let mut status =
        serde_json::to_value(rt.engine.status(Instant::now(), unix_now())).unwrap_or_default();
    status["sync"] = serde_json::to_value(sync).unwrap_or_default();
    status["coordinator"] = serde_json::to_value(coord).unwrap_or_default();
    status["relay"] = serde_json::to_value(relay).unwrap_or_default();
    status["server"] = serde_json::to_value(server).unwrap_or_default();
    status["admin"] = serde_json::to_value(admin).unwrap_or_default();
    let network = rt.netconf.status();
    status["routes"] = serde_json::to_value(&network.routes).unwrap_or_default();
    status["dns"] = serde_json::json!(network.dns);
    status["forwarding_ok"] = serde_json::json!(network.forwarding_ok);
    status
}

#[cfg(test)]
mod tests {
    use super::shutdown_runtime;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    use std::time::{Duration, Instant};

    #[test]
    fn announce_retries_quota_and_coalesces_candidate_bursts() {
        let start = Instant::now();
        let mut agenda = super::AnnounceAgenda::new(start);
        assert!(agenda.due(start, true));
        agenda.finished(start, false, None);
        for millis in 1..2000 {
            agenda.changed();
            assert!(!agenda.due(start + Duration::from_millis(millis), true));
        }
        assert!(agenda.due(start + Duration::from_millis(2510), true));
        agenda.finished(start + Duration::from_millis(2510), true, None);
        assert!(!agenda.due(start + Duration::from_secs(19), true));
        assert!(agenda.due(start + Duration::from_secs(20), true));
    }

    #[test]
    fn announce_obeys_retry_after_and_minimum_rate_under_changes() {
        let start = Instant::now();
        let mut agenda = super::AnnounceAgenda::new(start);
        agenda.finished(start, false, Some(Duration::from_secs(7)));
        for millis in 0..7000 {
            agenda.changed();
            assert!(!agenda.due(start + Duration::from_millis(millis), true));
        }
        assert!(agenda.due(start + Duration::from_millis(7510), true));
        let mut attempts = Vec::new();
        for millis in 7510..60_000 {
            let now = start + Duration::from_millis(millis);
            agenda.changed();
            if agenda.due(now, true) {
                attempts.push(now);
                agenda.finished(now, true, None);
            }
        }
        assert!(attempts.len() <= 27);
        assert!(
            attempts
                .windows(2)
                .all(|w| w[1].duration_since(w[0]) >= Duration::from_secs(2))
        );
    }

    #[test]
    fn announce_waits_for_a_lease_without_polling_and_resumes_when_one_arrives() {
        let start = Instant::now();
        let mut agenda = super::AnnounceAgenda::new(start);
        // Sin lease no se anuncia (ni al arrancar, ni ante cambios, ni en el tick periódico) y la tarea no
        // da vueltas en vacío: el siguiente despertar queda siempre en el futuro.
        for secs in 0..=65 {
            let now = start + Duration::from_secs(secs);
            agenda.changed();
            assert!(!agenda.due(now, false), "secs={secs}");
            assert!(agenda.wake() > now, "secs={secs}");
        }
        // Al llegar un lease, el aviso del bucle principal lo hace exigible de inmediato.
        agenda.changed();
        assert!(agenda.due(start + Duration::from_secs(66), true));
    }

    #[test]
    fn apply_retries_back_off_to_30_seconds_and_a_new_file_does_not_wait() {
        let start = Instant::now();
        let (file, other) = ((std::time::UNIX_EPOCH, 10), (std::time::UNIX_EPOCH, 11));
        let mut retry = super::ApplyRetry::default();
        assert!(!retry.due(file, start), "sin fallo previo no hay reintento");
        let mut at = start;
        for wait in [1, 2, 4, 8, 16, 30, 30] {
            retry.failed(file, at);
            let wait = Duration::from_secs(wait);
            assert!(!retry.due(file, at + wait - Duration::from_millis(1)));
            at += wait;
            assert!(retry.due(file, at));
            assert!(!retry.due(file, at), "cada espera se consume una sola vez");
        }
        // Otro fichero no hereda la racha ni espera; un éxito la reinicia.
        assert!(!retry.due(other, at));
        retry.failed(other, at);
        retry.failed(other, at);
        assert!(!retry.due(other, at + Duration::from_secs(1)));
        assert!(retry.due(other, at + Duration::from_secs(2)));
        retry.succeeded();
        retry.failed(other, at);
        assert!(retry.due(other, at + Duration::from_secs(1)));
    }

    /// Los códigos salen de `ConfigError`: si uno cambia de nombre, el reintento no puede perderse en silencio.
    #[test]
    fn clock_dependent_rejections_are_retried_and_invalid_files_are_not() {
        use atenea_one_identity::ConfigError as E;
        for e in [
            E::NotYetValid,
            E::CertNotYetValid,
            E::Expired,
            E::CertExpired,
            E::ClockAnomaly,
        ] {
            assert!(super::retryable(e.code()), "{} depende del reloj", e.code());
        }
        for e in [
            E::TooLarge,
            E::Malformed,
            E::UnknownRoot,
            E::BadCertSignature,
            E::BadConfigSignature,
            E::ScopeMismatch,
            E::WrongDevice,
            E::ConfigRollback,
            E::IssuerRollback,
        ] {
            assert!(
                !super::retryable(e.code()),
                "{} no mejora con el tiempo",
                e.code()
            );
        }
    }

    #[test]
    fn relay_requests_coalesce_and_bound_pair_device_and_inflight_attempts() {
        let start = Instant::now();
        let mut requests = super::RelayRequests::default();
        for _ in 0..100 {
            requests.want([1; 16]);
        }
        assert_eq!(requests.take(start), vec![[1; 16]]);
        requests.want([1; 16]);
        assert!(requests.take(start + Duration::from_secs(30)).is_empty());
        requests.finished([1; 16], start, false, Some(Duration::from_secs(7)));
        assert!(
            requests
                .take(start + Duration::from_millis(6999))
                .is_empty()
        );
        assert_eq!(requests.take(start + Duration::from_secs(8)), vec![[1; 16]]);
        requests.finished([1; 16], start + Duration::from_secs(8), false, None);
        assert!(requests.take(start + Duration::from_secs(59)).is_empty());
        assert_eq!(
            requests.take(start + Duration::from_secs(60)),
            vec![[1; 16]]
        );
        for i in 2..20 {
            requests.want([i; 16]);
        }
        assert_eq!(requests.take(start + Duration::from_secs(60)).len(), 8);
        assert!(requests.take(start + Duration::from_secs(61)).is_empty());
    }

    #[test]
    fn renewal_counters_count_attempt_results_and_deferrals_exactly_in_status() {
        let start = Instant::now();
        let peer = [1; 16];
        let mut requests = super::RelayRequests::default();
        let mut status = serde_json::json!({"counters": {"relay_requests": 7}});
        // La solicitud inicial no es una renovación.
        requests.want(peer);
        assert_eq!(requests.take(start), vec![peer]);
        requests.finished(peer, start, true, None);
        requests.renewals.write_to(&mut status);
        assert_eq!(
            status["counters"],
            serde_json::json!({
                "relay_requests": 7, "relay_renewal_attempts": 0, "relay_renewal_ok": 0,
                "relay_renewal_failed": 0, "relay_renewal_throttled": 0,
            })
        );
        requests.want_renewal(peer);
        for millis in 0..5000 {
            assert!(
                requests
                    .take(start + Duration::from_millis(millis))
                    .is_empty()
            );
        }
        assert_eq!(requests.take(start + Duration::from_secs(6)), vec![peer]);
        requests.want_renewal(peer);
        assert!(requests.take(start + Duration::from_secs(7)).is_empty());
        requests.finished(peer, start + Duration::from_secs(6), true, None);
        requests.want_renewal(peer);
        assert!(requests.take(start + Duration::from_secs(59)).is_empty());
        assert_eq!(requests.take(start + Duration::from_secs(60)), vec![peer]);
        requests.finished(
            peer,
            start + Duration::from_secs(60),
            false,
            Some(Duration::from_secs(10)),
        );
        for millis in 61000..70000 {
            assert!(
                requests
                    .take(start + Duration::from_millis(millis))
                    .is_empty()
            );
        }
        assert_eq!(requests.take(start + Duration::from_secs(71)), vec![peer]);
        requests.finished(peer, start + Duration::from_secs(71), true, None);
        requests.renewals.write_to(&mut status);
        assert_eq!(
            status["counters"],
            serde_json::json!({
                "relay_requests": 7, "relay_renewal_attempts": 3, "relay_renewal_ok": 2,
                "relay_renewal_failed": 1, "relay_renewal_throttled": 3,
            })
        );
    }

    #[test]
    fn announce_publishes_latest_candidates_after_test_coordinator_quota() {
        use std::io::{Read, Write};
        use std::sync::atomic::AtomicU64;
        let unix = Arc::new(AtomicU64::new(100));
        let server_clock = unix.clone();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = crate::config::CoordinatorConfig {
            url: format!("http://{}", listener.local_addr().unwrap()),
            stun: vec![],
            relay: "off".into(),
            relay_ca_file: None,
            insecure_http: true,
        };
        let server = std::thread::spawn(move || {
            let mut last = None;
            let mut accepted = Vec::new();
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut raw = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    assert!(n > 0);
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end]
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        if raw.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                let now = server_clock.load(Ordering::SeqCst);
                let limited = last.is_some_and(|t| now < t + 2);
                if !limited {
                    last = Some(now);
                    accepted.push(String::from_utf8(raw).unwrap());
                }
                let status = if limited {
                    "429 Too Many Requests"
                } else {
                    "200 OK"
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                )
                .unwrap();
            }
            accepted
        });
        let key = atenea_one_identity::signing_key([1; 32]);
        let publish = |candidates: &[std::net::SocketAddr]| {
            crate::coord::announce(
                &config,
                &key,
                [2; 16],
                b"AOCF",
                candidates,
                unix.load(Ordering::SeqCst),
            )
        };
        publish(&[]).unwrap();
        let start = Instant::now();
        let mut agenda = super::AnnounceAgenda::new(start);
        let failed = publish(&["192.0.2.1:1".parse().unwrap()]).unwrap_err();
        agenda.finished(start, false, failed.retry_after);
        for _ in 0..100 {
            agenda.changed();
        }
        assert!(!agenda.due(start + Duration::from_millis(1999), true));
        assert!(agenda.due(start + Duration::from_millis(2510), true));
        unix.store(102, Ordering::SeqCst);
        publish(&["192.0.2.1:99".parse().unwrap()]).unwrap();
        agenda.finished(start + Duration::from_millis(2510), true, None);
        assert!(!agenda.due(start + Duration::from_secs(19), true));
        let accepted = server.join().unwrap();
        assert_eq!(accepted.len(), 2);
        assert!(accepted[1].contains("192.0.2.1:99"));
        assert!(!accepted[1].contains("192.0.2.1:1"));
    }

    #[test]
    fn shutdown_finishes_after_cleanup_without_waiting_for_blocking_http() {
        struct Cleanup(Arc<AtomicBool>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let (started, wait_started) = mpsc::channel();
        runtime.spawn_blocking(move || {
            started.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(20));
        });
        wait_started.recv_timeout(Duration::from_secs(3)).unwrap();
        let cleaned = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let result: Result<(), &str> = runtime.block_on(async {
            let _resources = Cleanup(cleaned.clone());
            Ok(())
        });
        assert_eq!(result, Ok(()));
        assert!(
            cleaned.load(Ordering::SeqCst),
            "los recursos se liberan antes de cerrar el runtime"
        );
        shutdown_runtime(runtime);
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "el HTTP bloqueante no debe retrasar la parada"
        );
    }
}
