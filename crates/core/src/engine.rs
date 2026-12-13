// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Máquina de estados del agente: sin E/S. Recibe eventos y devuelve acciones.
//!
//! Un par puede alcanzarse por tres caminos (preferencia `directo > relay UDP > relay TLS`) que
//! comparten UNA sesión Noise y un único espacio de contadores (ADR-003): cambiar de camino no
//! cambia claves; el antirreplay del receptor elimina las copias. Un camino solo cuenta como sano
//! con paquetes AUTENTICADOS recibidos por él (docs/protocol/relay-v2.md §7).
//! Las rutas firmadas solo amplían orígenes autorizados y destinos locales; no hay tránsito
//! entre pares. En salida prima la dirección exacta y después el prefijo más largo (§4 de v2).

use crate::packet::parse_ip;
use crate::relay::RelayKind;
use atenea_one_crypto::cookie::{self, CachedCookie, CookieSecrets, LoadWindow, PreDh, Source};
use atenea_one_crypto::{self as crypto, PendingInit, Session, StaticKeypair};
use atenea_one_identity::{CLOCK_TOLERANCE_SECS, DeviceConfig, DeviceId, NetworkId, Prefix};
use atenea_one_nat_traversal::{MAX_CANDIDATES, sanitize_candidates};
use atenea_one_policies::{Policy, classify, prefix_contains};
use atenea_one_protocol::{self as proto, Packet, ParseError};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

/// Reintento de handshake y caducidad de un handshake sin respuesta.
const HANDSHAKE_RETRY: Duration = Duration::from_secs(5);
/// Un paquete en cola espera como máximo este tiempo a que haya sesión.
const QUEUE_TTL: Duration = Duration::from_secs(10);
/// Solo se renegocia una sesión que está cerca de caducar si hubo tráfico reciente.
const ACTIVE_WINDOW: Duration = Duration::from_secs(15);
/// Mensajes 1 por segundo (cada uno cuesta un DH) admitidos de orígenes sin par asociado.
const INIT_RATE: f64 = 50.0;
/// Mensajes 1 por segundo y ráfaga de un mismo origen desconocido (IP; IPv6 por /64).
const ORIGIN_INIT_RATE: f64 = 2.0;
const ORIGIN_INIT_BURST: f64 = 5.0;
/// Orígenes desconocidos recordados a la vez; con la tabla llena de orígenes activos se descarta.
const MAX_ORIGINS: usize = 1024;
const ORIGIN_IDLE: Duration = Duration::from_secs(10);
/// Mensajes 1 por segundo y ráfaga reservados a cada par configurado (origen conocido o relay).
const PEER_INIT_RATE: f64 = 10.0;
const PEER_INIT_BURST: f64 = 20.0;
/// Sondeo (hole punching): ventana y límite de envíos del mismo mensaje 1 (~1 s con jitter ±25 %).
const PROBE_WINDOW: Duration = Duration::from_secs(10);
const PROBE_MAX_ROUNDS: u32 = 12;
/// Intervalo mínimo entre rendezvous al coordinator para un mismo par.
const RENDEZVOUS_MIN_INTERVAL: Duration = Duration::from_secs(5);
/// Paquete vacío con un único camino establecido (los mapeos UDP de los NAT caducan a ~30 s).
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
/// Keepalive de cada camino cuando hay un camino alternativo establecido (detección rápida).
const FAST_KEEPALIVE: Duration = Duration::from_secs(4);
/// Sin nada autenticado del par por la ruta directa durante este tiempo, se da por perdida.
const PATH_DEAD_AFTER: Duration = Duration::from_secs(45);
/// Un camino está sano si recibió un paquete autenticado en esta ventana.
const HEALTH_WINDOW: Duration = Duration::from_secs(9);
/// Un camino preferido debe estar sano de forma continua este tiempo antes de volver a él.
const UPGRADE_HOLD: Duration = Duration::from_secs(5);
/// Se envió tráfico y no llegó nada autenticado en este tiempo: se sospecha del camino.
const SUSPECT_AFTER: Duration = Duration::from_secs(4);
/// Sondeo directo sin éxito durante este tiempo: se pide relay en paralelo.
const RELAY_AFTER_PROBE: Duration = Duration::from_secs(4);
const RELAY_REQUEST_INTERVAL: Duration = Duration::from_secs(5);
/// El directo lleva sano este tiempo: se libera la asignación del relay.
const RELEASE_AFTER_DIRECT: Duration = Duration::from_secs(30);
/// Un par con un solo camino emite un keepalive cada `KEEPALIVE_INTERVAL` (15 s), más que `HEALTH_WINDOW` (9 s): un directo sano
/// pero inactivo lleva hasta 15 s sin recibir y no por eso está caído. Mientras el relay lleve listo menos que esto, el par aún
/// puede estar en keepalive lento, y el silencio del directo no basta para abandonarlo.
const SLOW_KEEPALIVE_GRACE: Duration = Duration::from_secs(17);
/// Tras un despertar de al menos esto se descartan las sesiones: coincide con `REKEY_AFTER_TIME` (120 s), a partir de
/// la cual el par ya quiere renegociar y a los 180 s las rechaza.
const SESSION_RESET_AFTER_SLEEP: Duration = Duration::from_secs(120);
/// Pares que inician la conexión al arrancar sin esperar a un primer paquete (ADR-032); el resto, con su primer paquete.
const WARMUP_MAX_PEERS: usize = 16;

/// Retardo creciente tras un sondeo fallido: 30, 60, 120, 240 y 300 s como máximo.
fn backoff(failures: u32) -> Duration {
    Duration::from_secs((30u64 << failures.saturating_sub(1).min(4)).min(300))
}

/// Las pistas del coordinator levantan el retroceso de sondeo de un par como mucho una vez en este
/// intervalo (el retroceso mínimo): un coordinator hostil no mantiene el sondeo continuo (T16).
const HINT_LIFT_INTERVAL: Duration = Duration::from_secs(30);

/// Próximo reenvío del sondeo: 1 s ±25 %.
fn next_probe(now: Instant, random: u32) -> Instant {
    now + Duration::from_millis(750 + u64::from(random % 501))
}

/// Información de NAT y candidatos propios que muestra el estado.
#[derive(Serialize, Clone)]
pub struct NatStatus {
    pub mapping: &'static str,
    pub reflexive: Option<String>,
    pub candidates: Vec<String>,
}

/// Camino hacia un par, de mayor a menor preferencia.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathKind {
    Direct,
    RelayUdp,
    RelayTls,
}

const PATHS: [PathKind; 3] = [PathKind::Direct, PathKind::RelayUdp, PathKind::RelayTls];

impl PathKind {
    fn idx(self) -> usize {
        self as usize
    }

    fn name(self) -> &'static str {
        match self {
            PathKind::Direct => "direct",
            PathKind::RelayUdp => "relay-udp",
            PathKind::RelayTls => "relay-tls",
        }
    }

    fn of(k: RelayKind) -> PathKind {
        match k {
            RelayKind::Udp => PathKind::RelayUdp,
            RelayKind::Tls => PathKind::RelayTls,
        }
    }

    fn relay(self) -> Option<RelayKind> {
        match self {
            PathKind::Direct => None,
            PathKind::RelayUdp => Some(RelayKind::Udp),
            PathKind::RelayTls => Some(RelayKind::Tls),
        }
    }
}

/// Por dónde llegó un datagrama.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Via {
    Direct(SocketAddr),
    Relay(RelayKind, [u8; 16]),
}

impl Via {
    fn kind(self) -> PathKind {
        match self {
            Via::Direct(_) => PathKind::Direct,
            Via::Relay(k, _) => PathKind::of(k),
        }
    }
}

pub enum Out {
    Udp(SocketAddr, Vec<u8>),
    /// Datagrama de Atenea para un par por su asignación de relay.
    Relay {
        peer: DeviceId,
        kind: RelayKind,
        relay_id: [u8; 16],
        dg: Vec<u8>,
    },
    Tun(Vec<u8>),
}

#[derive(Default)]
struct Counters(BTreeMap<&'static str, u64>);

impl Counters {
    fn inc(&mut self, k: &'static str) {
        *self.0.entry(k).or_insert(0) += 1;
    }
}

/// Cubo de tokens: `rate` por segundo con ráfaga máxima `burst`.
struct Limiter {
    tokens: f64,
    last: Option<Instant>,
    rate: f64,
    burst: f64,
}

impl Limiter {
    fn new(rate: f64, burst: f64) -> Limiter {
        Limiter {
            tokens: burst,
            last: None,
            rate,
            burst,
        }
    }

    fn allow(&mut self, now: Instant) -> bool {
        if let Some(last) = self.last {
            let dt = now.saturating_duration_since(last).as_secs_f64();
            self.tokens = (self.tokens + dt * self.rate).min(self.burst);
        }
        self.last = Some(now);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Agrupa IPv6 por /64: un atacante con un prefijo no multiplica sus cubos.
fn origin_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return IpAddr::V4(v4);
            }
            let mut o = a.octets();
            o[8..].fill(0);
            IpAddr::V6(o.into())
        }
        v4 => v4,
    }
}

/// Sondeo en curso: reenvío periódico (mismo mensaje 1, o keepalives con sesión) a los candidatos.
struct Probe {
    started: Instant,
    next_at: Instant,
    rounds: u32,
}

struct InitRoute {
    sends: u32,
    retried_round: Option<u32>,
}

#[derive(Default, Clone)]
struct PathStat {
    /// Solo relays: la asignación está lista para enviar.
    ready: bool,
    relay_id: Option<[u8; 16]>,
    last_rx: Option<Instant>,
    healthy_since: Option<Instant>,
    /// Solo relays: desde cuándo está lista la asignación.
    ready_since: Option<Instant>,
    last_tx: Option<Instant>,
    rtt_ms: Option<u32>,
}

struct Peer {
    device_id: DeviceId,
    public: [u8; 32],
    addrs: Vec<IpAddr>,
    routes: Vec<Prefix>,
    /// Ruta directa CONFIRMADA: solo cambia con un paquete Noise autenticado del par.
    endpoint: Option<SocketAddr>,
    /// Pistas estáticas de la configuración firmada (no autenticadas como ruta).
    cfg_endpoints: Vec<SocketAddr>,
    /// Pistas del coordinator (saneadas, acotadas, no autenticadas).
    candidates: Vec<SocketAddr>,
    current: Option<Session>,
    previous: Option<Session>,
    /// Sesión de respondedor aún sin confirmar por un paquete válido del iniciador.
    next: Option<Session>,
    pending: Option<(PendingInit, Instant)>,
    /// Mensaje 1 en vuelo, para reenviarlo idéntico durante el sondeo.
    pending_dg: Option<Vec<u8>>,
    init_routes: HashMap<Via, InitRoute>,
    cookies: HashMap<Source, CachedCookie>,
    probe: Option<Probe>,
    /// Sondeo del directo con la sesión ya establecida (keepalives cifrados a los candidatos).
    kprobe: Option<Probe>,
    probe_failures: u32,
    /// Sin sondeo ciego hasta este instante; el tráfico pendiente permite pedir pistas y relay.
    hold_until: Option<Instant>,
    /// Hasta este instante las pistas no vuelven a levantar el retroceso.
    hint_lift_at: Option<Instant>,
    next_rendezvous: Option<Instant>,
    rendezvous_wanted: bool,
    relay_wanted: bool,
    next_relay_request: Option<Instant>,
    last_attempt: Option<Instant>,
    /// Sondeo iniciado por el arranque, no por tráfico (ADR-032): si falla no cuenta como fallo ni activa el retroceso.
    speculative: bool,
    queued: Option<(Vec<u8>, Instant)>,
    last_init_ts: Option<u64>,
    /// Respuestas de cookie reservadas: desconocidos no consumen este cupo.
    cookie_limiter: Limiter,
    /// Cupo propio de mensajes 1: un tercero no puede gastar el de un par configurado.
    init_limiter: Limiter,
    /// Último mensaje 1 aceptado y su respuesta, para repetirla ante retransmisiones idénticas.
    last_init_cache: Option<(Vec<u8>, Vec<u8>)>,
    last_handshake: Option<Instant>,
    /// Última actividad de datos (envío o recepción).
    last_data: Option<Instant>,
    /// Último envío de datos de usuario (no keepalives).
    last_data_tx: Option<Instant>,
    /// Primer dato de usuario enviado desde la última vez que el par contestó (nada autenticado recibido después).
    data_pending_since: Option<Instant>,
    stat: [PathStat; 3],
    /// Camino por el que se envían los datos.
    active: PathKind,
    tx_bytes: u64,
    rx_bytes: u64,
}

impl Peer {
    fn new(device_id: DeviceId, public: [u8; 32]) -> Peer {
        Peer {
            device_id,
            public,
            addrs: Vec::new(),
            routes: Vec::new(),
            endpoint: None,
            cfg_endpoints: Vec::new(),
            candidates: Vec::new(),
            current: None,
            previous: None,
            next: None,
            pending: None,
            pending_dg: None,
            init_routes: HashMap::new(),
            cookies: HashMap::new(),
            probe: None,
            kprobe: None,
            probe_failures: 0,
            hold_until: None,
            hint_lift_at: None,
            next_rendezvous: None,
            rendezvous_wanted: false,
            relay_wanted: false,
            next_relay_request: None,
            last_attempt: None,
            speculative: false,
            queued: None,
            last_init_ts: None,
            init_limiter: Limiter::new(PEER_INIT_RATE, PEER_INIT_BURST),
            cookie_limiter: Limiter::new(2.0, 4.0),
            last_init_cache: None,
            last_handshake: None,
            last_data: None,
            last_data_tx: None,
            data_pending_since: None,
            stat: Default::default(),
            active: PathKind::Direct,
            tx_bytes: 0,
            rx_bytes: 0,
        }
    }

    fn init_source(&self, via: Via, net: &NetworkId, own: &DeviceId) -> Option<Source> {
        match via {
            Via::Direct(addr) => Source::direct(addr).ok(),
            Via::Relay(_, id) => Some(Source::relay(&id, net, own, &self.device_id)),
        }
    }

    fn send_init(
        &mut self,
        via: Via,
        net: &NetworkId,
        own: &DeviceId,
        now: Instant,
        retry: bool,
    ) -> Option<Out> {
        let (_, started) = self.pending.as_ref()?;
        if now.saturating_duration_since(*started) >= PROBE_WINDOW {
            return None;
        }
        let source = self.init_source(via, net, own)?;
        let round = self.probe.as_ref().map_or(1, |p| p.rounds);
        if !self.init_routes.contains_key(&via)
            && self.init_routes.len() >= MAX_CANDIDATES + self.cfg_endpoints.len() + 9
        {
            return None;
        }
        let route = self.init_routes.entry(via).or_insert(InitRoute {
            sends: 0,
            retried_round: None,
        });
        if route.sends >= PROBE_MAX_ROUNDS
            || (retry && (route.sends == 0 || route.retried_round == Some(round)))
        {
            return None;
        }
        let mut dg = self.pending_dg.as_ref()?.clone();
        dg[130..].fill(0);
        if let Some(cookie) = self
            .cookies
            .get(&source)
            .and_then(|c| c.get(&self.public, &source, now))
        {
            let mac = cookie::mac16(cookie, &dg[..130]);
            dg[130..].copy_from_slice(&mac);
        }
        route.sends += 1;
        if retry {
            route.retried_round = Some(round);
        }
        Some(self.reply(via, dg))
    }

    /// La IP es un origen conocido de este par (ruta confirmada o pistas); no está autenticada.
    fn knows_ip(&self, ip: IpAddr) -> bool {
        self.endpoint
            .iter()
            .chain(&self.cfg_endpoints)
            .chain(&self.candidates)
            .any(|a| a.ip() == ip)
    }

    /// ¿Hay forma de enviar por ese camino?
    fn sendable(&self, k: PathKind) -> bool {
        match k {
            PathKind::Direct => self.endpoint.is_some(),
            _ => self.stat[k.idx()].ready,
        }
    }

    fn healthy(&self, k: PathKind, now: Instant) -> bool {
        self.sendable(k)
            && self.stat[k.idx()]
                .last_rx
                .is_some_and(|t| now.duration_since(t) < HEALTH_WINDOW)
    }

    /// Vivo aunque inactivo: con un único camino el keepalive es de 15 s, así que `healthy` (9 s) lo da por
    /// caído durante parte de cada intervalo. Para informar o para no tirarlo basta con esto.
    fn alive(&self, k: PathKind, now: Instant) -> bool {
        self.sendable(k)
            && self.stat[k.idx()]
                .last_rx
                .is_some_and(|t| now.duration_since(t) < KEEPALIVE_INTERVAL + HEALTH_WINDOW)
    }

    /// Registra un paquete AUTENTICADO recibido por `k`.
    fn note_rx(&mut self, k: PathKind, now: Instant) {
        let s = &mut self.stat[k.idx()];
        if s.last_rx
            .is_none_or(|t| now.duration_since(t) >= HEALTH_WINDOW)
        {
            s.healthy_since = Some(now);
        }
        s.last_rx = Some(now);
    }

    /// Camino de envío: el activo, o el mejor disponible si el activo no se puede usar.
    fn send_path(&self) -> Option<PathKind> {
        if self.sendable(self.active) {
            Some(self.active)
        } else {
            PATHS.into_iter().find(|k| self.sendable(*k))
        }
    }

    fn out(&self, k: PathKind, dg: Vec<u8>) -> Option<Out> {
        match k {
            PathKind::Direct => self.endpoint.map(|e| Out::Udp(e, dg)),
            _ => Some(Out::Relay {
                peer: self.device_id,
                relay_id: self.stat[k.idx()].relay_id?,
                kind: k.relay()?,
                dg,
            }),
        }
    }

    fn reply(&self, via: Via, dg: Vec<u8>) -> Out {
        match via {
            Via::Direct(a) => Out::Udp(a, dg),
            Via::Relay(kind, relay_id) => Out::Relay {
                peer: self.device_id,
                kind,
                relay_id,
                dg,
            },
        }
    }

    fn established_paths(&self) -> usize {
        PATHS.into_iter().filter(|k| self.sendable(*k)).count()
    }

    fn last_rx_any(&self) -> Option<Instant> {
        self.stat.iter().filter_map(|s| s.last_rx).max()
    }

    /// Anota un dato de usuario enviado; si nada contestó aún, es el primero sin respuesta.
    fn note_data_tx(&mut self, now: Instant) {
        self.last_data_tx = Some(now);
        self.data_pending_since.get_or_insert(now);
    }

    /// Cambia el camino activo; los datos sin respuesta lo eran por el anterior y dejan de contar.
    fn set_active(&mut self, k: PathKind) {
        self.active = k;
        self.data_pending_since = None;
    }

    /// El camino activo recibió algo después del primer dato pendiente: ya tuvo respuesta. Los keepalives que llegan por otro
    /// camino (el relay) no cuentan: no dicen nada de si el activo funciona.
    fn clear_answered_data(&mut self) {
        if self.data_pending_since.is_some_and(|p| {
            self.stat[self.active.idx()]
                .last_rx
                .is_some_and(|rx| rx >= p)
        }) {
            self.data_pending_since = None;
        }
    }

    /// ¿Hay que dejar el camino activo, que no figura sano, por `to`? Solo con evidencia de que el par vive por `to` y no por el
    /// activo:
    /// - `to` debe haber dado señales **claramente más recientes** (más de `FAST_KEEPALIVE`) que el activo. Si ambos llevan casi el
    ///   mismo silencio el par está inactivo o ya soltó uno de los dos (la liberación del relay es independiente en cada extremo:
    ///   quien lo soltó pasa a keepalive lento y el otro aún ve «sano» un relay sin asignación) y cambiar sería ir a ciegas.
    /// - Y no si es solo inactividad: un directo que recibió hace menos de `SLOW_KEEPALIVE_GRACE`, con un relay recién listo y sin
    ///   datos sin respuesta desde hace `SUSPECT_AFTER`, no ha fallado (el par puede estar aún en keepalive lento y la ventana de
    ///   salud es más corta que él). Con datos sin contestar, o pasado ese margen, sí.
    fn leave_active_for(&self, to: PathKind, now: Instant) -> bool {
        let clearly_fresher = match (
            self.stat[self.active.idx()].last_rx,
            self.stat[to.idx()].last_rx,
        ) {
            (Some(active), Some(other)) => other > active + FAST_KEEPALIVE,
            _ => true,
        };
        let direct_only_idle = self.active == PathKind::Direct
            && self.stat[0]
                .last_rx
                .is_some_and(|rx| now.duration_since(rx) < SLOW_KEEPALIVE_GRACE);
        let relay_is_new = to != PathKind::Direct
            && self.stat[to.idx()]
                .ready_since
                .is_some_and(|t| now.duration_since(t) < SLOW_KEEPALIVE_GRACE);
        let data_unanswered = self
            .data_pending_since
            .is_some_and(|p| now.duration_since(p) >= SUSPECT_AFTER);
        clearly_fresher && !(direct_only_idle && relay_is_new && !data_unanswered)
    }

    fn path_name(&self, now: Instant) -> &'static str {
        if self.alive(self.active, now) {
            self.active.name()
        } else if let Some(k) = PATHS.into_iter().find(|k| self.healthy(*k, now)) {
            k.name()
        } else if self.pending.is_some() && self.probe.is_some() {
            "probing"
        } else {
            "none"
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Current,
    Next,
    Previous,
}

impl Peer {
    /// Olvida el endpoint directo aprendido si cae dentro de un prefijo alcanzable solo por túnel: el paquete UDP
    /// viajaría anidado por él. Reinicia la salud del camino directo, que ya no existe.
    fn forget_endpoint_if(&mut self, inside: impl Fn(&SocketAddr) -> bool) {
        if self.endpoint.as_ref().is_some_and(inside) {
            self.endpoint = None;
            self.stat[0].last_rx = None;
            self.stat[0].healthy_since = None;
        }
    }

    fn session(&mut self, slot: Slot) -> Option<&mut Session> {
        match slot {
            Slot::Current => self.current.as_mut(),
            Slot::Next => self.next.as_mut(),
            Slot::Previous => self.previous.as_mut(),
        }
    }

    fn slot_of(&self, index: u32) -> Option<Slot> {
        let has = |s: &Option<Session>| s.as_ref().is_some_and(|s| s.local_index == index);
        if has(&self.current) {
            Some(Slot::Current)
        } else if has(&self.next) {
            Some(Slot::Next)
        } else if has(&self.previous) {
            Some(Slot::Previous)
        } else {
            None
        }
    }

    fn usable_current(&self, now: Instant) -> bool {
        self.current.as_ref().is_some_and(|s| !s.is_expired(now))
    }
}

#[derive(Serialize)]
pub struct PathStatus {
    pub kind: &'static str,
    pub ready: bool,
    pub healthy: bool,
    pub last_rx_secs: Option<u64>,
    pub rtt_ms: Option<u32>,
}

#[derive(Default, Serialize)]
pub struct ProbeStatus {
    pub failures: u32,
    pub hold_secs: Option<u64>,
    pub relay_wanted: bool,
}

#[derive(Serialize)]
pub struct PeerStatus {
    pub device_id: DeviceId,
    pub public_key: String,
    /// Direcciones del túnel del par (de la configuración firmada; el nombre no viaja en ella).
    pub addrs: Vec<String>,
    /// Nombre de visualización que reparte el control plane (ADR-012); no firmado, solo para mostrar.
    pub name: Option<String>,
    /// Servicios que el par publica (ADR-024); solo informativos, nunca abren acceso.
    pub services: Vec<crate::services::PeerService>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'static str>,
    /// Versiones instaladas del par (ADR-025): la última lista que informó, `[]` si no informó o no tiene nada.
    pub versions: Vec<crate::versions::ComponentVersion>,
    /// Cuándo las informó (RFC 3339 del servidor); `null` si nunca: «sin informar», distinto de «sin componentes».
    pub versions_at: Option<String>,
    pub endpoint: Option<String>,
    pub session: Option<String>,
    pub last_handshake_secs_ago: Option<u64>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    /// `direct`, `relay-udp`, `relay-tls` (camino sano en uso), `probing` (hole punching en curso) o `none`.
    pub path: &'static str,
    pub candidates: usize,
    pub last_rx_secs: Option<u64>,
    pub paths: Vec<PathStatus>,
    pub probe: ProbeStatus,
}

#[derive(Serialize)]
pub struct ConfigStatus {
    pub version: u64,
    pub valid_until_unix: Option<u64>,
    pub lease_active: bool,
    pub last_error: Option<&'static str>,
    /// Mensaje legible del último rechazo cuando el código no basta (p. ej. `network_overlap`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_detail: Option<String>,
}

#[derive(Serialize)]
pub struct Status {
    pub nat: Option<NatStatus>,
    pub public_key: String,
    /// Direcciones del túnel de este dispositivo.
    pub addrs: Vec<String>,
    /// Nombre del sistema de este dispositivo (ADR-012).
    pub hostname: Option<String>,
    pub counters: BTreeMap<&'static str, u64>,
    pub config: ConfigStatus,
    pub peers: Vec<PeerStatus>,
    /// Servicios TCP detectados en este equipo (ADR-024, fase 2); solo se publican con `publish = true`.
    pub services: Vec<crate::services::Service>,
    pub services_truncated: bool,
    /// `[services] publish` en vigor; la aplicación lo lee para pintar el interruptor (ADR-024, fase 5).
    pub services_publish: bool,
    /// Versiones instaladas de este equipo (ADR-025); `null` hasta la primera detección, y entonces no se informan.
    pub versions: Option<Vec<crate::versions::ComponentVersion>>,
}

pub struct Engine {
    net: NetworkId,
    keys: StaticKeypair,
    device: DeviceId,
    cookie_secrets: Option<CookieSecrets>,
    cookie_load: LoadWindow,
    cookie_global: Limiter,
    cookie_origins: HashMap<Source, Limiter>,
    cookie_sweep: Option<Instant>,
    own: Vec<IpAddr>,
    advertised: Vec<Prefix>,
    /// Red del túnel y subredes (propias y de los pares): nada de ello es un destino de sondeo directo.
    tunnel_only: Vec<Prefix>,
    /// Parte de `tunnel_only` derivada de la configuración firmada (sin las rutas de otros túneles del host).
    config_tunnel: Vec<Prefix>,
    /// Rutas del host que salen por otro túnel (otra red Atenea, VPN): sondear ahí anidaría túneles.
    host_tunnel: Vec<Prefix>,
    peers: Vec<Peer>,
    by_addr: HashMap<IpAddr, usize>,
    by_key: HashMap<[u8; 32], usize>,
    by_index: HashMap<u32, usize>,
    /// Cubo global de mensajes 1 de orígenes sin par asociado.
    limiter: Limiter,
    origins: HashMap<IpAddr, Limiter>,
    /// Un mensaje 1 con marca anterior a este instante (arranque del agente) no se acepta.
    init_floor: u64,
    counters: Counters,
    policy: Option<Policy>,
    /// Ventana (not_before, not_after) de la configuración vigente; sin ella todo se deniega.
    lease: Option<(u64, u64)>,
    /// Hora máxima vista con el lease vigente, sin pasar de su fin: un reloj que retrocede más que
    /// la tolerancia no alarga ni revive el lease (ADR-002 §3; al reiniciar lo cubre `verify_config`).
    clock_high: u64,
    config_version: u64,
    last_config_error: Option<&'static str>,
    last_config_error_detail: Option<String>,
    nat: Option<NatStatus>,
    services: (Vec<crate::services::Service>, bool),
    services_publish: bool,
    /// Nombres de visualización (ADR-012): nunca intervienen en la identidad ni en la política.
    names: HashMap<DeviceId, String>,
    roles: HashMap<DeviceId, &'static str>,
    peer_services: HashMap<DeviceId, Vec<crate::services::PeerService>>,
    peer_versions: HashMap<DeviceId, crate::versions::PeerVersions>,
    own_versions: Option<Vec<crate::versions::ComponentVersion>>,
    hostname: Option<String>,
    probe_random: fn() -> u32,
    /// El calentamiento de arranque (ADR-032) ya se hizo en este proceso.
    warmed: bool,
}

impl Engine {
    /// Sin configuración: deniega todo hasta `apply_config` (fail-closed, ADR-002).
    /// `init_floor`: marca (unix) mínima de un mensaje 1; el arranque la fija para que un mensaje 1
    /// capturado antes de reiniciar no vuelva a aceptarse.
    pub fn new(net: NetworkId, keys: StaticKeypair, init_floor: u64) -> Engine {
        Engine {
            net,
            keys,
            device: [0; 16],
            cookie_secrets: CookieSecrets::new(Instant::now()).ok(),
            cookie_load: LoadWindow::new(Instant::now(), cookie::DEFAULT_THRESHOLD),
            cookie_global: Limiter::new(100.0, 100.0),
            cookie_origins: HashMap::new(),
            cookie_sweep: None,
            own: Vec::new(),
            advertised: Vec::new(),
            tunnel_only: Vec::new(),
            config_tunnel: Vec::new(),
            host_tunnel: Vec::new(),
            peers: Vec::new(),
            by_addr: HashMap::new(),
            by_key: HashMap::new(),
            by_index: HashMap::new(),
            limiter: Limiter::new(INIT_RATE, INIT_RATE),
            origins: HashMap::new(),
            init_floor,
            counters: Counters::default(),
            policy: None,
            lease: None,
            clock_high: 0,
            config_version: 0,
            last_config_error: None,
            last_config_error_detail: None,
            nat: None,
            names: HashMap::new(),
            services: (Vec::new(), false),
            services_publish: false,
            roles: HashMap::new(),
            peer_services: HashMap::new(),
            peer_versions: HashMap::new(),
            own_versions: None,
            hostname: None,
            probe_random: crypto::random_u32,
            warmed: false,
        }
    }

    pub fn set_cookie_threshold(&mut self, threshold: std::num::NonZeroU32) {
        self.cookie_load = LoadWindow::new(Instant::now(), threshold);
    }

    fn cookie_allow(&mut self, source: Source, now: Instant) -> bool {
        if !self.cookie_origins.contains_key(&source) && self.cookie_origins.len() >= 4096 {
            if self
                .cookie_sweep
                .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(100))
            {
                self.cookie_origins.retain(|_, l| {
                    l.last.is_some_and(|at| {
                        l.tokens + now.saturating_duration_since(at).as_secs_f64() * l.rate
                            < l.burst
                    })
                });
                self.cookie_sweep = Some(now);
            }
            if self.cookie_origins.len() >= 4096 {
                return false;
            }
        }
        self.cookie_origins
            .entry(source)
            .or_insert_with(|| Limiter::new(20.0, 20.0))
            .allow(now)
            && self.cookie_global.allow(now)
    }

    fn cookie_reply_allow(
        &mut self,
        via: Via,
        hint: Option<&DeviceId>,
        source: Source,
        now: Instant,
    ) -> bool {
        let known = match (via, hint) {
            (Via::Direct(addr), _) => self.peers.iter().position(|p| {
                p.endpoint
                    .iter()
                    .chain(&p.cfg_endpoints)
                    .chain(&p.candidates)
                    .any(|a| crate::net::from_wire(*a) == crate::net::from_wire(addr))
            }),
            (Via::Relay(_, _), Some(id)) => self.peers.iter().position(|p| p.device_id == *id),
            _ => None,
        };
        let allowed = match known {
            Some(pi) => self.peers[pi].cookie_limiter.allow(now),
            None => self.cookie_allow(source, now),
        };
        if !allowed {
            self.counters.inc(if known.is_some() {
                "cookie_reply_ratelimited_peer"
            } else {
                "cookie_reply_ratelimited_unknown"
            });
        }
        allowed
    }

    /// Cupo de un origen desconocido; la tabla está acotada y se purga de orígenes inactivos.
    fn origin_allow(&mut self, key: IpAddr, now: Instant) -> bool {
        if !self.origins.contains_key(&key) && self.origins.len() >= MAX_ORIGINS {
            self.origins.retain(|_, l| {
                l.last
                    .is_some_and(|t| now.saturating_duration_since(t) < ORIGIN_IDLE)
            });
            if self.origins.len() >= MAX_ORIGINS {
                return false;
            }
        }
        self.origins
            .entry(key)
            .or_insert_with(|| Limiter::new(ORIGIN_INIT_RATE, ORIGIN_INIT_BURST))
            .allow(now)
    }

    /// Aplica una configuración ya verificada y persistida. Conserva las sesiones de los peers cuya
    /// clave no cambió; destruye las de peers eliminados o con clave nueva (ADR-002).
    pub fn apply_config(&mut self, cfg: &DeviceConfig) {
        self.device = cfg.device_id;
        let mut old = std::mem::take(&mut self.peers);
        // Prefijos alcanzables únicamente a través del túnel: red del túnel, rutas de los pares y las propias,
        // más las rutas del host que salen por otro túnel.
        let config_tunnel: Vec<Prefix> = cfg
            .network_prefixes
            .iter()
            .cloned()
            .chain(cfg.peers.iter().flat_map(|p| p.routes.iter().cloned()))
            .chain(cfg.advertised.iter().map(|r| r.prefix.clone()))
            .collect();
        let tunnel_only: Vec<Prefix> = config_tunnel
            .iter()
            .chain(&self.host_tunnel)
            .cloned()
            .collect();
        for p in &cfg.peers {
            let mut peer = match old
                .iter()
                .position(|o| o.device_id == p.device_id && o.public == p.noise_pubkey)
            {
                Some(i) => old.swap_remove(i),
                None => Peer::new(p.device_id, p.noise_pubkey),
            };
            peer.addrs = p.addrs.clone();
            peer.cookies.clear();
            peer.routes = p.routes.clone();
            peer.cfg_endpoints = p
                .endpoints
                .iter()
                .copied()
                .filter(|e| !tunnel_only.iter().any(|t| prefix_contains(t, &e.ip())))
                .collect();
            peer.candidates
                .retain(|c| !tunnel_only.iter().any(|t| prefix_contains(t, &c.ip())));
            // Una configuración nueva puede cubrir con una ruta el endpoint que ya se había aprendido.
            peer.forget_endpoint_if(|a| tunnel_only.iter().any(|t| prefix_contains(t, &a.ip())));
            self.peers.push(peer);
        }
        self.config_tunnel = config_tunnel;
        self.tunnel_only = tunnel_only;
        self.own = cfg.tunnel_addrs.clone();
        self.advertised = cfg.advertised.iter().map(|r| r.prefix.clone()).collect();
        self.policy = Some(Policy::new(cfg));
        self.lease = Some((cfg.not_before, cfg.not_after));
        self.config_version = cfg.config_version;
        self.last_config_error = None;
        self.last_config_error_detail = None;
        self.reindex();
        self.counters.inc("config_applied");
    }

    /// Rutas del host que salen por otro túnel. Un candidato dentro de ellas no es directo: el
    /// paquete UDP viajaría anidado por ese otro túnel (y por su relay). Poda candidatos y el
    /// endpoint ya aprendido; las pistas estáticas de la configuración se reevalúan al aplicarla.
    /// shortcut: se ignoran rutas anchas (< /8 en IPv4, < /16 en IPv6: VPN de túnel completo), que
    /// descartarían todo candidato público; subir si hace falta distinguir una VPN de salida.
    pub fn set_host_tunnel_routes(&mut self, mut routes: Vec<Prefix>) {
        routes.retain(|r| r.len >= if r.addr.is_ipv4() { 8 } else { 16 });
        if routes == self.host_tunnel {
            return;
        }
        self.tunnel_only = self.config_tunnel.iter().chain(&routes).cloned().collect();
        self.host_tunnel = routes;
        let tunnel_only = &self.tunnel_only;
        let inside = |a: &SocketAddr| tunnel_only.iter().any(|t| prefix_contains(t, &a.ip()));
        for peer in &mut self.peers {
            peer.candidates.retain(|c| !inside(c));
            peer.forget_endpoint_if(inside);
        }
    }

    /// Una configuración rechazada no revoca la vigente (sigue hasta su lease).
    pub fn note_config_error(&mut self, code: &'static str, detail: Option<String>) {
        self.counters.inc("config_rejected");
        self.last_config_error = Some(code);
        self.last_config_error_detail = detail;
    }

    pub fn knows_peer(&self, id: &DeviceId) -> bool {
        self.peers.iter().any(|p| &p.device_id == id)
    }

    /// Dentro de `[not_before - 30, not_after + 30)` (ADR-002).
    pub fn lease_active(&self, unix: u64) -> bool {
        unix + CLOCK_TOLERANCE_SECS >= self.clock_high
            && self.lease.is_some_and(|(nb, na)| {
                unix + CLOCK_TOLERANCE_SECS >= nb && unix < na + CLOCK_TOLERANCE_SECS
            })
    }

    fn reindex(&mut self) {
        self.by_addr.clear();
        self.by_key.clear();
        self.by_index.clear();
        for (pi, p) in self.peers.iter().enumerate() {
            for a in &p.addrs {
                self.by_addr.insert(*a, pi);
            }
            self.by_key.insert(p.public, pi);
            for s in [&p.current, &p.previous, &p.next].into_iter().flatten() {
                self.by_index.insert(s.local_index, pi);
            }
            if let Some((pend, _)) = &p.pending {
                self.by_index.insert(pend.local_index(), pi);
            }
        }
    }

    /// Destruye todas las sesiones y estado de handshake (lease caducado).
    fn deny_all(&mut self) -> bool {
        let mut had = false;
        for p in &mut self.peers {
            had |= p.current.is_some()
                || p.previous.is_some()
                || p.next.is_some()
                || p.pending.is_some();
            p.current = None;
            p.previous = None;
            p.next = None;
            p.pending = None;
            p.pending_dg = None;
            p.probe = None;
            p.cookies.clear();
            p.init_routes.clear();
            p.queued = None;
            p.last_attempt = None;
            p.kprobe = None;
        }
        self.by_index.clear();
        had
    }

    fn fresh_index(&self) -> u32 {
        loop {
            let i = crypto::random_u32();
            if i != 0 && !self.by_index.contains_key(&i) {
                return i;
            }
        }
    }

    /// Un paquete rechazado por el backend se descarta; los fallos del dispositivo se propagan.
    pub fn on_tun_error(&mut self, error: std::io::Error) -> std::io::Result<Vec<Out>> {
        match error.kind() {
            std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput => {
                self.counters.inc("tx_malformed");
                Ok(Vec::new())
            }
            _ => Err(error),
        }
    }

    /// Paquete IP leído de la TUN.
    pub fn on_tun(&mut self, pkt: &[u8], now: Instant, unix: u64) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.lease_active(unix) {
            self.counters.inc("denied_no_lease");
            return out;
        }
        let Some((src, dst, total)) = parse_ip(pkt) else {
            self.counters.inc("tx_malformed");
            return out;
        };
        if !self.own.contains(&src) && !self.advertised.iter().any(|p| prefix_contains(p, &src)) {
            self.counters.inc("tx_bad_source");
            return out;
        }
        let destination = self.by_addr.get(&dst).copied().or_else(|| {
            self.peers
                .iter()
                .enumerate()
                .flat_map(|(pi, peer)| peer.routes.iter().map(move |p| (pi, p)))
                .filter(|(_, p)| prefix_contains(p, &dst))
                .max_by_key(|(_, p)| p.len)
                .map(|(pi, _)| pi)
        });
        let Some(pi) = destination else {
            self.counters.inc("tx_no_route");
            return out;
        };
        let pkt = &pkt[..total];
        if !self
            .policy
            .as_ref()
            .is_some_and(|p| classify(pkt).is_some_and(|f| p.allows(&f)))
        {
            self.counters.inc("tx_acl_denied");
            return out;
        }
        let peer = &mut self.peers[pi];
        peer.last_data = Some(now);
        peer.speculative = false;
        if peer.usable_current(now)
            && let Some(k) = peer.send_path()
            && let Some(s) = peer.current.as_mut()
        {
            match s.encrypt(pkt, now) {
                Ok(dg) => {
                    peer.tx_bytes += pkt.len() as u64;
                    peer.note_data_tx(now);
                    peer.stat[k.idx()].last_tx = Some(now);
                    if let Some(o) = peer.out(k, dg) {
                        out.push(o);
                    }
                    return out;
                }
                Err(crypto::Error::NotConfirmed) => {}
                Err(_) => self.counters.inc("tx_encrypt_failed"),
            }
        }
        // Sin sesión utilizable: se guarda el último paquete y se inicia handshake.
        let peer = &mut self.peers[pi];
        peer.queued = Some((pkt.to_vec(), now));
        peer.rendezvous_wanted = peer.endpoint.is_none();
        self.maybe_initiate(pi, now, unix, &mut out);
        out
    }

    /// Destinos directos de un handshake o sondeo: la ruta confirmada o, sin ella, las pistas.
    fn targets(peer: &Peer) -> Vec<SocketAddr> {
        if let Some(ep) = peer.endpoint {
            return vec![ep];
        }
        let mut v = peer.cfg_endpoints.clone();
        for c in &peer.candidates {
            if !v.contains(c) {
                v.push(*c);
            }
        }
        v
    }

    /// Primer camino de relay listo (UDP antes que TLS).
    fn ready_relay(peer: &Peer) -> Option<PathKind> {
        [PathKind::RelayUdp, PathKind::RelayTls]
            .into_iter()
            .find(|k| peer.sendable(*k))
    }

    fn maybe_initiate(&mut self, pi: usize, now: Instant, unix: u64, out: &mut Vec<Out>) {
        let index = self.fresh_index();
        let peer = &mut self.peers[pi];
        if peer.queued.is_some() && peer.hold_until.is_some_and(|h| now < h) {
            peer.relay_wanted = Self::ready_relay(peer).is_none();
        }
        if peer.pending.is_some()
            || peer
                .last_attempt
                .is_some_and(|t| now.duration_since(t) < HANDSHAKE_RETRY)
            || (peer.endpoint.is_none()
                && peer.hold_until.is_some_and(|h| now < h)
                && Self::ready_relay(peer).is_none())
        {
            return;
        }
        // Con ruta directa activa y confirmada solo se usa esa; si no, también el mejor relay listo.
        let direct_only = peer.endpoint.is_some() && peer.active == PathKind::Direct;
        let targets = Self::targets(peer);
        let relay = if direct_only {
            None
        } else {
            Self::ready_relay(peer)
        };
        if targets.is_empty() && relay.is_none() {
            // Sin pistas: solo el coordinator puede aportar candidatos.
            peer.rendezvous_wanted = true;
            return;
        }
        let Ok((pending, msg)) = crypto::initiate(&self.keys, &peer.public, &self.net, index, unix)
        else {
            self.counters.inc("tx_init_failed");
            return;
        };
        let Ok(dg) = cookie::encode_init(index, &msg, &peer.public, None) else {
            return;
        };
        let probing = peer.endpoint.is_none();
        peer.pending = Some((pending, now));
        peer.pending_dg = Some(dg);
        peer.init_routes.clear();
        peer.probe = probing.then(|| Probe {
            started: now,
            next_at: next_probe(now, (self.probe_random)()),
            rounds: 1,
        });
        peer.last_attempt = Some(now);
        if probing {
            peer.rendezvous_wanted = true;
        }
        self.by_index.insert(index, pi);
        self.counters.inc("tx_init");
        for t in targets {
            if let Some(o) = peer.send_init(Via::Direct(t), &self.net, &self.device, now, false) {
                out.push(o);
            }
        }
        if let Some(k) = relay
            && let Some(id) = peer.stat[k.idx()].relay_id
            && let Some(kind) = k.relay()
            && let Some(o) =
                peer.send_init(Via::Relay(kind, id), &self.net, &self.device, now, false)
        {
            out.push(o);
        }
    }

    /// Datagrama UDP recibido por el socket de datos.
    pub fn on_udp(&mut self, from: SocketAddr, dg: &[u8], now: Instant, unix: u64) -> Vec<Out> {
        self.on_datagram(Via::Direct(from), None, dg, now, unix)
    }

    /// Datagrama de Atenea recibido de `peer` a través de su asignación de relay.
    pub fn on_relay_rx(
        &mut self,
        peer: &DeviceId,
        relay_id: [u8; 16],
        kind: RelayKind,
        dg: &[u8],
        now: Instant,
        unix: u64,
    ) -> Vec<Out> {
        self.on_datagram(Via::Relay(kind, relay_id), Some(peer), dg, now, unix)
    }

    fn on_datagram(
        &mut self,
        via: Via,
        hint: Option<&DeviceId>,
        dg: &[u8],
        now: Instant,
        unix: u64,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.lease_active(unix) {
            self.counters.inc("denied_no_lease");
            return out;
        }
        match proto::parse(dg) {
            Err(error) => {
                self.counters.inc(if error == ParseError::TooLarge {
                    "rx_oversize"
                } else {
                    "rx_malformed"
                });
                if dg.starts_with(&[proto::VERSION, proto::TYPE_COOKIE]) {
                    self.counters.inc("rx_cookie_reply_invalid");
                }
            }
            Ok(Packet::Init {
                sender_index,
                noise,
                ..
            }) => {
                if !cookie::verify_mac1(dg, &self.keys.public) {
                    self.counters.inc("rx_init_mac1");
                    return out;
                }
                let source = match (via, hint) {
                    (Via::Direct(addr), _) => Source::direct(addr).ok(),
                    (Via::Relay(_, id), Some(peer)) if self.knows_peer(peer) => {
                        Some(Source::relay(&id, &self.net, peer, &self.device))
                    }
                    _ => None,
                };
                let Some(source) = source else { return out };
                let Some(secrets) = self.cookie_secrets.as_mut() else {
                    self.counters.inc("cookie_rng_failed");
                    return out;
                };
                if secrets.rotate(now).is_err() {
                    self.counters.inc("cookie_rng_failed");
                    return out;
                }
                match cookie::pre_dh(
                    dg,
                    &self.keys.public,
                    &source,
                    secrets,
                    &mut self.cookie_load,
                    now,
                ) {
                    PreDh::Drop => {}
                    PreDh::Challenge => {
                        self.counters.inc("init_challenged");
                        let quota_source = match via {
                            Via::Direct(addr) => {
                                Source::direct(SocketAddr::new(origin_key(addr.ip()), 0))
                                    .unwrap_or(source)
                            }
                            _ => source,
                        };
                        if self.cookie_reply_allow(via, hint, quota_source, now) {
                            let Some(secrets) = self.cookie_secrets.as_ref() else {
                                return out;
                            };
                            let Some(mac1) = dg[114..].first_chunk() else {
                                return out;
                            };
                            match cookie::seal_reply(
                                sender_index,
                                &self.keys.public,
                                mac1,
                                &secrets.cookie(&source),
                            ) {
                                Ok(reply) => match (via, hint) {
                                    (Via::Direct(addr), _) => {
                                        self.counters.inc("tx_cookie_reply");
                                        out.push(Out::Udp(addr, reply.to_vec()))
                                    }
                                    (Via::Relay(kind, relay_id), Some(peer)) => {
                                        self.counters.inc("tx_cookie_reply");
                                        out.push(Out::Relay {
                                            peer: *peer,
                                            relay_id,
                                            kind,
                                            dg: reply.to_vec(),
                                        })
                                    }
                                    _ => {}
                                },
                                Err(_) => self.counters.inc("cookie_rng_failed"),
                            }
                        } else {
                            self.counters.inc("cookie_reply_ratelimited");
                        }
                    }
                    PreDh::Proceed => {
                        if dg[proto::INIT_MAC2_OFFSET..].iter().any(|b| *b != 0)
                            && self
                                .cookie_secrets
                                .as_ref()
                                .is_some_and(|secrets| secrets.verify_mac2(dg, &source))
                        {
                            self.counters.inc("mac2_accepted");
                        }
                        self.on_init(via, hint, sender_index, noise, now, unix, &mut out)
                    }
                }
            }
            Ok(Packet::CookieReply { receiver_index, .. }) => {
                let accepted = self.on_cookie(via, hint, receiver_index, dg, now, &mut out);
                self.counters.inc(if accepted {
                    "rx_cookie_reply"
                } else {
                    "rx_cookie_reply_invalid"
                });
            }
            Ok(Packet::Resp {
                sender_index,
                receiver_index,
                noise,
            }) => self.on_resp(
                via,
                hint,
                sender_index,
                receiver_index,
                noise,
                now,
                &mut out,
            ),
            Ok(Packet::Data {
                receiver_index,
                counter,
                ciphertext,
            }) => self.on_data(
                via,
                hint,
                receiver_index,
                counter,
                ciphertext,
                now,
                &mut out,
            ),
        }
        out
    }

    fn on_cookie(
        &mut self,
        via: Via,
        hint: Option<&DeviceId>,
        receiver_index: u32,
        dg: &[u8],
        now: Instant,
        out: &mut Vec<Out>,
    ) -> bool {
        let Some(&pi) = self.by_index.get(&receiver_index) else {
            return false;
        };
        let peer = &mut self.peers[pi];
        if hint.is_some_and(|h| *h != peer.device_id) {
            return false;
        }
        let Some((pending, started)) = peer.pending.as_ref() else {
            return false;
        };
        if pending.local_index() != receiver_index
            || now.saturating_duration_since(*started) >= PROBE_WINDOW
        {
            return false;
        }
        match via {
            Via::Direct(addr) if !Self::targets(peer).contains(&addr) => return false,
            Via::Relay(kind, id) if peer.stat[PathKind::of(kind).idx()].relay_id != Some(id) => {
                return false;
            }
            _ => {}
        }
        let Some(source) = peer.init_source(via, &self.net, &self.device) else {
            return false;
        };
        if !peer.init_routes.get(&via).is_some_and(|r| r.sends > 0) {
            return false;
        }
        let Some(init) = &peer.pending_dg else {
            return false;
        };
        let Some(mac1) = init[114..].first_chunk() else {
            return false;
        };
        let Ok(value) = cookie::open_reply(dg, receiver_index, &peer.public, mac1) else {
            return false;
        };
        peer.cookies
            .insert(source, CachedCookie::new(peer.public, source, value, now));
        if let Some(o) = peer.send_init(via, &self.net, &self.device, now, true) {
            out.push(o);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn on_init(
        &mut self,
        via: Via,
        hint: Option<&DeviceId>,
        sender_index: u32,
        noise: &[u8],
        now: Instant,
        unix: u64,
        out: &mut Vec<Out>,
    ) {
        let known = match (via, hint) {
            (Via::Relay(_, _), Some(h)) => self.peers.iter().position(|p| p.device_id == *h),
            (Via::Direct(from), _) => self.peers.iter().position(|p| p.knows_ip(from.ip())),
            _ => None,
        };
        let allowed = match (known, via) {
            (Some(pi), _) => self.peers[pi].init_limiter.allow(now),
            (None, Via::Direct(from)) => {
                self.origin_allow(origin_key(from.ip()), now) && self.limiter.allow(now)
            }
            (None, _) => self.limiter.allow(now),
        };
        if !allowed {
            self.counters.inc("rx_init_ratelimited");
            return;
        }
        let Ok(inc) = crypto::read_init(&self.keys, &self.net, noise, sender_index) else {
            self.counters.inc("rx_init_invalid");
            return;
        };
        // Autorización antes de asignar recursos; sin respuesta para desconocidos (ADR-001).
        let Some(&pi) = self.by_key.get(&inc.remote_static) else {
            self.counters.inc("rx_init_unknown_peer");
            return;
        };
        if hint.is_some_and(|h| *h != self.peers[pi].device_id) {
            self.counters.inc("rx_relay_peer_mismatch");
            return;
        }
        if inc.timestamp < self.init_floor {
            self.counters.inc("rx_init_stale");
            return;
        }
        let index = self.fresh_index();
        let peer = &mut self.peers[pi];
        if crypto::check_timestamp(inc.timestamp, unix, peer.last_init_ts).is_err() {
            // Retransmisión idéntica del último mensaje 1 aceptado (sondeo por varios candidatos o
            // respuesta perdida por un NAT): se repite la respuesta guardada sin crear sesión ni
            // tocar el endpoint. Una repetición ajena solo recibe una respuesta más corta que la petición.
            if let Some((n, r)) = &peer.last_init_cache
                && n.as_slice() == noise
            {
                out.push(peer.reply(via, r.clone()));
                self.counters.inc("rx_init_retransmit");
            } else {
                self.counters.inc("rx_init_stale");
            }
            return;
        }
        // Iniciación simultánea: gana como iniciador la clave pública menor.
        if peer.pending.is_some() && self.keys.public < peer.public {
            self.counters.inc("rx_init_tiebreak");
            return;
        }
        let (remote_index, ts) = (inc.remote_index, inc.timestamp);
        let Ok((session, msg2)) = inc.accept(index, now) else {
            self.counters.inc("rx_init_invalid");
            return;
        };
        let Ok(resp) = proto::encode_resp(index, remote_index, &msg2) else {
            return;
        };
        peer.pending = None;
        peer.pending_dg = None;
        peer.probe = None;
        peer.next = Some(session);
        peer.last_init_ts = Some(ts);
        peer.last_init_cache = Some((noise.to_vec(), resp.clone()));
        // El endpoint NO cambia aquí: solo un paquete autenticado de la sesión lo confirma.
        self.by_index.insert(index, pi);
        self.counters.inc("rx_init");
        out.push(peer.reply(via, resp));
    }

    #[allow(clippy::too_many_arguments)]
    fn on_resp(
        &mut self,
        via: Via,
        hint: Option<&DeviceId>,
        sender_index: u32,
        receiver_index: u32,
        noise: &[u8],
        now: Instant,
        out: &mut Vec<Out>,
    ) {
        let Some(&pi) = self.by_index.get(&receiver_index) else {
            self.counters.inc("rx_resp_unknown");
            return;
        };
        let peer = &mut self.peers[pi];
        if hint.is_some_and(|h| *h != peer.device_id) {
            self.counters.inc("rx_relay_peer_mismatch");
            return;
        }
        let Some((pending, _)) = peer.pending.as_mut() else {
            self.counters.inc("rx_resp_unknown");
            return;
        };
        if pending.local_index() != receiver_index {
            self.counters.inc("rx_resp_unknown");
            return;
        }
        // Solo un mensaje 2 autenticado consume el handshake pendiente.
        let Ok(session) = pending.finish(noise, sender_index, now) else {
            self.counters.inc("rx_resp_invalid");
            return;
        };
        peer.pending = None;
        peer.previous = peer.current.take();
        peer.current = Some(session);
        // Camino confirmado: la respuesta solo puede producirla el par (Noise IK autenticado).
        let kind = via.kind();
        if let Via::Direct(from) = via
            && !self
                .tunnel_only
                .iter()
                .any(|t| prefix_contains(t, &from.ip()))
        {
            peer.endpoint = Some(from);
        }
        peer.note_rx(kind, now);
        if !peer.healthy(peer.active, now) && peer.leave_active_for(kind, now) {
            peer.set_active(kind);
        }
        peer.last_handshake = Some(now);
        peer.pending_dg = None;
        peer.probe = None;
        if kind == PathKind::Direct {
            peer.probe_failures = 0;
            peer.hold_until = None;
            peer.rendezvous_wanted = false;
        }
        self.counters.inc("handshakes_initiator");
        // Keepalive inmediato: confirma la sesión en el respondedor.
        if let Some(s) = peer.current.as_mut()
            && let Ok(dg) = s.encrypt(&[], now)
        {
            peer.stat[kind.idx()].last_tx = Some(now);
            out.push(peer.reply(via, dg));
        }
        if let Some((pkt, at)) = peer.queued.take()
            && now.duration_since(at) < QUEUE_TTL
            && let Some(s) = peer.current.as_mut()
            && let Ok(dg) = s.encrypt(&pkt, now)
        {
            peer.tx_bytes += pkt.len() as u64;
            peer.note_data_tx(now);
            out.push(peer.reply(via, dg));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_data(
        &mut self,
        via: Via,
        hint: Option<&DeviceId>,
        receiver_index: u32,
        counter: u64,
        ct: &[u8],
        now: Instant,
        out: &mut Vec<Out>,
    ) {
        let Some(&pi) = self.by_index.get(&receiver_index) else {
            self.counters.inc("rx_unknown_index");
            return;
        };
        let peer = &mut self.peers[pi];
        if hint.is_some_and(|h| *h != peer.device_id) {
            self.counters.inc("rx_relay_peer_mismatch");
            return;
        }
        let Some(slot) = peer.slot_of(receiver_index) else {
            self.counters.inc("rx_unknown_index");
            return;
        };
        let Some(session) = peer.session(slot) else {
            self.counters.inc("rx_unknown_index");
            return;
        };
        let res = session.decrypt(counter, ct, now);
        let plain = match res {
            Ok(p) => p,
            Err(e) => {
                self.counters.inc(match e {
                    crypto::Error::Replay => "rx_replay",
                    crypto::Error::AuthFailed => "rx_auth_fail",
                    crypto::Error::Expired => "rx_expired",
                    crypto::Error::TooLarge => "rx_oversize",
                    _ => "rx_other",
                });
                return;
            }
        };
        // Primer paquete válido de una sesión de respondedor: se promueve.
        if slot == Slot::Next {
            peer.previous = peer.current.take();
            peer.current = peer.next.take();
            peer.last_handshake = Some(now);
            self.counters.inc("handshakes_responder");
        }
        // Paquete AUTENTICADO por este camino: lo marca sano. El endpoint directo solo cambia aquí (ADR-003).
        let kind = via.kind();
        if let Via::Direct(from) = via
            && peer.endpoint != Some(from)
            && !self
                .tunnel_only
                .iter()
                .any(|t| prefix_contains(t, &from.ip()))
        {
            peer.endpoint = Some(from);
            self.counters.inc("endpoint_updates");
        }
        peer.note_rx(kind, now);
        if !peer.healthy(peer.active, now) && peer.leave_active_for(kind, now) {
            peer.set_active(kind);
        }
        if kind == PathKind::Direct {
            peer.kprobe = None;
            peer.probe_failures = 0;
            peer.hold_until = None;
            peer.rendezvous_wanted = false;
        }
        peer.last_data = Some(now);
        // Con sesión confirmada, un paquete en cola esperando ya puede salir.
        if peer.queued.is_some()
            && let Some(k) = peer.send_path()
            && let Some(s) = peer.current.as_mut()
            && s.is_confirmed()
            && let Some((q, at)) = peer.queued.take()
            && now.duration_since(at) < QUEUE_TTL
            && let Ok(dg) = s.encrypt(&q, now)
        {
            peer.tx_bytes += q.len() as u64;
            peer.note_data_tx(now);
            peer.stat[k.idx()].last_tx = Some(now);
            if let Some(o) = peer.out(k, dg) {
                out.push(o);
            }
        }
        if plain.is_empty() {
            self.counters.inc("rx_keepalive");
            return;
        }
        let Some((src, dst, total)) = parse_ip(&plain) else {
            self.counters.inc("rx_bad_packet");
            return;
        };
        if !peer.addrs.contains(&src) && !peer.routes.iter().any(|p| prefix_contains(p, &src)) {
            self.counters.inc("rx_bad_source");
            return;
        }
        if !self.own.contains(&dst) && !self.advertised.iter().any(|p| prefix_contains(p, &dst)) {
            self.counters.inc("rx_bad_destination");
            return;
        }
        if !self
            .policy
            .as_ref()
            .is_some_and(|p| classify(&plain[..total]).is_some_and(|f| p.allows(&f)))
        {
            self.counters.inc("rx_acl_denied");
            return;
        }
        peer.rx_bytes += total as u64;
        let mut pkt = plain;
        pkt.truncate(total);
        out.push(Out::Tun(pkt));
    }

    /// Temporizador (~250 ms): caducidad, sondeo, keepalive, conmutación de caminos, reintentos y rekey.
    pub fn on_tick(&mut self, now: Instant, unix: u64) -> Vec<Out> {
        let mut out = Vec::new();
        if let Some((_, na)) = self.lease {
            self.clock_high = self.clock_high.max(unix.min(na));
        }
        if !self.lease_active(unix) {
            // Lease caducado: fail-closed, sin sesiones hasta recibir una configuración vigente.
            if self.deny_all() {
                self.counters.inc("lease_expired");
            }
            return out;
        }
        if !self.warmed && !self.peers.is_empty() {
            self.warmed = true;
            self.warm_up(now, unix, &mut out);
        }
        for pi in 0..self.peers.len() {
            let peer = &mut self.peers[pi];
            for slot in [&mut peer.current, &mut peer.previous, &mut peer.next] {
                if slot.as_ref().is_some_and(|s| s.is_expired(now)) {
                    *slot = None;
                }
            }
            let mut active = peer
                .last_data
                .is_some_and(|t| now.duration_since(t) < ACTIVE_WINDOW);
            // Sondeo: el MISMO mensaje 1 por directo y relay; el primer envío UDP puede perderse.
            if let Some(at) = peer.pending.as_ref().map(|(_, at)| *at) {
                let relay = Self::ready_relay(peer).and_then(PathKind::relay);
                let probe_over = peer.probe.as_ref().is_some_and(|p| {
                    now.duration_since(p.started) >= PROBE_WINDOW || p.rounds >= PROBE_MAX_ROUNDS
                });
                if probe_over {
                    peer.pending = None;
                    peer.pending_dg = None;
                    peer.probe = None;
                    if std::mem::take(&mut peer.speculative) {
                        // Sondeo de arranque (ADR-032): ni fallo ni retroceso; el par vuelve a reposo.
                        peer.last_data = None;
                        active = false;
                        self.counters.inc("warm_probe_failed");
                    } else {
                        peer.probe_failures += 1;
                        peer.hold_until = Some(now + backoff(peer.probe_failures));
                        self.counters.inc("probe_failed");
                    }
                } else if let Some(p) = peer.probe.as_mut() {
                    let due = now >= p.next_at;
                    let needs_relay = now.duration_since(p.started) >= RELAY_AFTER_PROBE;
                    if due {
                        p.rounds += 1;
                        p.next_at = next_probe(now, (self.probe_random)());
                        let targets = Self::targets(peer);
                        for t in &targets {
                            if let Some(o) =
                                peer.send_init(Via::Direct(*t), &self.net, &self.device, now, false)
                            {
                                out.push(o);
                            }
                        }
                        if let Some(kind) = relay
                            && let Some(id) = peer.stat[PathKind::of(kind).idx()].relay_id
                            && let Some(o) = peer.send_init(
                                Via::Relay(kind, id),
                                &self.net,
                                &self.device,
                                now,
                                false,
                            )
                        {
                            out.push(o);
                        }
                        self.counters.inc("tx_probe");
                    }
                    if needs_relay && Self::ready_relay(peer).is_none() {
                        peer.relay_wanted = true;
                    }
                } else if now.duration_since(at) >= HANDSHAKE_RETRY {
                    peer.pending = None;
                    peer.pending_dg = None;
                }
            }
            // Con la sesión establecida y sin directo confirmado: keepalives cifrados a los candidatos.
            let session_ok = peer
                .current
                .as_ref()
                .is_some_and(|s| s.is_confirmed() && !s.is_expired(now));
            if session_ok {
                peer.speculative = false;
            }
            if session_ok && peer.endpoint.is_none() && peer.pending.is_none() {
                let targets = Self::targets(peer);
                if peer.kprobe.is_none()
                    && !targets.is_empty()
                    && peer.hold_until.is_none_or(|h| now >= h)
                    && peer.established_paths() > 0
                {
                    peer.kprobe = Some(Probe {
                        started: now,
                        next_at: now,
                        rounds: 0,
                    });
                }
                let mut finished = false;
                if let Some(kp) = peer.kprobe.as_mut() {
                    if now.duration_since(kp.started) >= PROBE_WINDOW
                        || kp.rounds >= PROBE_MAX_ROUNDS
                    {
                        finished = true;
                    } else if now >= kp.next_at
                        && let Some(s) = peer.current.as_mut()
                        && let Ok(dg) = s.encrypt(&[], now)
                    {
                        for t in &targets {
                            out.push(Out::Udp(*t, dg.clone()));
                        }
                        kp.rounds += 1;
                        kp.next_at = next_probe(now, (self.probe_random)());
                        self.counters.inc("tx_probe_ka");
                    }
                }
                if finished {
                    peer.kprobe = None;
                    peer.probe_failures += 1;
                    peer.hold_until = Some(now + backoff(peer.probe_failures));
                    self.counters.inc("probe_failed");
                }
            } else {
                peer.kprobe = None;
            }
            if peer
                .queued
                .as_ref()
                .is_some_and(|(_, at)| now.duration_since(*at) >= QUEUE_TTL)
            {
                peer.queued = None;
            }
            // Keepalive por cada camino establecido: rápido si hay alternativa, lento si es el único.
            if session_ok {
                let interval = if peer.established_paths() >= 2 {
                    FAST_KEEPALIVE
                } else {
                    KEEPALIVE_INTERVAL
                };
                for k in PATHS {
                    if peer.sendable(k)
                        && peer.stat[k.idx()]
                            .last_tx
                            .is_none_or(|t| now.duration_since(t) >= interval)
                        && let Some(s) = peer.current.as_mut()
                        && let Ok(dg) = s.encrypt(&[], now)
                        && let Some(o) = peer.out(k, dg)
                    {
                        peer.stat[k.idx()].last_tx = Some(now);
                        out.push(o);
                    }
                }
            }
            // Ruta directa perdida: nada autenticado del par por ella durante demasiado tiempo.
            if peer.endpoint.is_some()
                && peer.stat[0]
                    .last_rx
                    .is_some_and(|t| now.duration_since(t) >= PATH_DEAD_AFTER)
            {
                peer.endpoint = None;
                peer.stat[0].last_rx = None;
                peer.stat[0].healthy_since = None;
                self.counters.inc("path_lost");
                if active {
                    peer.rendezvous_wanted = true;
                }
            }
            // Conmutación de caminos (docs/protocol/relay-v2.md §7).
            // Los datos enviados ya tienen respuesta por el camino activo: nada pendiente.
            peer.clear_answered_data();
            let healthy = PATHS.map(|k| peer.healthy(k, now));
            for k in PATHS {
                if !healthy[k.idx()] {
                    peer.stat[k.idx()].healthy_since = None;
                }
            }
            if !healthy[peer.active.idx()] {
                // Conmutación a peor: inmediata si otro camino está sano, salvo que sea solo inactividad (`leave_active_for`).
                if let Some(best) = PATHS.into_iter().find(|k| healthy[k.idx()])
                    && peer.leave_active_for(best, now)
                {
                    peer.set_active(best);
                    self.counters.inc("path_switches");
                }
            } else if let Some(better) = PATHS.into_iter().find(|k| {
                k.idx() < peer.active.idx()
                    && healthy[k.idx()]
                    && peer.stat[k.idx()]
                        .healthy_since
                        .is_some_and(|t| now.duration_since(t) >= UPGRADE_HOLD)
            }) {
                // Conmutación a mejor: solo tras estar sano de forma continua (histéresis).
                peer.set_active(better);
                self.counters.inc("path_switches");
            }
            // Sospecha: se envió tráfico por el camino activo y no llegó nada autenticado.
            if session_ok
                && Self::ready_relay(peer).is_none()
                && let Some(tx) = peer.last_data_tx
                && now.duration_since(tx) < SUSPECT_AFTER * 2
                && peer
                    .last_rx_any()
                    .is_none_or(|rx| tx > rx && now.duration_since(rx) >= SUSPECT_AFTER)
            {
                peer.relay_wanted = true;
            }
            let stale = peer.current.as_ref().is_none_or(|s| s.should_rekey(now));
            let need = peer.queued.is_some() || (active && stale);
            if need {
                self.maybe_initiate(pi, now, unix, &mut out);
            }
        }
        self.reindex();
        out
    }

    /// Pares que necesitan un rendezvous con el coordinator ahora (sin ruta confirmada, con tráfico
    /// pendiente o ruta perdida), respetando el intervalo mínimo; con cola no espera al sondeo.
    /// Como mucho `max`: los demás siguen pendientes y salen en un tick posterior, cuando haya hueco.
    pub fn take_rendezvous(&mut self, now: Instant, max: usize) -> Vec<DeviceId> {
        let mut v = Vec::new();
        for p in &mut self.peers {
            if v.len() < max
                && p.rendezvous_wanted
                && p.endpoint.is_none()
                && p.next_rendezvous.is_none_or(|t| now >= t)
                && (p.queued.is_some() || p.hold_until.is_none_or(|t| now >= t))
            {
                v.push(p.device_id);
                p.next_rendezvous = Some(now + RENDEZVOUS_MIN_INTERVAL);
                p.rendezvous_wanted = false;
            }
        }
        v
    }

    /// Pares que necesitan un relay ahora (el directo no llega y no hay relay listo).
    pub fn take_relay_requests(&mut self, now: Instant) -> Vec<DeviceId> {
        let mut v = Vec::new();
        for p in &mut self.peers {
            if p.relay_wanted
                && Self::ready_relay(p).is_none()
                && p.next_relay_request.is_none_or(|t| now >= t)
            {
                v.push(p.device_id);
                p.next_relay_request = Some(now + RELAY_REQUEST_INTERVAL);
                self.counters.inc("relay_requests");
            }
            p.relay_wanted = false;
        }
        v
    }

    /// Pares cuyo relay ya no hace falta (directo sano y estable): el llamador cierra la asignación.
    pub fn take_relay_releases(&mut self, now: Instant) -> Vec<DeviceId> {
        let mut v = Vec::new();
        for p in &mut self.peers {
            if p.active == PathKind::Direct
                && p.healthy(PathKind::Direct, now)
                && p.stat[0]
                    .healthy_since
                    .is_some_and(|t| now.duration_since(t) >= RELEASE_AFTER_DIRECT)
                && (p.stat[1].ready || p.stat[2].ready)
            {
                for k in [PathKind::RelayUdp, PathKind::RelayTls] {
                    p.stat[k.idx()] = PathStat::default();
                }
                v.push(p.device_id);
                self.counters.inc("relay_released");
            }
        }
        v
    }

    /// El equipo cambió de red o despertó de una suspensión (ADR-030): lo que se sabía de los caminos ya no vale y las
    /// esperas acumuladas solo retrasarían la recuperación. Equivale a que se cumpla de golpe `PATH_DEAD_AFTER` en todos
    /// los pares, con el retroceso de sondeo a cero. Con `slept` (despertar) y una suspensión larga también se descartan
    /// las sesiones: el reloj monótono no avanzó durante el sueño, pero el par las dio por caducadas. Devuelve los pares
    /// con relay listo: sus asignaciones salen de la red anterior y el llamador las cierra.
    pub fn on_network_change(&mut self, now: Instant, slept: Option<Duration>) -> Vec<DeviceId> {
        let drop_sessions = slept.is_some_and(|s| s >= SESSION_RESET_AFTER_SLEEP);
        let mut relays = Vec::new();
        for p in &mut self.peers {
            let active = p
                .last_data
                .is_some_and(|t| now.duration_since(t) < ACTIVE_WINDOW);
            if p.endpoint.take().is_some() {
                self.counters.inc("path_lost");
            }
            p.stat[PathKind::Direct.idx()].last_rx = None;
            p.stat[PathKind::Direct.idx()].healthy_since = None;
            if p.stat[PathKind::RelayUdp.idx()].ready || p.stat[PathKind::RelayTls.idx()].ready {
                for k in [PathKind::RelayUdp, PathKind::RelayTls] {
                    p.stat[k.idx()] = PathStat::default();
                }
                relays.push(p.device_id);
            }
            if !p.sendable(p.active) {
                p.active = PATHS
                    .into_iter()
                    .find(|x| p.sendable(*x))
                    .unwrap_or(PathKind::Direct);
            }
            p.pending = None;
            p.pending_dg = None;
            p.probe = None;
            p.kprobe = None;
            p.probe_failures = 0;
            p.hold_until = None;
            p.hint_lift_at = None;
            p.next_rendezvous = None;
            p.next_relay_request = None;
            p.last_attempt = None;
            // Solo los pares con tráfico reciente piden pistas y relay ya; los demás lo harán con su primer paquete.
            p.rendezvous_wanted = active;
            p.relay_wanted = active;
            if drop_sessions {
                p.current = None;
                p.previous = None;
                p.next = None;
            }
        }
        self.counters.inc(if slept.is_some() {
            "wake_reset"
        } else {
            "network_reset"
        });
        relays
    }

    /// Calentamiento de arranque (ADR-032): hasta `WARMUP_MAX_PEERS` pares inician la conexión como si
    /// hubieran recibido tráfico ahora, sin esperar a un primer paquete.
    fn warm_up(&mut self, now: Instant, unix: u64, out: &mut Vec<Out>) {
        for pi in 0..self.peers.len().min(WARMUP_MAX_PEERS) {
            let peer = &mut self.peers[pi];
            // Un par con tráfico, handshake en curso o sesión ya tiene su propio intento: el arranque no lo toca.
            let skip = if peer.last_data.is_some() {
                Some("warm_skip_traffic")
            } else if peer.pending.is_some() {
                Some("warm_skip_pending")
            } else if peer.current.is_some() {
                Some("warm_skip_session")
            } else {
                None
            };
            if let Some(reason) = skip {
                self.counters.inc(reason);
                continue;
            }
            peer.last_data = Some(now);
            peer.speculative = true;
            peer.rendezvous_wanted = peer.endpoint.is_none();
            self.counters.inc("warm_up");
            self.maybe_initiate(pi, now, unix, out);
        }
    }

    /// El cliente de relay informa de que la asignación hacia `peer` está lista o caída.
    /// Al estar lista se reenvía el mensaje 1 pendiente y un keepalive por ese camino, para que el
    /// par aprenda el camino.
    pub fn set_relay_ready(
        &mut self,
        peer: &DeviceId,
        relay_id: [u8; 16],
        kind: RelayKind,
        ready: bool,
        now: Instant,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(p) = self.peers.iter_mut().find(|p| &p.device_id == peer) else {
            return out;
        };
        let k = PathKind::of(kind);
        let s = &mut p.stat[k.idx()];
        if !ready && s.relay_id.is_some_and(|id| id != relay_id) {
            return out;
        }
        if s.relay_id.is_some_and(|id| id != relay_id) {
            p.cookies.retain(|source, _| {
                source.as_bytes()[0] != 3 || source.as_bytes()[1..17] == relay_id
            });
        }
        s.relay_id = Some(relay_id);
        let was_ready = std::mem::replace(&mut s.ready, ready);
        if ready && !was_ready {
            s.ready_since = Some(now);
        }
        s.last_rx = None;
        s.healthy_since = None;
        if ready {
            self.counters.inc("relay_ready");
            if let Some(o) = p.send_init(
                Via::Relay(kind, relay_id),
                &self.net,
                &self.device,
                now,
                false,
            ) {
                out.push(o);
            }
            if let Some(s) = p.current.as_mut()
                && s.is_confirmed()
                && let Ok(dg) = s.encrypt(&[], now)
                && let Some(o) = p.out(k, dg)
            {
                p.stat[k.idx()].last_tx = Some(now);
                out.push(o);
            }
        } else {
            self.counters.inc("relay_down");
            if p.active == k {
                p.active = PATHS
                    .into_iter()
                    .find(|x| p.sendable(*x))
                    .unwrap_or(PathKind::Direct);
            }
            // Si aún hace falta, se vuelve a pedir tras el intervalo mínimo.
            if p.last_data
                .is_some_and(|t| now.duration_since(t) < ACTIVE_WINDOW)
            {
                p.relay_wanted = true;
            }
        }
        out
    }

    pub fn set_relay_rtt(&mut self, peer: &DeviceId, relay_id: [u8; 16], kind: RelayKind, ms: u32) {
        if let Some(p) = self.peers.iter_mut().find(|p| {
            &p.device_id == peer && p.stat[PathKind::of(kind).idx()].relay_id == Some(relay_id)
        }) {
            p.stat[PathKind::of(kind).idx()].rtt_ms = Some(ms);
        }
    }

    /// Candidatos de un par entregados por el coordinator: son PISTAS no autenticadas. Se sanean,
    /// se acotan y solo sirven como destino de sondeos; la ruta se confirma con un paquete
    /// autenticado (nunca por el aviso del coordinator).
    pub fn on_peer_candidates(
        &mut self,
        id: &DeviceId,
        cands: Vec<SocketAddr>,
        now: Instant,
        unix: u64,
    ) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.lease_active(unix) {
            return out;
        }
        let Some(pi) = self.peers.iter().position(|p| &p.device_id == id) else {
            self.counters.inc("coord_unknown_peer");
            return out;
        };
        let tunnel_only = &self.tunnel_only;
        let peer = &mut self.peers[pi];
        // Un candidato dentro de la red del túnel o de una subred servida solo es alcanzable POR el túnel:
        // sondearlo sería un bucle (y el coordinator no es de confianza para decidirlo).
        let candidates: Vec<_> = sanitize_candidates(cands, MAX_CANDIDATES)
            .into_iter()
            .filter(|c| !tunnel_only.iter().any(|p| prefix_contains(p, &c.ip())))
            .collect();
        // Una respuesta vacía no invalida pistas anteriores ni levanta el retroceso de sondeo.
        if candidates.is_empty() {
            return out;
        }
        peer.candidates = candidates;
        let targets = Self::targets(peer);
        let direct_sources: Vec<_> = targets
            .iter()
            .filter_map(|a| Source::direct(*a).ok())
            .collect();
        peer.cookies.retain(|source, c| {
            (source.as_bytes()[0] == 3 || direct_sources.contains(source))
                && c.get(&peer.public, source, now).is_some()
        });
        if peer.hold_until.is_some_and(|h| now < h) {
            if peer.hint_lift_at.is_some_and(|t| now < t) {
                // Pistas guardadas: se usarán al acabar el retroceso o con el siguiente aviso.
                self.counters.inc("hint_lift_limited");
                return out;
            }
            peer.hint_lift_at = Some(now + HINT_LIFT_INTERVAL);
        }
        peer.hold_until = None;
        // Una pista del coordinator no está autenticada: no puede tirar un directo confirmado que sigue vivo
        // (ADR-003), aunque lleve unos segundos inactivo entre keepalives.
        if peer.alive(PathKind::Direct, now) {
            return out;
        }
        self.counters.inc("rendezvous_candidates");
        if peer.pending.is_some() {
            if let Some(p) = peer.probe.as_mut() {
                // Nuevas pistas no renuevan la ventana ni el presupuesto del mismo mensaje 1.
                p.next_at = now;
            }
        } else if peer.current.as_ref().is_some_and(|s| s.is_confirmed()) {
            // Sesión ya establecida (p. ej. por relay): se sondea el directo con keepalives cifrados.
            peer.endpoint = None;
            peer.kprobe = Some(Probe {
                started: now,
                next_at: now,
                rounds: 0,
            });
        } else {
            peer.last_attempt = None;
            self.maybe_initiate(pi, now, unix, &mut out);
        }
        out
    }

    /// Información de NAT/candidatos propios para el estado (la calcula el bucle de E/S).
    pub fn set_nat(&mut self, nat: NatStatus) {
        self.nat = Some(nat);
    }

    /// Direcciones del túnel de este dispositivo (para filtrar los servicios detectados).
    pub fn own_addrs(&self) -> &[IpAddr] {
        &self.own
    }

    pub fn set_services(&mut self, services: (Vec<crate::services::Service>, bool)) {
        self.services = services;
    }

    pub fn set_services_publish(&mut self, publish: bool) {
        self.services_publish = publish;
    }

    /// Versiones instaladas en este equipo (ADR-025); `None` hasta la primera detección.
    pub fn set_versions(&mut self, versions: Vec<crate::versions::ComponentVersion>) {
        self.own_versions = Some(versions);
    }

    pub fn set_metadata(&mut self, hostname: Option<String>, peers: crate::sync::PeerMetadata) {
        self.hostname = hostname;
        self.names = peers.names;
        self.roles = peers.roles;
        self.peer_services = peers.services;
        self.peer_versions = peers.versions;
    }

    pub fn status(&self, now: Instant, unix: u64) -> Status {
        Status {
            public_key: crypto::hex::encode(&self.keys.public),
            addrs: self.own.iter().map(|a| a.to_string()).collect(),
            hostname: self.hostname.clone(),
            counters: self.counters.0.clone(),
            config: ConfigStatus {
                version: self.config_version,
                valid_until_unix: self.lease.map(|(_, na)| na),
                lease_active: self.lease_active(unix),
                last_error: self.last_config_error,
                last_error_detail: self.last_config_error_detail.clone(),
            },
            nat: self.nat.clone(),
            services: self.services.0.clone(),
            services_truncated: self.services.1,
            services_publish: self.services_publish,
            versions: self.own_versions.clone(),
            peers: self
                .peers
                .iter()
                .map(|p| PeerStatus {
                    device_id: p.device_id,
                    public_key: crypto::hex::encode(&p.public),
                    addrs: p.addrs.iter().map(|a| a.to_string()).collect(),
                    name: self.names.get(&p.device_id).cloned(),
                    services: self
                        .peer_services
                        .get(&p.device_id)
                        .cloned()
                        .unwrap_or_default(),
                    role: self.roles.get(&p.device_id).copied(),
                    versions: self
                        .peer_versions
                        .get(&p.device_id)
                        .map(|v| v.list.clone())
                        .unwrap_or_default(),
                    versions_at: self.peer_versions.get(&p.device_id).map(|v| v.at.clone()),
                    endpoint: p.endpoint.map(|e| e.to_string()),
                    session: p
                        .current
                        .as_ref()
                        .map(|s| format!("activa {}s", s.age(now).as_secs())),
                    last_handshake_secs_ago: p
                        .last_handshake
                        .map(|t| now.duration_since(t).as_secs()),
                    tx_bytes: p.tx_bytes,
                    rx_bytes: p.rx_bytes,
                    path: p.path_name(now),
                    candidates: p.candidates.len() + p.cfg_endpoints.len(),
                    last_rx_secs: p.last_rx_any().map(|t| now.duration_since(t).as_secs()),
                    probe: ProbeStatus {
                        failures: p.probe_failures,
                        hold_secs: p
                            .hold_until
                            .filter(|until| *until > now)
                            .map(|until| until.duration_since(now).as_secs()),
                        relay_wanted: p.relay_wanted,
                    },
                    paths: PATHS
                        .into_iter()
                        .map(|k| PathStatus {
                            kind: k.name(),
                            ready: p.sendable(k),
                            healthy: p.healthy(k, now),
                            last_rx_secs: p.stat[k.idx()]
                                .last_rx
                                .map(|t| now.duration_since(t).as_secs()),
                            rtt_ms: p.stat[k.idx()].rtt_ms,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::{build_ipv4, build_ipv6};
    use std::net::{Ipv4Addr, Ipv6Addr};

    const A_EP: &str = "192.0.2.1:51820";
    const B_EP: &str = "192.0.2.2:51820";

    #[test]
    fn malformed_tun_read_is_counted_without_stopping_following_traffic() {
        let mut l = lab();
        for kind in [
            std::io::ErrorKind::InvalidData,
            std::io::ErrorKind::InvalidInput,
        ] {
            assert!(
                l.a.on_tun_error(std::io::Error::from(kind))
                    .unwrap()
                    .is_empty()
            );
        }
        assert_eq!(l.a.counters.0["tx_malformed"], 2);
        let out = l.a.on_tun(&v4(1, 2, b"despues"), l.now, l.unix);
        let (_, received) = pump(&mut l, out, vec![]);
        assert_eq!(received.len(), 1);
        assert_eq!(
            l.a.on_tun_error(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
                .err()
                .unwrap()
                .kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }

    use atenea_one_identity::{AdvertisedRoute, DnsConfig, Peer as CfgPeer, Rule, Selector};

    const NET: NetworkId = [7; 16];
    const NOT_BEFORE: u64 = 999_000;
    const NOT_AFTER: u64 = 1_100_000;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn allow_all() -> Vec<Rule> {
        vec![Rule {
            src: Selector::Any,
            dst: Selector::Any,
            proto: 0,
            port_min: 0,
            port_max: 0,
        }]
    }

    #[allow(clippy::too_many_arguments)]
    fn dev_cfg(
        own_id: u8,
        own4: &str,
        own6: &str,
        peer_id: u8,
        peer_pub: &[u8; 32],
        peer4: &str,
        peer6: &str,
        peer_ep: &str,
        rules: Vec<Rule>,
    ) -> DeviceConfig {
        DeviceConfig {
            network_id: NET,
            device_id: [own_id; 16],
            issuer_serial: 1,
            config_version: 1,
            not_before: NOT_BEFORE,
            not_after: NOT_AFTER,
            noise_pubkey: [0; 32],
            identity_pubkey: [0; 32],
            mtu: 1400,
            tunnel_addrs: vec![ip(own4), ip(own6)],
            network_prefixes: vec![
                Prefix {
                    addr: ip("10.77.0.0"),
                    len: 24,
                },
                Prefix {
                    addr: ip("fd77::"),
                    len: 64,
                },
            ],
            peers: vec![CfgPeer {
                device_id: [peer_id; 16],
                noise_pubkey: *peer_pub,
                addrs: vec![ip(peer4), ip(peer6)],
                endpoints: vec![ep(peer_ep)],
                routes: vec![],
            }],
            rules,
            advertised: vec![],
            dns: DnsConfig {
                servers: vec![],
                domains: vec![],
            },
        }
    }

    fn mk(cfg: &DeviceConfig, keys: StaticKeypair, _now: Instant) -> Engine {
        let mut e = Engine::new(NET, keys, 0);
        // Solo el jitter de agenda es fijo; claves, índices y efímeras siguen aleatorios.
        e.probe_random = || 250;
        e.apply_config(cfg);
        e
    }

    struct Lab {
        a: Engine,
        b: Engine,
        cfg_a: DeviceConfig,
        cfg_b: DeviceConfig,
        now: Instant,
        unix: u64,
        /// Simulación de red: si es falso, los datagramas directos / por relay se pierden.
        direct_ok: bool,
        relay_ok: bool,
    }

    fn lab_with(rules_a: Vec<Rule>, rules_b: Vec<Rule>) -> Lab {
        let (ka, kb) = (StaticKeypair::generate(), StaticKeypair::generate());
        let now = Instant::now();
        let cfg_a = dev_cfg(
            1,
            "10.77.0.1",
            "fd77::1",
            2,
            &kb.public,
            "10.77.0.2",
            "fd77::2",
            B_EP,
            rules_a,
        );
        let cfg_b = dev_cfg(
            2,
            "10.77.0.2",
            "fd77::2",
            1,
            &ka.public,
            "10.77.0.1",
            "fd77::1",
            A_EP,
            rules_b,
        );
        Lab {
            a: mk(&cfg_a, ka, now),
            b: mk(&cfg_b, kb, now),
            cfg_a,
            cfg_b,
            now,
            unix: 1_000_000,
            direct_ok: true,
            relay_ok: true,
        }
    }

    fn lab() -> Lab {
        lab_with(allow_all(), allow_all())
    }

    fn ep(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn v4(a: u8, b: u8, data: &[u8]) -> Vec<u8> {
        build_ipv4(
            Ipv4Addr::new(10, 77, 0, a),
            Ipv4Addr::new(10, 77, 0, b),
            data,
        )
    }

    /// Entrega acciones entre A y B hasta que no quede nada; devuelve lo entregado a cada TUN.
    fn pump(
        l: &mut Lab,
        mut from_a: Vec<Out>,
        mut from_b: Vec<Out>,
    ) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (mut tun_a, mut tun_b) = (vec![], vec![]);
        for _ in 0..20 {
            if from_a.is_empty() && from_b.is_empty() {
                break;
            }
            let (mut na, mut nb) = (vec![], vec![]);
            for o in from_a.drain(..) {
                match o {
                    Out::Udp(_, dg) if l.direct_ok => {
                        nb.extend(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix))
                    }
                    Out::Relay {
                        kind, relay_id, dg, ..
                    } if l.relay_ok => {
                        nb.extend(l.b.on_relay_rx(&[1; 16], relay_id, kind, &dg, l.now, l.unix))
                    }
                    Out::Tun(p) => tun_a.push(p),
                    _ => {}
                }
            }
            for o in from_b.drain(..) {
                match o {
                    Out::Udp(_, dg) if l.direct_ok => {
                        na.extend(l.a.on_udp(ep(B_EP), &dg, l.now, l.unix))
                    }
                    Out::Relay {
                        kind, relay_id, dg, ..
                    } if l.relay_ok => {
                        na.extend(l.a.on_relay_rx(&[2; 16], relay_id, kind, &dg, l.now, l.unix))
                    }
                    Out::Tun(p) => tun_b.push(p),
                    _ => {}
                }
            }
            from_a = na;
            from_b = nb;
        }
        (tun_a, tun_b)
    }

    #[test]
    fn startup_warm_up_connects_without_any_traffic() {
        let mut l = lab();
        let out = l.a.on_tick(l.now, l.unix);
        assert!(!out.is_empty());
        let (tun_a, tun_b) = pump(&mut l, out, vec![]);
        assert!(tun_a.is_empty() && tun_b.is_empty());
        assert!(l.a.peers[0].current.is_some() && l.b.peers[0].current.is_some());
        assert_eq!(l.a.counters.0["warm_up"], 1);
        // Una sola vez: los ticks siguientes no inician otro handshake.
        for _ in 0..8 {
            l.now += Duration::from_millis(250);
            l.a.on_tick(l.now, l.unix);
        }
        assert_eq!(l.a.counters.0["tx_init"], 1);
    }

    #[test]
    fn startup_warm_up_waits_for_a_valid_lease_and_runs_once() {
        let mut l = lab();
        let valid = l.unix;
        l.unix = NOT_BEFORE - 1_000;
        assert!(l.a.on_tick(l.now, l.unix).is_empty());
        assert!(!l.a.warmed);
        l.unix = valid;
        assert!(!l.a.on_tick(l.now, l.unix).is_empty());
        assert!(l.a.warmed);
        l.a.on_tick(l.now + Duration::from_secs(1), l.unix);
        assert_eq!(l.a.counters.0["warm_up"], 1);
    }

    #[test]
    fn startup_warm_up_is_bounded() {
        let mut l = lab();
        let mut cfg = l.cfg_a.clone();
        for i in 0..20u8 {
            cfg.peers.push(CfgPeer {
                device_id: [100 + i; 16],
                noise_pubkey: StaticKeypair::generate().public,
                addrs: vec![ip(&format!("10.77.0.{}", 100 + i))],
                endpoints: vec![ep(&format!("192.0.2.{}:51820", 100 + i))],
                routes: vec![],
            });
        }
        l.a.apply_config(&cfg);
        l.a.on_tick(l.now, l.unix);
        assert_eq!(l.a.counters.0["warm_up"] as usize, WARMUP_MAX_PEERS);
        assert_eq!(l.a.counters.0["tx_init"] as usize, WARMUP_MAX_PEERS);
    }

    #[test]
    fn startup_warm_up_reports_why_it_skips_a_peer() {
        let mut l = lab();
        l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        l.a.on_tick(l.now, l.unix);
        assert_eq!(l.a.counters.0["warm_skip_traffic"], 1);
        assert!(!l.a.counters.0.contains_key("warm_up"));
    }

    #[test]
    fn a_failed_startup_probe_does_not_hold_the_first_real_packet() {
        let mut l = lab();
        l.direct_ok = false;
        l.relay_ok = false;
        let out = l.a.on_tick(l.now, l.unix);
        pump(&mut l, out, vec![]);
        for _ in 0..80 {
            l.now += Duration::from_millis(250);
            let out = l.a.on_tick(l.now, l.unix);
            pump(&mut l, out, vec![]);
        }
        assert_eq!(l.a.counters.0["warm_probe_failed"], 1);
        assert!(!l.a.counters.0.contains_key("probe_failed"));
        assert_eq!(l.a.peers[0].probe_failures, 0);
        assert!(l.a.peers[0].hold_until.is_none());
        // El par vuelve y el primer paquete real conecta sin esperar ningún retroceso.
        l.direct_ok = true;
        l.relay_ok = true;
        let pkt = v4(1, 2, b"hola");
        let out = l.a.on_tun(&pkt, l.now, l.unix);
        assert!(!out.is_empty());
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b, vec![pkt]);
    }

    #[test]
    fn first_packet_triggers_handshake_and_is_delivered() {
        let mut l = lab();
        let pkt = v4(1, 2, b"hola");
        let out = l.a.on_tun(&pkt, l.now, l.unix);
        assert_eq!(out.len(), 1); // solo el handshake; el paquete queda en cola
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b, vec![pkt]);
        // sesión establecida en ambos lados; tráfico en sentido contrario
        let reply = v4(2, 1, b"adios");
        let out = l.b.on_tun(&reply, l.now, l.unix);
        let (tun_a, _) = pump(&mut l, vec![], out);
        assert_eq!(tun_a, vec![reply]);
        assert_eq!(l.a.counters.0["handshakes_initiator"], 1);
        assert_eq!(l.b.counters.0["handshakes_responder"], 1);
    }

    #[test]
    fn ipv6_flows_too() {
        let mut l = lab();
        let pkt = build_ipv6(
            "fd77::1".parse::<Ipv6Addr>().unwrap(),
            "fd77::2".parse().unwrap(),
            b"v6",
        );
        let out = l.a.on_tun(&pkt, l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b, vec![pkt]);
    }

    #[test]
    fn source_spoofing_is_dropped_both_ways() {
        let mut l = lab();
        // salida: origen que no es nuestro
        assert!(l.a.on_tun(&v4(9, 2, b"x"), l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["tx_bad_source"], 1);
        // entrada: B cifra un paquete con origen que no pertenece a A
        let out = l.a.on_tun(&v4(1, 2, b"ok"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let forged = v4(5, 1, b"x");
        let s = l.b.peers[0].current.as_mut().unwrap();
        let dg = s.encrypt(&forged, l.now).unwrap();
        assert!(l.a.on_udp(ep(B_EP), &dg, l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["rx_bad_source"], 1);
    }

    fn subnet_lab() -> Lab {
        let mut l = lab();
        let routes = vec![
            Prefix {
                addr: ip("192.168.40.0"),
                len: 24,
            },
            Prefix {
                addr: ip("fd40::"),
                len: 64,
            },
        ];
        l.cfg_a.peers[0].routes = routes.clone();
        l.cfg_b.advertised = routes
            .into_iter()
            .map(|prefix| AdvertisedRoute {
                prefix,
                snat: false,
            })
            .collect();
        l.a.apply_config(&l.cfg_a);
        l.b.apply_config(&l.cfg_b);
        l
    }

    #[test]
    fn subnet_routes_deliver_ipv4_and_ipv6_and_accept_advertised_replies() {
        let mut l = subnet_lab();
        let packets = [
            (
                build_ipv4(
                    "10.77.0.1".parse().unwrap(),
                    "192.168.40.9".parse().unwrap(),
                    b"ida",
                ),
                build_ipv4(
                    "192.168.40.9".parse().unwrap(),
                    "10.77.0.1".parse().unwrap(),
                    b"vuelta",
                ),
            ),
            (
                build_ipv6(
                    "fd77::1".parse().unwrap(),
                    "fd40::9".parse().unwrap(),
                    b"ida",
                ),
                build_ipv6(
                    "fd40::9".parse().unwrap(),
                    "fd77::1".parse().unwrap(),
                    b"vuelta",
                ),
            ),
        ];
        for (request, reply) in packets {
            let out = l.a.on_tun(&request, l.now, l.unix);
            let (_, tun_b) = pump(&mut l, out, vec![]);
            assert_eq!(tun_b, vec![request]);
            let out = l.b.on_tun(&reply, l.now, l.unix);
            let (tun_a, _) = pump(&mut l, vec![], out);
            assert_eq!(tun_a, vec![reply]);
        }
    }

    #[test]
    fn peer_endpoints_inside_tunnel_only_prefixes_are_discarded() {
        let mut l = lab();
        l.cfg_a.peers[0].routes = vec![Prefix {
            addr: ip("192.168.50.0"),
            len: 24,
        }];
        l.cfg_a.peers[0].endpoints = vec![ep("192.168.50.1:51820"), ep("192.0.2.9:51820")];
        l.a.apply_config(&l.cfg_a);
        assert_eq!(l.a.peers[0].cfg_endpoints, vec![ep("192.0.2.9:51820")]);
        l.a.on_peer_candidates(
            &[2; 16],
            vec![
                ep("192.168.50.1:51820"),
                ep("192.0.2.7:51820"),
                ep("10.77.0.2:51820"),
            ],
            l.now,
            l.unix,
        );
        assert_eq!(l.a.peers[0].candidates, vec![ep("192.0.2.7:51820")]);
    }

    #[test]
    fn a_new_config_forgets_a_learned_endpoint_it_now_routes_through_the_tunnel() {
        let mut l = lab();
        l.a.apply_config(&l.cfg_a);
        l.a.peers[0].endpoint = Some(ep("192.168.50.1:51820"));
        l.a.peers[0].stat[0].last_rx = Some(l.now);
        // La misma configuración conserva el endpoint; con una ruta que lo cubre, se olvida.
        l.a.apply_config(&l.cfg_a);
        assert_eq!(l.a.peers[0].endpoint, Some(ep("192.168.50.1:51820")));
        l.cfg_a.peers[0].routes = vec![Prefix {
            addr: ip("192.168.50.0"),
            len: 24,
        }];
        l.a.apply_config(&l.cfg_a);
        assert_eq!(l.a.peers[0].endpoint, None);
        assert_eq!(l.a.peers[0].stat[0].last_rx, None);
    }

    #[test]
    fn candidates_inside_routes_of_other_host_tunnels_are_discarded_and_restored() {
        let mut l = lab();
        l.a.apply_config(&l.cfg_a);
        let nested = Prefix {
            addr: ip("10.99.1.0"),
            len: 24,
        };
        l.a.on_peer_candidates(
            &[2; 16],
            vec![ep("10.99.1.56:51820"), ep("192.0.2.7:51820")],
            l.now,
            l.unix,
        );
        assert_eq!(l.a.peers[0].candidates.len(), 2);
        // Una VPN de túnel completo (0.0.0.0/1) no debe vaciar los candidatos públicos.
        l.a.set_host_tunnel_routes(vec![
            nested.clone(),
            Prefix {
                addr: ip("0.0.0.0"),
                len: 1,
            },
        ]);
        assert_eq!(l.a.peers[0].candidates, vec![ep("192.0.2.7:51820")]);
        l.a.on_peer_candidates(
            &[2; 16],
            vec![ep("10.99.1.56:51820"), ep("192.0.2.8:51820")],
            l.now,
            l.unix,
        );
        assert_eq!(l.a.peers[0].candidates, vec![ep("192.0.2.8:51820")]);
        // Un endpoint directo ya aprendido dentro de la ruta se olvida.
        l.a.set_host_tunnel_routes(Vec::new());
        l.a.peers[0].endpoint = Some(ep("10.99.1.56:51820"));
        l.a.set_host_tunnel_routes(vec![nested]);
        assert_eq!(l.a.peers[0].endpoint, None);
        // Si la ruta desaparece, vuelve a aceptarse.
        l.a.set_host_tunnel_routes(Vec::new());
        l.a.on_peer_candidates(&[2; 16], vec![ep("10.99.1.56:51820")], l.now, l.unix);
        assert_eq!(l.a.peers[0].candidates, vec![ep("10.99.1.56:51820")]);
    }

    #[test]
    fn exact_destination_precedes_longest_route_and_missing_routes_are_dropped() {
        let mut l = lab();
        // Se omite el verificador para probar precedencia incluso con solapes prohibidos.
        l.cfg_a.peers[0].routes = vec![Prefix {
            addr: ip("192.168.0.0"),
            len: 16,
        }];
        let mut narrow = l.cfg_a.peers[0].clone();
        narrow.device_id = [3; 16];
        narrow.noise_pubkey = StaticKeypair::generate().public;
        narrow.addrs = vec![ip("10.77.0.3")];
        narrow.routes = vec![
            Prefix {
                addr: ip("192.168.40.0"),
                len: 24,
            },
            Prefix {
                addr: ip("10.77.0.0"),
                len: 24,
            },
        ];
        l.cfg_a.peers.push(narrow);
        l.a.apply_config(&l.cfg_a);
        for (dst, expected) in [("192.168.40.9", 1), ("192.168.41.9", 0), ("10.77.0.2", 0)] {
            for peer in &mut l.a.peers {
                peer.queued = None;
            }
            let pkt = build_ipv4("10.77.0.1".parse().unwrap(), dst.parse().unwrap(), b"ruta");
            l.a.on_tun(&pkt, l.now, l.unix);
            assert_eq!(l.a.peers[expected].queued.as_ref().unwrap().0, pkt);
            assert!(l.a.peers[1 - expected].queued.is_none());
        }
        let missing = build_ipv4(
            "10.77.0.1".parse().unwrap(),
            "192.168.99.9".parse().unwrap(),
            b"x",
        );
        // Retira también la ruta amplia: ya no debe quedar coincidencia.
        l.cfg_a.peers[0].routes.clear();
        l.a.apply_config(&l.cfg_a);
        assert!(l.a.on_tun(&missing, l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["tx_no_route"], 1);
    }

    #[test]
    fn ingress_never_transits_to_another_peer_address_or_route() {
        let mut l = subnet_lab();
        let mut third = l.cfg_b.peers[0].clone();
        third.device_id = [3; 16];
        third.noise_pubkey = StaticKeypair::generate().public;
        third.addrs = vec![ip("10.77.0.3")];
        third.routes = vec![Prefix {
            addr: ip("192.168.50.0"),
            len: 24,
        }];
        l.cfg_b.peers.push(third);
        l.b.apply_config(&l.cfg_b);
        let out = l.a.on_tun(&v4(1, 2, b"sesion"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        for dst in ["10.77.0.3", "192.168.50.9"] {
            let pkt = build_ipv4(
                "10.77.0.1".parse().unwrap(),
                dst.parse().unwrap(),
                b"transito",
            );
            let dg = l.a.peers[0]
                .current
                .as_mut()
                .unwrap()
                .encrypt(&pkt, l.now)
                .unwrap();
            assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
        }
        assert_eq!(l.b.counters.0["rx_bad_destination"], 2);
        assert!(l.b.peers[1].queued.is_none());
    }

    #[test]
    fn subnet_source_must_belong_to_the_authenticated_peer_or_local_advertised() {
        let mut l = subnet_lab();
        let forged = build_ipv4(
            "192.168.41.9".parse().unwrap(),
            "10.77.0.1".parse().unwrap(),
            b"x",
        );
        assert!(l.b.on_tun(&forged, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["tx_bad_source"], 1);
        let out = l.a.on_tun(&v4(1, 2, b"sesion"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        // La subred es de B, no de A: ni siquiera un par autenticado puede usarla.
        let forged = build_ipv4(
            "192.168.40.9".parse().unwrap(),
            "10.77.0.2".parse().unwrap(),
            b"x",
        );
        let dg = l.a.peers[0]
            .current
            .as_mut()
            .unwrap()
            .encrypt(&forged, l.now)
            .unwrap();
        assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["rx_bad_source"], 1);
    }

    #[test]
    fn route_prefix_acl_is_enforced_at_both_ends_without_implicit_route_permission() {
        let mut l = subnet_lab();
        let prefix = Prefix {
            addr: ip("192.168.40.0"),
            len: 24,
        };
        let rule = Rule {
            src: Selector::Device([1; 16]),
            dst: Selector::Prefix(prefix.clone()),
            proto: 0,
            port_min: 0,
            port_max: 0,
        };
        let request = build_ipv4(
            "10.77.0.1".parse().unwrap(),
            "192.168.40.9".parse().unwrap(),
            b"acl",
        );
        l.cfg_a.rules.clear();
        l.a.apply_config(&l.cfg_a);
        assert!(l.a.on_tun(&request, l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["tx_acl_denied"], 1);
        l.cfg_a.rules = vec![rule.clone()];
        l.cfg_b.rules.clear();
        l.a.apply_config(&l.cfg_a);
        l.b.apply_config(&l.cfg_b);
        let out = l.a.on_tun(&request, l.now, l.unix);
        assert!(pump(&mut l, out, vec![]).1.is_empty());
        assert_eq!(l.b.counters.0["rx_acl_denied"], 1);
        l.cfg_b.rules = vec![rule];
        l.b.apply_config(&l.cfg_b);
        let out = l.a.on_tun(&request, l.now, l.unix);
        assert_eq!(pump(&mut l, out, vec![]).1, vec![request]);
        let reply = build_ipv4(
            "192.168.40.9".parse().unwrap(),
            "10.77.0.1".parse().unwrap(),
            b"acl",
        );
        assert!(l.b.on_tun(&reply, l.now, l.unix).is_empty());
        let reverse = Rule {
            src: Selector::Prefix(prefix),
            dst: Selector::Device([1; 16]),
            proto: 0,
            port_min: 0,
            port_max: 0,
        };
        l.cfg_a.rules.push(reverse.clone());
        l.cfg_b.rules.push(reverse);
        l.a.apply_config(&l.cfg_a);
        l.b.apply_config(&l.cfg_b);
        let out = l.b.on_tun(&reply, l.now, l.unix);
        assert_eq!(pump(&mut l, vec![], out).0, vec![reply]);
    }

    #[test]
    fn replay_and_tamper_are_counted_not_delivered() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"uno"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let out = l.a.on_tun(&v4(1, 2, b"dos"), l.now, l.unix);
        let Out::Udp(_, dg) = &out[0] else { panic!() };
        assert_eq!(l.b.on_udp(ep(A_EP), dg, l.now, l.unix).len(), 1);
        assert!(l.b.on_udp(ep(A_EP), dg, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["rx_replay"], 1);
        let out3 = l.a.on_tun(&v4(1, 2, b"tres"), l.now, l.unix);
        let Out::Udp(_, dg3) = &out3[0] else { panic!() };
        let mut bad = dg3.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(l.b.on_udp(ep(A_EP), &bad, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["rx_auth_fail"], 1);
        // el original sin alterar sigue siendo aceptable: el fallo no movió la ventana
        assert_eq!(l.b.on_udp(ep(A_EP), dg3, l.now, l.unix).len(), 1);
        assert_eq!(l.b.counters.0["rx_auth_fail"], 1);
        assert!(
            l.b.on_udp(ep(A_EP), &vec![1u8; proto::MAX_DATAGRAM + 1], l.now, l.unix)
                .is_empty()
        );
        assert_eq!(l.b.counters.0["rx_oversize"], 1);
        assert!(l.b.on_udp(ep(A_EP), &[9, 9, 9], l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["rx_malformed"], 1);
    }

    #[test]
    fn unknown_initiator_gets_no_response() {
        let mut l = lab();
        let stranger = StaticKeypair::generate();
        let (_, msg) = crypto::initiate(&stranger, &l.b.keys.public, &l.b.net, 5, l.unix).unwrap();
        let dg = cookie::encode_init(5, &msg, &l.b.keys.public, None).unwrap();
        assert!(
            l.b.on_udp(ep("198.51.100.9:1"), &dg, l.now, l.unix)
                .is_empty()
        );
        assert_eq!(l.b.counters.0["rx_init_unknown_peer"], 1);
    }

    #[test]
    fn stale_and_repeated_init_rejected() {
        let mut l = lab();
        let (_, msg) =
            crypto::initiate(&l.a.keys, &l.b.keys.public, &l.a.net, 5, l.unix - 100).unwrap();
        let dg = cookie::encode_init(5, &msg, &l.b.keys.public, None).unwrap();
        assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["rx_init_stale"], 1);
        let (_, msg) = crypto::initiate(&l.a.keys, &l.b.keys.public, &l.a.net, 6, l.unix).unwrap();
        let dg = cookie::encode_init(6, &msg, &l.b.keys.public, None).unwrap();
        let first = l.b.on_udp(ep(A_EP), &dg, l.now, l.unix);
        assert_eq!(first.len(), 1);
        let again = l.b.on_udp(ep(A_EP), &dg, l.now, l.unix);
        assert_eq!(again.len(), 1);
        let (Out::Udp(_, r1), Out::Udp(_, r2)) = (&first[0], &again[0]) else {
            panic!()
        };
        assert_eq!(r1, r2, "se repite la misma respuesta");
        assert_eq!(l.b.counters.0["rx_init_retransmit"], 1);
        assert_eq!(l.b.counters.0["rx_init_stale"], 1);
        // otro mensaje 1 distinto con el mismo timestamp no es una retransmisión
        let (_, msg) = crypto::initiate(&l.a.keys, &l.b.keys.public, &l.a.net, 7, l.unix).unwrap();
        let dg2 = cookie::encode_init(7, &msg, &l.b.keys.public, None).unwrap();
        assert!(l.b.on_udp(ep(A_EP), &dg2, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["rx_init_stale"], 2);
    }

    #[test]
    fn init_flood_is_rate_limited() {
        let mut l = lab();
        let (_, msg) = crypto::initiate(&l.a.keys, &l.b.keys.public, &l.a.net, 5, l.unix).unwrap();
        l.b.cookie_load = LoadWindow::new(l.now, std::num::NonZeroU32::new(1000).unwrap());
        let dg = cookie::encode_init(5, &msg, &l.b.keys.public, None).unwrap();
        for _ in 0..200 {
            l.b.on_udp(ep(A_EP), &dg, l.now, l.unix);
        }
        assert!(l.b.counters.0["rx_init_ratelimited"] >= 140);
    }

    #[test]
    fn restart_creates_fresh_session_without_nonce_reuse() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"antes"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let first_index = l.a.peers[0].current.as_ref().unwrap().remote_index;
        // A "reinicia": estado en memoria nuevo, mismas claves.
        let keys = StaticKeypair::from_private(l.a.keys.private_bytes());
        l.a = mk(&l.cfg_a, keys, l.now);
        l.unix += 2; // timestamp creciente para B
        let out = l.a.on_tun(&v4(1, 2, b"despues"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
        let second_index = l.a.peers[0].current.as_ref().unwrap().remote_index;
        assert_ne!(first_index, second_index);
    }

    #[test]
    fn simultaneous_initiation_converges() {
        let mut l = lab();
        let oa = l.a.on_tun(&v4(1, 2, b"a"), l.now, l.unix);
        let ob = l.b.on_tun(&v4(2, 1, b"b"), l.now, l.unix);
        let (tun_a, tun_b) = pump(&mut l, oa, ob);
        assert_eq!((tun_a.len(), tun_b.len()), (1, 1));
        // a partir de aquí hay sesión usable en ambos sentidos
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
        let out = l.b.on_tun(&v4(2, 1, b"y"), l.now, l.unix);
        let (tun_a, _) = pump(&mut l, vec![], out);
        assert_eq!(tun_a.len(), 1);
    }

    #[test]
    fn rekey_after_deadline_keeps_traffic_flowing() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        l.now += crypto::REKEY_AFTER_TIME + Duration::from_secs(1);
        l.unix += 121;
        let out = l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix); // sesión vieja aún válida
        let tick = l.a.on_tick(l.now, l.unix); // dispara rekey
        assert!(!tick.is_empty());
        let mut both = out;
        both.extend(tick);
        let (_, tun_b) = pump(&mut l, both, vec![]);
        assert_eq!(tun_b.len(), 1);
        assert_eq!(l.a.counters.0["handshakes_initiator"], 2);
        let out = l.a.on_tun(&v4(1, 2, b"3"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
    }

    #[test]
    fn wrong_network_is_rejected() {
        let mut l = lab();
        l.b.net = [1; 16];
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert!(tun_b.is_empty());
        assert_eq!(l.b.counters.0["rx_init_invalid"], 1);
    }

    #[test]
    fn roaming_updates_endpoint_only_after_auth() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let out = l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix);
        let Out::Udp(_, dg) = &out[0] else { panic!() };
        let mut bad = dg.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        l.b.on_udp(ep("203.0.113.7:9"), &bad, l.now, l.unix);
        assert_eq!(l.b.peers[0].endpoint, Some(ep(A_EP)));
        l.b.on_udp(ep("203.0.113.7:9"), dg, l.now, l.unix);
        assert_eq!(l.b.peers[0].endpoint, Some(ep("203.0.113.7:9")));
    }

    #[test]
    fn roaming_never_adopts_an_endpoint_inside_the_tunnel() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let out = l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix);
        let Out::Udp(_, dg) = &out[0] else { panic!() };
        l.b.on_udp(ep("[fd77::99]:9"), dg, l.now, l.unix);
        assert_eq!(l.b.peers[0].endpoint, Some(ep(A_EP)));
    }

    fn garbage_init(sender: u32, responder: &[u8; 32]) -> Vec<u8> {
        cookie::encode_init(sender, &[0u8; proto::NOISE_MSG1_LEN], responder, None).unwrap()
    }

    #[test]
    fn spoofed_init_flood_does_not_stop_a_configured_peer() {
        let mut l = lab();
        l.b.cookie_load = LoadWindow::new(l.now, std::num::NonZeroU32::new(1000).unwrap());
        for i in 0..400u32 {
            let from = SocketAddr::new(
                IpAddr::from([198, 51, (i / 250) as u8, (i % 250) as u8 + 1]),
                9,
            );
            l.b.on_udp(from, &garbage_init(i, &l.b.keys.public), l.now, l.unix);
        }
        assert!(l.b.counters.0["rx_init_ratelimited"] >= 300);
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
    }

    #[test]
    fn one_origin_cannot_exceed_its_own_quota() {
        let mut l = lab();
        let from = ep("198.51.100.9:9");
        for i in 0..50 {
            l.b.on_udp(from, &garbage_init(i, &l.b.keys.public), l.now, l.unix);
        }
        assert_eq!(l.b.counters.0["rx_init_invalid"], 5);
        assert_eq!(l.b.counters.0["rx_init_ratelimited"], 45);
    }

    #[test]
    fn forged_responses_do_not_cancel_a_pending_handshake() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        let index = l.a.peers[0].pending.as_ref().unwrap().0.local_index();
        let forged = proto::encode_resp(9, index, &[0u8; proto::NOISE_MSG2_LEN]).unwrap();
        assert!(l.a.on_udp(ep(B_EP), &forged, l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["rx_resp_invalid"], 1);
        assert!(l.a.peers[0].pending.is_some());
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
    }

    #[test]
    fn init_older_than_the_floor_is_not_accepted() {
        let mut l = lab();
        l.b.init_floor = l.unix;
        let (_, old) =
            crypto::initiate(&l.a.keys, &l.b.keys.public, &l.a.net, 3, l.unix - 1).unwrap();
        assert!(
            l.b.on_udp(
                ep(A_EP),
                &cookie::encode_init(3, &old, &l.b.keys.public, None).unwrap(),
                l.now,
                l.unix
            )
            .is_empty()
        );
        assert_eq!(l.b.counters.0["rx_init_stale"], 1);
        let (_, new) = crypto::initiate(&l.a.keys, &l.b.keys.public, &l.a.net, 4, l.unix).unwrap();
        assert_eq!(
            l.b.on_udp(
                ep(A_EP),
                &cookie::encode_init(4, &new, &l.b.keys.public, None).unwrap(),
                l.now,
                l.unix
            )
            .len(),
            1
        );
    }

    fn udp_to(dport: u16) -> Vec<u8> {
        let mut d = vec![0x30, 0x39];
        d.extend_from_slice(&dport.to_be_bytes());
        d.extend_from_slice(&[0, 8, 0, 0]);
        v4(1, 2, &d)
    }

    fn allow_udp_a_to_b(lo: u16, hi: u16) -> Vec<Rule> {
        vec![Rule {
            src: Selector::Device([1; 16]),
            dst: Selector::Device([2; 16]),
            proto: 17,
            port_min: lo,
            port_max: hi,
        }]
    }

    #[test]
    fn acl_denies_by_default_and_allows_only_the_rule() {
        let mut l = lab_with(allow_udp_a_to_b(5000, 5010), allow_udp_a_to_b(5000, 5010));
        let ok = udp_to(5005);
        let out = l.a.on_tun(&ok, l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b, vec![ok]);
        // fuera del rango: se descarta en origen
        assert!(l.a.on_tun(&udp_to(80), l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["tx_acl_denied"], 1);
        // el sentido contrario no está permitido por ninguna regla
        let reply = v4(2, 1, &[0, 53, 0x30, 0x39, 0, 8, 0, 0]);
        assert!(l.b.on_tun(&reply, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["tx_acl_denied"], 1);
    }

    #[test]
    fn ingress_acl_protects_against_a_permissive_peer() {
        // A permite todo, pero B solo admite 5000-5010: B descarta lo demás aunque A lo envíe.
        let mut l = lab_with(allow_all(), allow_udp_a_to_b(5000, 5010));
        let out = l.a.on_tun(&udp_to(5005), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let out = l.a.on_tun(&udp_to(80), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert!(tun_b.is_empty());
        assert_eq!(l.b.counters.0["rx_acl_denied"], 1);
    }

    #[test]
    fn network_overlap_error_is_exposed_in_status_until_next_config() {
        let mut e = Engine::new(NET, StaticKeypair::generate(), 0);
        e.note_config_error(
            "network_overlap",
            Some("10.77.0.0/24 solapa 10.77.0.0/16".into()),
        );
        let s = serde_json::to_value(e.status(Instant::now(), 0)).unwrap();
        assert_eq!(s["config"]["last_error"], "network_overlap");
        assert_eq!(
            s["config"]["last_error_detail"],
            "10.77.0.0/24 solapa 10.77.0.0/16"
        );
        e.note_config_error("too_large", None);
        let s = serde_json::to_value(e.status(Instant::now(), 0)).unwrap();
        assert!(s["config"].get("last_error_detail").is_none());
    }

    #[test]
    fn dns_domain_conflict_se_expone_con_detalle() {
        let mut e = Engine::new(NET, StaticKeypair::generate(), 0);
        e.note_config_error(
            "dns_domain_conflict",
            Some("dominio DNS red.internal reclamado por otro resolutor".into()),
        );
        let s = serde_json::to_value(e.status(Instant::now(), 0)).unwrap();
        assert_eq!(s["config"]["last_error"], "dns_domain_conflict");
        assert_eq!(
            s["config"]["last_error_detail"],
            "dominio DNS red.internal reclamado por otro resolutor"
        );
    }

    #[test]
    fn local_status_carries_detected_services() {
        use crate::services::{Proto, Service};
        let mut e = Engine::new(NET, StaticKeypair::generate(), 0);
        let json = serde_json::to_value(e.status(Instant::now(), 0)).unwrap();
        assert_eq!(json["services"], serde_json::json!([]));
        assert_eq!(json["services_truncated"], false);
        assert_eq!(json["services_publish"], false);
        e.set_services_publish(true);
        assert_eq!(
            serde_json::to_value(e.status(Instant::now(), 0)).unwrap()["services_publish"],
            true
        );
        e.set_services((
            vec![Service {
                port: 8080,
                proto: Proto::Tcp,
            }],
            true,
        ));
        let json = serde_json::to_value(e.status(Instant::now(), 0)).unwrap();
        assert_eq!(
            json["services"],
            serde_json::json!([{"port": 8080, "proto": "tcp"}])
        );
        assert_eq!(json["services_truncated"], true);
    }
    #[test]
    fn no_configuration_means_no_traffic() {
        let mut e = Engine::new(NET, StaticKeypair::generate(), 0);
        assert!(
            e.on_tun(&v4(1, 2, b"x"), Instant::now(), 1_000_000)
                .is_empty()
        );
        assert!(
            e.on_udp(ep(A_EP), &[1, 1, 0], Instant::now(), 1_000_000)
                .is_empty()
        );
        assert_eq!(e.counters.0["denied_no_lease"], 2);
    }

    #[test]
    fn expired_lease_fails_closed_and_new_config_recovers() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        // bordes de la tolerancia de 30 s
        assert!(l.a.lease_active(NOT_AFTER + 29));
        assert!(!l.a.lease_active(NOT_AFTER + 30));
        assert!(l.a.lease_active(NOT_BEFORE - 30));
        assert!(!l.a.lease_active(NOT_BEFORE - 31));
        l.unix = NOT_AFTER + 30;
        assert!(l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["denied_no_lease"], 1);
        assert!(l.a.on_tick(l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["lease_expired"], 1);
        assert!(l.a.peers[0].current.is_none()); // sesiones destruidas
        // nueva configuración con lease vigente: vuelve a funcionar con handshake nuevo
        let mut fresh_a = l.cfg_a.clone();
        fresh_a.not_after = NOT_AFTER + 10_000;
        fresh_a.config_version = 2;
        l.a.apply_config(&fresh_a);
        let mut fresh_b = l.cfg_b.clone();
        fresh_b.not_after = NOT_AFTER + 10_000;
        l.b.apply_config(&fresh_b);
        let out = l.a.on_tun(&v4(1, 2, b"3"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
    }

    #[test]
    fn a_clock_stepped_back_neither_extends_nor_revives_the_lease() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        // Antes de caducar: retroceder más que la tolerancia deniega; volver a la hora real lo recupera.
        l.a.on_tick(l.now, NOT_AFTER - 10);
        assert!(l.a.lease_active(NOT_AFTER - 40));
        assert!(!l.a.lease_active(NOT_AFTER - 41));
        assert!(l.a.on_tick(l.now, NOT_AFTER - 200).is_empty());
        assert!(l.a.peers[0].current.is_none());
        assert!(l.a.lease_active(NOT_AFTER - 10));
        // Caducado: atrasar el reloj a cuando el lease valía no lo revive.
        l.a.on_tick(l.now, NOT_AFTER + 30);
        for unix in [NOT_AFTER - 31, NOT_AFTER - 200, NOT_BEFORE] {
            assert!(!l.a.lease_active(unix), "{unix}");
            assert!(l.a.on_tun(&v4(1, 2, b"2"), l.now, unix).is_empty());
        }
    }

    #[test]
    fn config_without_a_peer_cuts_it_and_key_change_drops_the_session() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let old_index = l.b.peers[0].current.as_ref().unwrap().local_index;
        // B recibe una configuración sin A: el tráfico de A deja de aceptarse al instante
        let mut without = l.cfg_b.clone();
        without.peers.clear();
        without.config_version = 2;
        l.b.apply_config(&without);
        let out = l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix);
        let Out::Udp(_, dg) = &out[0] else { panic!() };
        assert!(l.b.on_udp(ep(A_EP), dg, l.now, l.unix).is_empty());
        assert_eq!(l.b.counters.0["rx_unknown_index"], 1);
        // mismo peer pero con otra clave: la sesión vieja no sobrevive
        let mut rekeyed = l.cfg_b.clone();
        rekeyed.peers[0].noise_pubkey = StaticKeypair::generate().public;
        rekeyed.config_version = 3;
        l.b.apply_config(&rekeyed);
        assert!(l.b.peers[0].current.is_none());
        assert!(!l.b.by_index.contains_key(&old_index));
    }

    #[test]
    fn unchanged_peer_keeps_its_session_across_config_updates() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let idx = l.a.peers[0].current.as_ref().unwrap().local_index;
        let mut next = l.cfg_a.clone();
        next.config_version = 2;
        l.a.apply_config(&next);
        assert_eq!(l.a.peers[0].current.as_ref().unwrap().local_index, idx);
        let out = l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
        assert_eq!(l.a.counters.0["handshakes_initiator"], 1);
    }

    // ---- Conexión directa (fase 4): candidatos, sondeo, confirmación de ruta, keepalive ----

    fn without_static_endpoints() -> Lab {
        let mut l = lab();
        l.cfg_a.peers[0].endpoints.clear();
        l.cfg_b.peers[0].endpoints.clear();
        let (ca, cb) = (l.cfg_a.clone(), l.cfg_b.clone());
        l.a.apply_config(&ca);
        l.b.apply_config(&cb);
        l
    }

    fn udp_of(outs: &[Out]) -> Vec<(SocketAddr, Vec<u8>)> {
        outs.iter()
            .filter_map(|o| match o {
                Out::Udp(a, d) => Some((*a, d.clone())),
                Out::Tun(_) | Out::Relay { .. } => None,
            })
            .collect()
    }

    #[test]
    fn no_hints_means_rendezvous_not_blind_probing() {
        let mut l = without_static_endpoints();
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        assert!(out.is_empty(), "sin candidatos no se envía nada");
        // Sin hueco no se consume: el par sigue pendiente para el siguiente tick.
        assert!(l.a.take_rendezvous(l.now, 0).is_empty());
        assert_eq!(l.a.take_rendezvous(l.now, 1), vec![[2u8; 16]]);
        // el intervalo mínimo evita repetir el rendezvous
        assert!(l.a.take_rendezvous(l.now, usize::MAX).is_empty());
    }

    #[test]
    fn hole_punching_both_sides_converge_on_a_direct_path() {
        let mut l = without_static_endpoints();
        l.a.on_tun(&v4(1, 2, b"hola"), l.now, l.unix);
        l.b.on_tun(&v4(2, 1, b"eco"), l.now, l.unix);
        // el coordinator entrega a cada lado los candidatos del otro
        let oa =
            l.a.on_peer_candidates(&[2; 16], vec![ep(B_EP)], l.now, l.unix);
        let ob =
            l.b.on_peer_candidates(&[1; 16], vec![ep(A_EP)], l.now, l.unix);
        assert_eq!(udp_of(&oa).len(), 1);
        let (tun_a, tun_b) = pump(&mut l, oa, ob);
        assert_eq!((tun_a.len(), tun_b.len()), (1, 1));
        assert_eq!(l.a.peers[0].path_name(l.now), "direct");
        assert_eq!(l.b.peers[0].path_name(l.now), "direct");
        assert_eq!(l.a.peers[0].endpoint, Some(ep(B_EP)));
        assert_eq!(l.b.peers[0].endpoint, Some(ep(A_EP)));
    }

    #[test]
    fn a_coordinator_hint_does_not_drop_an_idle_but_alive_direct_path() {
        let mut l = without_static_endpoints();
        l.a.on_tun(&v4(1, 2, b"hola"), l.now, l.unix);
        l.b.on_tun(&v4(2, 1, b"eco"), l.now, l.unix);
        let oa =
            l.a.on_peer_candidates(&[2; 16], vec![ep(B_EP)], l.now, l.unix);
        let ob =
            l.b.on_peer_candidates(&[1; 16], vec![ep(A_EP)], l.now, l.unix);
        pump(&mut l, oa, ob);
        assert_eq!(l.a.peers[0].endpoint, Some(ep(B_EP)));
        // 12 s sin tráfico: fuera de la ventana de salud (9 s) pero antes del siguiente keepalive (15 s).
        l.now += Duration::from_secs(12);
        let out =
            l.a.on_peer_candidates(&[2; 16], vec![ep("198.51.100.9:7")], l.now, l.unix);
        assert!(out.is_empty());
        assert_eq!(l.a.peers[0].endpoint, Some(ep(B_EP)));
        assert!(l.a.peers[0].kprobe.is_none());
        // Sin noticias del par más allá del keepalive y su margen, la pista sí vuelve a sondear.
        l.now += Duration::from_secs(13);
        l.a.on_peer_candidates(&[2; 16], vec![ep("198.51.100.9:7")], l.now, l.unix);
        assert!(l.a.peers[0].kprobe.is_some());
    }

    #[test]
    fn candidates_from_the_coordinator_are_sanitized_and_only_for_known_peers() {
        let mut l = without_static_endpoints();
        l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        let many: Vec<SocketAddr> = (1..=20)
            .map(|i| ep(&format!("198.51.100.{i}:5000")))
            .collect();
        let mut cands = vec![ep("127.0.0.1:9"), ep("[fe80::1]:9"), ep("0.0.0.0:9")];
        cands.extend(many);
        let out = l.a.on_peer_candidates(&[2; 16], cands, l.now, l.unix);
        let sent = udp_of(&out);
        assert_eq!(sent.len(), atenea_one_nat_traversal::MAX_CANDIDATES);
        assert!(
            sent.iter()
                .all(|(a, _)| a.ip().to_string().starts_with("198.51.100."))
        );
        // un par que no figura en la configuración se ignora
        assert!(
            l.a.on_peer_candidates(&[9; 16], vec![ep(B_EP)], l.now, l.unix)
                .is_empty()
        );
        assert_eq!(l.a.counters.0["coord_unknown_peer"], 1);
    }

    #[test]
    fn recovery_empty_candidates_preserve_previous_hints() {
        let mut l = without_static_endpoints();
        l.a.on_peer_candidates(&[2; 16], vec![ep(B_EP)], l.now, l.unix);
        l.a.on_peer_candidates(&[2; 16], vec![ep("10.77.0.2:51820")], l.now, l.unix);
        assert_eq!(l.a.peers[0].candidates, vec![ep(B_EP)]);
    }

    #[test]
    fn recovery_hints_lift_the_probe_hold_at_most_once_per_interval() {
        let mut l = without_static_endpoints();
        let hold = |l: &mut Lab| {
            l.a.peers[0].pending = None;
            l.a.peers[0].probe = None;
            l.a.peers[0].hold_until = Some(l.now + Duration::from_secs(240));
        };
        l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        // Un par que vuelve: su aviso levanta el retroceso y se sondea al momento.
        hold(&mut l);
        let first =
            l.a.on_peer_candidates(&[2; 16], vec![ep(B_EP)], l.now, l.unix);
        assert_eq!(udp_of(&first).len(), 1);
        // Más avisos dentro del intervalo (coordinator hostil) no lo vuelven a levantar…
        hold(&mut l);
        l.now += Duration::from_secs(11);
        let again =
            l.a.on_peer_candidates(&[2; 16], vec![ep("203.0.113.9:7")], l.now, l.unix);
        assert!(again.is_empty());
        assert!(l.a.peers[0].hold_until.is_some());
        assert_eq!(l.a.peers[0].candidates, vec![ep("203.0.113.9:7")]);
        // …y pasado el intervalo, sí.
        l.now += Duration::from_secs(19);
        let later =
            l.a.on_peer_candidates(&[2; 16], vec![ep(B_EP)], l.now, l.unix);
        assert_eq!(udp_of(&later).len(), 1);
    }

    #[test]
    fn recovery_queued_traffic_discovers_during_probe_hold() {
        let mut l = without_static_endpoints();
        l.a.peers[0].hold_until = Some(l.now + Duration::from_secs(30));
        assert!(l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix).is_empty());
        assert_eq!(l.a.take_rendezvous(l.now, usize::MAX), vec![[2; 16]]);
        assert!(l.a.take_rendezvous(l.now, usize::MAX).is_empty());
        assert!(
            l.a.peers[0].pending.is_none(),
            "el sondeo ciego sigue frenado"
        );
    }

    #[test]
    fn recovery_queued_traffic_requests_relay_during_probe_hold() {
        let mut l = without_static_endpoints();
        l.a.peers[0].hold_until = Some(l.now + Duration::from_secs(30));
        l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        l.a.on_tick(l.now, l.unix);
        assert_eq!(l.a.take_relay_requests(l.now), vec![[2; 16]]);
    }

    #[test]
    fn probing_resends_the_same_message_then_fails_and_backs_off() {
        let mut l = without_static_endpoints();
        l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        let first = udp_of(&l.a.on_peer_candidates(
            &[2; 16],
            vec![ep(B_EP), ep("203.0.113.9:7")],
            l.now,
            l.unix,
        ));
        assert_eq!(first.len(), 2);
        let mut resent = 0;
        for tick in 1..=40 {
            l.now += Duration::from_millis(250);
            let burst = udp_of(&l.a.on_tick(l.now, l.unix));
            assert_eq!(
                burst.len(),
                if tick < 40 && tick % 4 == 0 { 2 } else { 0 },
                "jitter fijo de 1000 ms, tick={tick}"
            );
            for (_, dg) in burst {
                assert_eq!(dg, first[0].1, "se reenvía el mismo mensaje 1");
                resent += 1;
            }
        }
        assert_eq!(
            resent, 18,
            "nueve ráfagas de reenvío a dos candidatos antes de t=10"
        );
        assert_eq!(l.a.counters.0["probe_failed"], 1);
        assert_eq!(l.a.peers[0].path_name(l.now), "none");
        // El sondeo sigue frenado, pero el tráfico nuevo puede pedir pistas sin esperar 30 s.
        assert!(l.a.on_tun(&v4(1, 2, b"y"), l.now, l.unix).is_empty());
        assert_eq!(l.a.take_rendezvous(l.now, usize::MAX), vec![[2u8; 16]]);
        l.a.peers[0].rendezvous_wanted = true;
        l.now += Duration::from_secs(31);
        l.unix += 31;
        assert_eq!(l.a.take_rendezvous(l.now, usize::MAX), vec![[2u8; 16]]);
    }

    #[test]
    fn probe_jitter_extremes_preserve_exact_tick_cadence_window_and_budget() {
        type ProbeCase = (fn() -> u32, u64, usize);
        let cases: [ProbeCase; 4] = [
            (|| 0, 3, 22),
            (|| 250, 4, 18),
            // Un intervalo de 1001 ms ya se redondea a cinco ticks de 250 ms.
            (|| 251, 5, 14),
            (|| 500, 5, 14),
        ];
        for (random, period, expected) in cases {
            let mut l = without_static_endpoints();
            l.a.probe_random = random;
            l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
            let first = udp_of(&l.a.on_peer_candidates(
                &[2; 16],
                vec![ep(B_EP), ep("203.0.113.9:7")],
                l.now,
                l.unix,
            ));
            assert_eq!(first.len(), 2);
            let mut resent = 0;
            for tick in 1..=40 {
                l.now += Duration::from_millis(250);
                let burst = udp_of(&l.a.on_tick(l.now, l.unix));
                let due = tick < 40 && tick % period == 0 && resent < expected;
                assert_eq!(
                    burst.len(),
                    if due { 2 } else { 0 },
                    "sample={}, tick={tick}, reenvíos={resent}",
                    random()
                );
                for (_, datagram) in &burst {
                    assert_eq!(datagram, &first[0].1, "mismo INIT durante todo el intento");
                }
                resent += burst.len();
            }
            assert_eq!(resent, expected);
            assert!(
                first.len() + resent <= 24,
                "máximo doce envíos por candidato"
            );
            assert_eq!(l.a.counters.0["probe_failed"], 1);
            assert!(l.a.peers[0].probe.is_none());
            assert_eq!(l.a.peers[0].path_name(l.now), "none");
        }
    }

    #[test]
    fn an_init_from_another_address_never_redirects_the_confirmed_endpoint() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        assert_eq!(l.b.peers[0].endpoint, Some(ep(A_EP)));
        // Repetición/captura del mensaje 1 desde otra IP: se responde a ella, pero la ruta no cambia.
        l.unix += 1;
        let (_, msg) = crypto::initiate(&l.a.keys, &l.b.keys.public, &l.a.net, 77, l.unix).unwrap();
        let dg = cookie::encode_init(77, &msg, &l.b.keys.public, None).unwrap();
        let out = l.b.on_udp(ep("203.0.113.66:40000"), &dg, l.now, l.unix);
        assert_eq!(udp_of(&out)[0].0, ep("203.0.113.66:40000"));
        assert_eq!(
            l.b.peers[0].endpoint,
            Some(ep(A_EP)),
            "el endpoint solo cambia con un paquete autenticado de la sesión"
        );
    }

    #[test]
    fn keepalive_keeps_the_path_and_silence_kills_it() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        // inactividad: a los 15 s cada extremo emite un keepalive hacia el endpoint confirmado
        l.now += KEEPALIVE_INTERVAL + Duration::from_secs(1);
        l.unix += 16;
        let ka = udp_of(&l.a.on_tick(l.now, l.unix));
        assert_eq!(ka.len(), 1);
        assert_eq!(ka[0].0, ep(B_EP));
        assert!(l.a.on_tick(l.now, l.unix).is_empty(), "uno por intervalo");
        // el keepalive llega y mantiene viva la ruta en el otro extremo
        let (_, _) = pump(&mut l, vec![Out::Udp(ep(B_EP), ka[0].1.clone())], vec![]);
        assert_eq!(l.b.counters.0["rx_keepalive"], 2);
        // silencio total del par: la ruta se da por perdida y se pide rendezvous si había tráfico
        l.a.peers[0].last_data = Some(l.now);
        l.now += PATH_DEAD_AFTER + Duration::from_secs(1);
        l.unix += 46;
        l.a.on_tick(l.now, l.unix);
        assert_eq!(l.a.counters.0["path_lost"], 1);
        assert_eq!(l.a.peers[0].endpoint, None);
        assert_eq!(l.a.peers[0].path_name(l.now), "none");
    }

    /// Avanza `secs` segundos con ticks cada 250 ms, entregando lo que se genere.
    fn run(l: &mut Lab, secs: u64) {
        for _ in 0..secs * 4 {
            l.now += Duration::from_millis(250);
            let (oa, ob) = (l.a.on_tick(l.now, l.unix), l.b.on_tick(l.now, l.unix));
            pump(l, oa, ob);
        }
    }

    #[test]
    fn a_network_change_resets_the_paths_and_the_probe_backoff_but_keeps_the_session() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        assert_eq!(l.a.peers[0].path_name(l.now), "direct");
        // Un sondeo fallido anterior había dejado un retroceso largo.
        l.a.peers[0].probe_failures = 4;
        l.a.peers[0].hold_until = Some(l.now + Duration::from_secs(240));
        let relays = l.a.on_network_change(l.now, None);
        let p = &l.a.peers[0];
        assert!(relays.is_empty());
        assert_eq!(
            (p.endpoint, p.probe_failures, p.hold_until),
            (None, 0, None)
        );
        assert!(
            p.current.is_some(),
            "un cambio de red no invalida la sesión"
        );
        assert!(
            p.rendezvous_wanted && p.relay_wanted,
            "con tráfico reciente se piden pistas y relay ya"
        );
        assert_eq!(l.a.counters.0["network_reset"], 1);
        // La red nueva alcanza al par por las pistas de la configuración: el directo vuelve con el primer paquete, sin
        // esperar los 45 s de ruta muerta ni los 240 s de retroceso.
        l.unix += 1;
        let out = l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        run(&mut l, 3);
        assert_eq!(l.a.peers[0].path_name(l.now), "direct");
    }

    #[test]
    fn only_a_long_suspension_drops_the_sessions() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        l.a.on_network_change(l.now, Some(Duration::from_secs(60)));
        assert!(l.a.peers[0].current.is_some());
        assert_eq!(l.a.counters.0["wake_reset"], 1);
        l.a.on_network_change(l.now, Some(Duration::from_secs(600)));
        assert!(l.a.peers[0].current.is_none() && l.a.peers[0].previous.is_none());
        // El primer paquete tras despertar renegocia y llega al otro extremo.
        l.unix += 5;
        let out = l.a.on_tun(&v4(1, 2, b"2"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b.len(), 1);
    }

    #[test]
    fn a_network_change_closes_the_relay_allocations_and_only_active_peers_ask_for_a_new_one() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"1"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        l.a.set_relay_ready(&[2; 16], [9; 16], RelayKind::Udp, true, l.now);
        assert!(l.a.peers[0].stat[PathKind::RelayUdp.idx()].ready);
        assert_eq!(l.a.on_network_change(l.now, None), vec![[2u8; 16]]);
        assert!(!l.a.peers[0].stat[PathKind::RelayUdp.idx()].ready);
        assert_eq!(l.a.take_relay_requests(l.now), vec![[2u8; 16]]);
        // Un par sin tráfico reciente no pide nada hasta su primer paquete.
        l.now += Duration::from_secs(60);
        l.a.on_network_change(l.now, None);
        assert!(l.a.take_relay_requests(l.now).is_empty());
        assert!(l.a.take_rendezvous(l.now, usize::MAX).is_empty());
    }

    #[test]
    fn repeated_candidates_do_not_extend_a_pending_probe() {
        let mut l = lab();
        l.a.on_tun(&v4(1, 2, b"a"), l.now, l.unix);
        let first = l.a.peers[0].pending.as_ref().unwrap().0.local_index();
        for _ in 0..40 {
            l.now += Duration::from_millis(250);
            l.a.on_peer_candidates(&[2; 16], vec![ep(B_EP)], l.now, l.unix);
            l.a.on_tick(l.now, l.unix);
        }
        // Puede empezar otro intento con pistas nuevas, pero el original ya debe haber caducado.
        assert_ne!(
            l.a.peers[0].pending.as_ref().map(|(p, _)| p.local_index()),
            Some(first)
        );
        assert!(l.a.counters.0["probe_failed"] >= 1);
    }

    #[tokio::test]
    async fn initial_udp_timeout_is_retried_by_engine_and_recovers() {
        use crate::relay::{RelayClient, RelayEndpoint, RelayEvent};
        use atenea_one_relay_core as wire;
        use base64::Engine as _;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        fn unix_now() -> u64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        }
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let endpoint = socket.local_addr().unwrap().to_string();
        let cookie_requests = Arc::new(AtomicUsize::new(0));
        let observed = cookie_requests.clone();
        let server = tokio::spawn(async move {
            let cookies = wire::CookieMaker::new([9; 32], [17; 16]);
            let mut buf = [0; wire::MAX_FRAME];
            loop {
                let (n, src) = socket.recv_from(&mut buf).await.unwrap();
                // Un datagrama ajeno (la sonda de 1 byte de `receives_ipv4` de otro hub que cayó en este puerto) no mata el servidor.
                let Ok(message) = wire::parse(&buf[..n]) else {
                    continue;
                };
                let response = match message {
                    wire::Message::CookieReq { .. } => {
                        // Agotar deliberadamente los tres intentos de la apertura inicial.
                        if observed.fetch_add(1, Ordering::SeqCst) < 3 {
                            continue;
                        }
                        wire::encode_cookie(&[17; 16], &cookies.cookie(src, unix_now()))
                    }
                    wire::Message::Alloc {
                        relay_id,
                        cookie,
                        ts,
                        token,
                        sig,
                    } => {
                        assert!(cookies.verify(src, &cookie, unix_now()));
                        assert!(ts.abs_diff(unix_now()) <= 30);
                        let parsed = wire::RelayToken::parse(token).unwrap();
                        parsed
                            .verify(
                                &[atenea_one_identity::signing_key([3; 32])
                                    .verifying_key()
                                    .to_bytes()],
                                unix_now(),
                            )
                            .unwrap();
                        assert!(wire::verify_alloc(
                            &parsed.src_identity_pub,
                            &relay_id,
                            &cookie,
                            ts,
                            token,
                            &sig
                        ));
                        wire::encode_alloc_ok(77, 120, true)
                    }
                    wire::Message::Ping { alloc_id, nonce } => {
                        wire::encode_ping(alloc_id, nonce, true)
                    }
                    _ => panic!("unexpected initial relay message"),
                };
                socket.send_to(&response, src).await.unwrap();
            }
        });
        // Regresión del intermitente de CI: un datagrama ajeno de 1 byte, como la sonda de `receives_ipv4` de otro hub
        // al que macOS dio este mismo puerto, ni mata al servidor ni cuenta como petición de cookie.
        std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .send_to(&[0], endpoint.as_str())
            .unwrap();
        let mut l = lab();
        l.a.on_tun(&v4(1, 2, b"demanda"), l.now, l.unix);
        l.now += SUSPECT_AFTER;
        l.a.on_tick(l.now, l.unix);
        assert_eq!(l.a.take_relay_requests(l.now), vec![[2; 16]]);
        let identity = atenea_one_identity::signing_key([42; 32]);
        let token = wire::RelayToken::issue(
            &atenea_one_identity::signing_key([3; 32]),
            [17; 16],
            NET,
            [1; 16],
            [2; 16],
            identity.verifying_key().to_bytes(),
            unix_now().saturating_sub(1),
            unix_now() + 300,
            [4; 8],
        )
        .encode();
        let grant = RelayEndpoint {
            relay_id: [17; 16],
            token: base64::engine::general_purpose::STANDARD.encode(token),
            name: "loss".into(),
            udp: Some(endpoint),
            tls: None,
            tls_name: None,
        };
        let (client, mut events) = RelayClient::new(Default::default(), identity, [1; 16], NET);
        client.open([2; 16], vec![grant.clone()]);
        let down = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(down, RelayEvent::Down { .. }), "{down:?}");
        assert_eq!(
            client.status().entries[0].last_error.as_deref(),
            Some("udp_timeout")
        );
        assert_eq!(cookie_requests.load(Ordering::SeqCst), 3);
        l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, false, l.now);
        l.now += RELAY_REQUEST_INTERVAL;
        l.a.on_tick(l.now, l.unix);
        assert_eq!(l.a.take_relay_requests(l.now), vec![[2; 16]]);
        client.open([2; 16], vec![grant]);
        let ready = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(ready, RelayEvent::Ready { .. }),
            "{ready:?}; {:?}",
            client.status()
        );
        l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, true, l.now);
        assert!(l.a.peers[0].stat[PathKind::RelayUdp.idx()].ready);
        assert_eq!(l.a.counters.0["relay_requests"], 2);
        assert_eq!(l.a.counters.0["relay_down"], 1);
        assert_eq!(l.a.counters.0["relay_ready"], 1);
        assert!((4..=6).contains(&cookie_requests.load(Ordering::SeqCst)));
        server.abort();
    }

    #[test]
    fn relay_handshake_retries_after_the_first_datagrams_are_lost() {
        let mut l = lab();
        l.direct_ok = false;
        // Se pierden los mensajes iniciales, incluso los enviados al abrir el relay.
        l.a.on_tun(&v4(1, 2, b"a"), l.now, l.unix);
        l.b.on_tun(&v4(2, 1, b"b"), l.now, l.unix);
        l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, true, l.now);
        l.b.set_relay_ready(&[1; 16], [17; 16], RelayKind::Udp, true, l.now);
        run(&mut l, 3);
        assert_eq!(l.a.peers[0].path_name(l.now), "relay-udp");
        assert_eq!(l.b.peers[0].path_name(l.now), "relay-udp");
    }

    #[test]
    fn path_switches_to_relay_and_back_with_hysteresis() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let (ra, rb) = (
            l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, true, l.now),
            l.b.set_relay_ready(&[1; 16], [17; 16], RelayKind::Udp, true, l.now),
        );
        pump(&mut l, ra, rb);
        run(&mut l, 10);
        assert_eq!(l.a.peers[0].active, PathKind::Direct);
        // El directo deja de llegar: se pasa al relay en menos de 10 s sin perder la sesión.
        l.direct_ok = false;
        run(&mut l, 10);
        assert_eq!(l.a.peers[0].active, PathKind::RelayUdp);
        assert_eq!(l.b.peers[0].active, PathKind::RelayUdp);
        let out = l.a.on_tun(&v4(1, 2, b"por relay"), l.now, l.unix);
        let (_, tun_b) = pump(&mut l, out, vec![]);
        assert_eq!(tun_b, vec![v4(1, 2, b"por relay")]);
        assert_eq!(l.a.counters.0["handshakes_initiator"], 1, "misma sesión");
        // Vuelve el directo: no se regresa de inmediato (histéresis de 5 s).
        l.direct_ok = true;
        run(&mut l, 2);
        let early = l.a.peers[0].active;
        run(&mut l, 20);
        assert_eq!(early, PathKind::RelayUdp);
        assert_eq!(l.a.peers[0].active, PathKind::Direct);
        assert_eq!(l.a.counters.0["path_switches"], 2);
    }
    fn require_cookie(l: &mut Lab) {
        l.b.cookie_load = LoadWindow::new(l.now, std::num::NonZeroU32::new(1).unwrap());
        let dg = garbage_init(0, &l.b.keys.public);
        assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
    }

    fn reply_for(init: &[u8], public: &[u8; 32], value: &[u8; 16]) -> Vec<u8> {
        let Packet::Init { sender_index, .. } = proto::parse(init).unwrap() else {
            panic!()
        };
        cookie::seal_reply(
            sender_index,
            public,
            init[114..130].try_into().unwrap(),
            value,
        )
        .unwrap()
        .to_vec()
    }

    #[test]
    fn invalid_mac1_never_spends_dh_or_origin_state() {
        let mut l = lab();
        l.b.cookie_load = LoadWindow::new(l.now, std::num::NonZeroU32::new(1).unwrap());
        let mut dg = garbage_init(1, &l.b.keys.public);
        dg[114] ^= 1;
        for n in 1..=200 {
            assert!(
                l.b.on_udp(SocketAddr::from(([198, 51, 100, n], 9)), &dg, l.now, l.unix)
                    .is_empty()
            );
        }
        assert_eq!(l.b.limiter.tokens, INIT_RATE);
        assert_eq!(l.b.peers[0].init_limiter.tokens, PEER_INIT_BURST);
        assert!(l.b.origins.is_empty());
        assert!(l.b.cookie_origins.is_empty());
        assert!(!l.b.counters.0.contains_key("rx_init_invalid"));
        let good = garbage_init(2, &l.b.keys.public);
        assert!(l.b.on_udp(ep(A_EP), &good, l.now, l.unix).is_empty());
        assert_eq!(
            l.b.counters.0["rx_init_invalid"], 1,
            "bad MAC1 did not advance load"
        );
    }

    #[test]
    fn cookie_threshold_and_monotonic_window_boundary() {
        let mut l = lab();
        l.b.cookie_load = LoadWindow::new(l.now, std::num::NonZeroU32::new(2).unwrap());
        let dg = garbage_init(1, &l.b.keys.public);
        for _ in 0..2 {
            assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
        }
        let reply = udp_of(&l.b.on_udp(ep(A_EP), &dg, l.now, l.unix + 20));
        assert!(matches!(
            proto::parse(&reply[0].1),
            Ok(Packet::CookieReply { .. })
        ));
        assert_eq!(l.b.counters.0["rx_init_invalid"], 2);
        assert_eq!(l.b.peers[0].init_limiter.tokens, PEER_INIT_BURST - 2.0);
        assert_eq!(
            udp_of(&l.b.on_udp(ep(A_EP), &dg, l.now + Duration::from_millis(999), l.unix)).len(),
            1
        );
        assert!(
            l.b.on_udp(ep(A_EP), &dg, l.now + Duration::from_secs(1), l.unix)
                .is_empty()
        );
        assert_eq!(l.b.counters.0["rx_init_invalid"], 3);
    }

    #[test]
    fn cookie_challenge_flood_preserves_unknown_dh_budget() {
        let mut l = lab();
        require_cookie(&mut l);
        let dg = garbage_init(1, &l.b.keys.public);
        for n in 0..1000u32 {
            let from = SocketAddr::from(([198, 51, (n / 250) as u8, (n % 250 + 1) as u8], 9));
            l.b.on_udp(from, &dg, l.now, l.unix);
        }
        assert_eq!(l.b.limiter.tokens, INIT_RATE);
        assert!(l.b.origins.is_empty());
        assert_eq!(l.b.counters.0["rx_init_invalid"], 1);
        assert!(l.b.peers[0].next.is_none());
        let first = udp_of(&l.a.on_tun(&v4(1, 2, b"cookie"), l.now, l.unix));
        // Give the independent reply bucket time to refill, without changing Unix time.
        l.now += Duration::from_millis(100);
        let challenge = udp_of(&l.b.on_udp(ep(A_EP), &first[0].1, l.now, l.unix));
        let retry = l.a.on_udp(ep(B_EP), &challenge[0].1, l.now, l.unix);
        let (_, delivered) = pump(&mut l, retry, vec![]);
        assert_eq!(delivered, vec![v4(1, 2, b"cookie")]);
    }

    #[test]
    fn cookie_reply_quotas_and_bounded_table_recover() {
        let mut l = lab();
        require_cookie(&mut l);
        let dg = garbage_init(1, &l.b.keys.public);
        let mut emitted = 0;
        for port in 1..=30 {
            emitted +=
                l.b.on_udp(
                    SocketAddr::from(([198, 51, 100, 1], port)),
                    &dg,
                    l.now,
                    l.unix,
                )
                .len();
        }
        assert_eq!(emitted, 20, "ports share the IP quota");
        for n in 2..=100 {
            emitted +=
                l.b.on_udp(SocketAddr::from(([198, 51, 100, n], 9)), &dg, l.now, l.unix)
                    .len();
        }
        assert_eq!(emitted, 100, "global burst");
        l.b.cookie_origins.clear();
        for n in 0..4096u32 {
            let source = Source::direct(SocketAddr::from((
                [203, (n / 256) as u8, (n % 256) as u8, 1],
                0,
            )))
            .unwrap();
            let mut limiter = Limiter::new(20.0, 20.0);
            assert!(limiter.allow(l.now));
            l.b.cookie_origins.insert(source, limiter);
        }
        assert!(
            l.b.on_udp(ep("198.18.0.1:9"), &dg, l.now, l.unix)
                .is_empty()
        );
        assert_eq!(l.b.cookie_origins.len(), 4096);
        l.now += Duration::from_millis(100);
        assert_eq!(l.b.on_udp(ep("198.18.0.1:9"), &dg, l.now, l.unix).len(), 1);
        assert!(l.b.cookie_origins.len() < 4096);
        assert_eq!(l.b.limiter.tokens, INIT_RATE);
    }

    #[test]
    fn cookie_retry_preserves_init_route_and_unhealthy_state() {
        let mut l = lab();
        require_cookie(&mut l);
        let first = udp_of(&l.a.on_tun(&v4(1, 2, b"pending"), l.now, l.unix));
        let started = l.a.peers[0].pending.as_ref().unwrap().1;
        let next_at = l.a.peers[0].probe.as_ref().unwrap().next_at;
        let challenge = udp_of(&l.b.on_udp(ep(A_EP), &first[0].1, l.now, l.unix));
        assert!(l.b.peers[0].next.is_none());
        let retry = udp_of(&l.a.on_udp(ep(B_EP), &challenge[0].1, l.now, l.unix));
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].0, first[0].0);
        assert_eq!(retry[0].1[..130], first[0].1[..130]);
        assert_ne!(retry[0].1[130..], [0; 16]);
        let p = &l.a.peers[0];
        assert_eq!(p.pending.as_ref().unwrap().1, started);
        assert_eq!(p.probe.as_ref().unwrap().next_at, next_at);
        assert!(p.current.is_none());
        assert!(p.endpoint.is_none());
        assert!(
            p.stat
                .iter()
                .all(|s| s.last_rx.is_none() && s.healthy_since.is_none())
        );
        assert!(
            l.a.on_udp(ep(B_EP), &challenge[0].1, l.now, l.unix)
                .is_empty()
        );
        let out = l.b.on_udp(ep(A_EP), &retry[0].1, l.now, l.unix);
        let (_, delivered) = pump(&mut l, vec![], out);
        assert_eq!(delivered, vec![v4(1, 2, b"pending")]);
        assert!(
            l.a.on_udp(ep(B_EP), &challenge[0].1, l.now, l.unix)
                .is_empty()
        );
    }

    #[test]
    fn malicious_cookie_replies_do_not_cancel_pending_or_clear_cache() {
        let mut l = lab();
        let first = udp_of(&l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix));
        let reply = reply_for(&first[0].1, &l.b.keys.public, &[9; 16]);
        assert_eq!(l.a.on_udp(ep(B_EP), &reply, l.now, l.unix).len(), 1);
        let index = l.a.peers[0].pending.as_ref().unwrap().0.local_index();
        let mut bad_tag = reply.clone();
        *bad_tag.last_mut().unwrap() ^= 1;
        let mut unknown = reply.clone();
        unknown[2..6].copy_from_slice(&index.wrapping_add(1).to_be_bytes());
        for (from, dg) in [
            (ep(B_EP), bad_tag),
            (ep(B_EP), unknown),
            (ep("192.0.2.99:9"), reply.clone()),
        ] {
            assert!(l.a.on_udp(from, &dg, l.now, l.unix).is_empty());
            assert_eq!(
                l.a.peers[0].pending.as_ref().unwrap().0.local_index(),
                index
            );
            assert_eq!(l.a.peers[0].cookies.len(), 1);
            assert!(l.a.peers[0].endpoint.is_none());
        }
        assert!(
            l.a.on_relay_rx(&[2; 16], [17; 16], RelayKind::Udp, &reply, l.now, l.unix)
                .is_empty()
        );
        let (_, delivered) = pump(&mut l, vec![Out::Udp(ep(B_EP), first[0].1.clone())], vec![]);
        assert_eq!(
            delivered.len(),
            1,
            "valid Noise response still completes the original attempt"
        );
    }

    #[test]
    fn cookie_retries_obey_candidate_send_and_attempt_budgets() {
        let mut l = lab();
        let first = udp_of(&l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix));
        let reply = reply_for(&first[0].1, &l.b.keys.public, &[9; 16]);
        let mut sends = 1;
        for _ in 0..39 {
            sends += udp_of(&l.a.on_udp(ep(B_EP), &reply, l.now, l.unix)).len();
            assert!(l.a.on_udp(ep(B_EP), &reply, l.now, l.unix).is_empty());
            l.now += Duration::from_millis(250);
            sends += udp_of(&l.a.on_tick(l.now, l.unix)).len();
        }
        assert!(sends <= 12, "{sends} sends exceeded per-candidate budget");
        assert_eq!(
            l.a.peers[0].pending.as_ref().unwrap().1 + PROBE_WINDOW,
            l.now + Duration::from_millis(250)
        );
        l.now += Duration::from_millis(250);
        assert!(l.a.on_udp(ep(B_EP), &reply, l.now, l.unix).is_empty());
        l.a.on_tick(l.now, l.unix);
        assert!(l.a.peers[0].pending.is_none());
        assert_eq!(l.a.counters.0["probe_failed"], 1);
    }

    #[test]
    fn candidate_cookies_are_isolated_and_nat_rebind_is_challenged() {
        let mut l = lab();
        require_cookie(&mut l);
        let first = udp_of(&l.a.on_peer_candidates(
            &[2; 16],
            vec![ep(B_EP), ep("192.0.2.3:51820")],
            l.now,
            l.unix,
        ));
        let challenge = udp_of(&l.b.on_udp(ep(A_EP), &first[0].1, l.now, l.unix));
        let retry = udp_of(&l.a.on_udp(ep(B_EP), &challenge[0].1, l.now, l.unix));
        assert_eq!(retry.len(), 1);
        let peer = &mut l.a.peers[0];
        let other = peer
            .send_init(
                Via::Direct(ep("192.0.2.3:51820")),
                &NET,
                &[1; 16],
                l.now,
                false,
            )
            .unwrap();
        assert_eq!(udp_of(&[other])[0].1[130..], [0; 16]);
        let rebound = ep("192.0.2.1:51821");
        let rebound_challenge = udp_of(&l.b.on_udp(rebound, &retry[0].1, l.now, l.unix));
        assert!(matches!(
            proto::parse(&rebound_challenge[0].1),
            Ok(Packet::CookieReply { .. })
        ));
        assert!(
            l.b.peers[0].next.is_none(),
            "old-port cookie cannot reach DH"
        );
        let rebound_retry = udp_of(&l.a.on_udp(ep(B_EP), &rebound_challenge[0].1, l.now, l.unix));
        assert!(rebound_retry.is_empty(), "one cookie retry per round");
        l.now = l.a.peers[0].probe.as_ref().unwrap().next_at;
        let next = udp_of(&l.a.on_tick(l.now, l.unix));
        let dg = &next.iter().find(|(addr, _)| *addr == ep(B_EP)).unwrap().1;
        require_cookie(&mut l);
        assert_eq!(l.b.on_udp(rebound, dg, l.now, l.unix).len(), 1);
        assert!(
            l.b.peers[0].next.is_some(),
            "new-port cookie allows the unchanged Noise INIT"
        );
    }

    #[test]
    fn engine_cookie_rotation_accepts_previous_then_expires_it() {
        for skipped in [false, true] {
            let mut l = lab();
            l.b.cookie_secrets = Some(CookieSecrets::new(l.now).unwrap());
            let source = Source::direct(ep("198.51.100.9:9")).unwrap();
            let value = l.b.cookie_secrets.as_ref().unwrap().cookie(&source);
            let dg = cookie::encode_init(
                1,
                &[0; proto::NOISE_MSG1_LEN],
                &l.b.keys.public,
                Some(&value),
            )
            .unwrap();
            l.now += cookie::COOKIE_TTL * if skipped { 2 } else { 1 };
            require_cookie(&mut l);
            let out = l.b.on_udp(ep("198.51.100.9:9"), &dg, l.now, l.unix);
            if skipped {
                assert!(matches!(
                    proto::parse(&udp_of(&out)[0].1),
                    Ok(Packet::CookieReply { .. })
                ));
                assert!(l.b.origins.is_empty());
            } else {
                assert!(out.is_empty());
                assert_eq!(l.b.counters.0["rx_init_invalid"], 2);
                l.now += cookie::COOKIE_TTL;
                require_cookie(&mut l);
                let out = udp_of(&l.b.on_udp(ep("198.51.100.9:9"), &dg, l.now, l.unix));
                assert!(matches!(
                    proto::parse(&out[0].1),
                    Ok(Packet::CookieReply { .. })
                ));
                assert_eq!(l.b.counters.0["rx_init_invalid"], 3);
            }
        }
    }

    #[test]
    fn relay_cookie_is_bound_to_id_direction_and_pending_transport() {
        let mut l = lab();
        require_cookie(&mut l);
        l.a.on_tun(&v4(1, 2, b"relay-cookie"), l.now, l.unix);
        let sent =
            l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, true, l.now);
        let init = sent
            .iter()
            .find_map(|o| match o {
                Out::Relay {
                    relay_id,
                    kind: RelayKind::Udp,
                    dg,
                    ..
                } => {
                    assert_eq!(*relay_id, [17; 16]);
                    Some(dg.clone())
                }
                _ => None,
            })
            .unwrap();
        let challenge =
            l.b.on_relay_rx(&[1; 16], [17; 16], RelayKind::Udp, &init, l.now, l.unix);
        let Out::Relay {
            relay_id,
            dg: reply,
            ..
        } = &challenge[0]
        else {
            panic!()
        };
        assert_eq!(*relay_id, [17; 16]);
        for (peer, id, kind) in [
            ([2; 16], [18; 16], RelayKind::Udp),
            ([2; 16], [17; 16], RelayKind::Tls),
            ([3; 16], [17; 16], RelayKind::Udp),
        ] {
            assert!(
                l.a.on_relay_rx(&peer, id, kind, reply, l.now, l.unix)
                    .is_empty()
            );
            assert!(l.a.peers[0].pending.is_some());
            assert!(l.a.peers[0].cookies.is_empty());
        }
        let retry =
            l.a.on_relay_rx(&[2; 16], [17; 16], RelayKind::Udp, reply, l.now, l.unix);
        let Out::Relay { relay_id, dg, .. } = &retry[0] else {
            panic!()
        };
        assert_eq!(*relay_id, [17; 16]);
        assert_eq!(dg[..130], init[..130]);
        assert!(l.a.peers[0].stat.iter().all(|s| s.last_rx.is_none()));
        let wrong =
            l.b.on_relay_rx(&[1; 16], [18; 16], RelayKind::Udp, dg, l.now, l.unix);
        let Out::Relay {
            dg: wrong_reply, ..
        } = &wrong[0]
        else {
            panic!()
        };
        assert!(matches!(
            proto::parse(wrong_reply),
            Ok(Packet::CookieReply { .. })
        ));
        assert!(l.b.peers[0].next.is_none());
        let accepted =
            l.b.on_relay_rx(&[1; 16], [17; 16], RelayKind::Udp, dg, l.now, l.unix);
        let Out::Relay { dg: response, .. } = &accepted[0] else {
            panic!()
        };
        assert!(matches!(proto::parse(response), Ok(Packet::Resp { .. })));
        assert!(l.b.peers[0].next.is_some());
    }

    #[test]
    fn configured_cookie_reservations_complete_under_unknown_load_direct_and_relay() {
        for relay in [false, true] {
            let mut l = lab();
            require_cookie(&mut l);
            let init = garbage_init(99, &l.b.keys.public);
            let start = l.now;
            for n in 0..50_000u32 {
                let now = start + Duration::from_micros(u64::from(n) * 20);
                let from = SocketAddr::from(([203, (n / 256) as u8, (n % 256) as u8, 1], 9));
                l.b.on_udp(from, &init, now, l.unix);
            }
            l.now = start + Duration::from_micros(999_980);
            assert!(l.b.cookie_global.tokens < 1.0);
            assert_eq!(l.b.peers[0].cookie_limiter.tokens, 4.0);
            assert_eq!(l.b.limiter.tokens, INIT_RATE);
            if relay {
                l.direct_ok = false;
                l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, true, l.now);
                l.b.set_relay_ready(&[1; 16], [17; 16], RelayKind::Udp, true, l.now);
            }
            let pkt = v4(1, 2, b"reserva");
            let initial = l.a.on_tun(&pkt, l.now, l.unix);
            let challenge = if relay {
                let dg = initial
                    .iter()
                    .find_map(|o| match o {
                        Out::Relay { dg, .. } => Some(dg),
                        _ => None,
                    })
                    .unwrap();
                l.b.on_relay_rx(&[1; 16], [17; 16], RelayKind::Udp, dg, l.now, l.unix)
            } else {
                l.b.on_udp(ep(A_EP), &udp_of(&initial)[0].1, l.now, l.unix)
            };
            assert_eq!(
                challenge.len(),
                1,
                "el cupo desconocido no consume la reserva"
            );
            let (_, delivered) = pump(&mut l, vec![], challenge);
            assert_eq!(delivered, vec![pkt]);
            assert!(l.a.peers[0].current.is_some());
            assert!(l.b.peers[0].current.is_some());
        }
    }

    #[test]
    fn configured_cookie_reservations_isolate_peers_unknowns_and_refill() {
        let mut l = lab();
        let mut cfg = l.cfg_b.clone();
        cfg.peers.push(CfgPeer {
            device_id: [3; 16],
            noise_pubkey: StaticKeypair::generate().public,
            addrs: vec![ip("10.77.0.3")],
            endpoints: vec![ep("198.51.100.33:3333")],
            routes: vec![],
        });
        l.b.apply_config(&cfg);
        require_cookie(&mut l);
        let dg = garbage_init(99, &l.b.keys.public);
        for n in 0..50u32 {
            let out = l.b.on_udp(ep(A_EP), &dg, l.now, l.unix);
            assert_eq!(out.len(), usize::from(n < 4));
        }
        assert_eq!(l.b.cookie_global.tokens, 100.0);
        assert!(l.b.cookie_origins.is_empty());
        assert_eq!(l.b.peers[0].cookie_limiter.tokens, 0.0);
        assert_eq!(l.b.peers[1].cookie_limiter.tokens, 4.0);
        assert_eq!(
            l.b.on_udp(ep("198.51.100.33:3333"), &dg, l.now, l.unix)
                .len(),
            1
        );
        let before = l.b.peers[1].cookie_limiter.tokens;
        // Mismo host, otro puerto: no acredita un endpoint configurado.
        let mut other_port = ep(A_EP);
        other_port.set_port(other_port.port() + 1);
        assert_eq!(l.b.on_udp(other_port, &dg, l.now, l.unix).len(), 1);
        assert_eq!(l.b.cookie_global.tokens, 99.0);
        assert_eq!(l.b.peers[0].cookie_limiter.tokens, 0.0);
        assert_eq!(l.b.peers[1].cookie_limiter.tokens, before);
        l.b.peers[0].endpoint = Some(ep("198.51.100.44:4444"));
        l.b.peers[0].candidates.push(ep("198.51.100.55:5555"));
        for from in [
            ep("198.51.100.44:4444"),
            ep("198.51.100.55:5555"),
            crate::net::to_wire(ep(A_EP), true).unwrap(),
        ] {
            assert!(l.b.on_udp(from, &dg, l.now, l.unix).is_empty());
        }
        for kind in [RelayKind::Udp, RelayKind::Tls] {
            assert!(
                l.b.on_relay_rx(&[1; 16], [17; 16], kind, &dg, l.now, l.unix)
                    .is_empty()
            );
        }
        assert_eq!(l.b.cookie_global.tokens, 99.0);
        assert_eq!(
            l.b.on_relay_rx(&[3; 16], [17; 16], RelayKind::Udp, &dg, l.now, l.unix)
                .len(),
            1
        );
        l.now += Duration::from_millis(499);
        assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
        l.now += Duration::from_millis(1);
        assert_eq!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).len(), 1);
        assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
        l.now += Duration::from_millis(500);
        // La ventana de carga también avanza: preparar su primer INIT sin gastar la reserva.
        l.b.on_udp(ep("203.0.113.1:9"), &dg, l.now, l.unix);
        assert_eq!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).len(), 1);
    }

    #[test]
    fn cookie_counters_record_only_the_corresponding_events_in_status() {
        fn count(e: &Engine, name: &str) -> u64 {
            e.counters.0.get(name).copied().unwrap_or(0)
        }
        let mut l = lab();
        require_cookie(&mut l);
        let first = udp_of(&l.a.on_tun(&v4(1, 2, b"contadores"), l.now, l.unix));
        let init = &first[0].1;
        let challenge = udp_of(&l.b.on_udp(ep(A_EP), init, l.now, l.unix));
        assert_eq!(count(&l.b, "init_challenged"), 1);
        assert_eq!(count(&l.b, "tx_cookie_reply"), 1);
        assert_eq!(count(&l.b, "mac2_accepted"), 0);
        for _ in 0..4 {
            l.b.on_udp(ep(A_EP), init, l.now, l.unix);
        }
        assert_eq!(count(&l.b, "init_challenged"), 5);
        assert_eq!(count(&l.b, "tx_cookie_reply"), 4);
        assert_eq!(count(&l.b, "cookie_reply_ratelimited"), 1);
        assert_eq!(count(&l.b, "cookie_reply_ratelimited_peer"), 1);
        assert_eq!(count(&l.b, "cookie_reply_ratelimited_unknown"), 0);
        for n in 0..101u8 {
            l.b.on_udp(SocketAddr::from(([203, 0, 113, n], 9)), init, l.now, l.unix);
        }
        assert_eq!(count(&l.b, "init_challenged"), 106);
        assert_eq!(count(&l.b, "tx_cookie_reply"), 104);
        assert_eq!(count(&l.b, "cookie_reply_ratelimited"), 2);
        assert_eq!(count(&l.b, "cookie_reply_ratelimited_peer"), 1);
        assert_eq!(count(&l.b, "cookie_reply_ratelimited_unknown"), 1);
        let mut bad_init = init.clone();
        bad_init[114] ^= 1;
        l.b.on_udp(ep(A_EP), &bad_init, l.now, l.unix);
        assert_eq!(count(&l.b, "init_challenged"), 106);
        assert_eq!(count(&l.b, "tx_cookie_reply"), 104);
        let reply = &challenge[0].1;
        let mut bad_reply = reply.clone();
        bad_reply[61] ^= 1;
        assert!(l.a.on_udp(ep(B_EP), &bad_reply, l.now, l.unix).is_empty());
        let unknown = proto::encode_cookie_reply(0, &[0; 24], &[0; 32]);
        assert!(l.a.on_udp(ep(B_EP), &unknown, l.now, l.unix).is_empty());
        assert_eq!(count(&l.a, "rx_cookie_reply_invalid"), 2);
        assert_eq!(count(&l.a, "rx_cookie_reply"), 0);
        let retry = udp_of(&l.a.on_udp(ep(B_EP), reply, l.now, l.unix));
        assert_eq!(count(&l.a, "rx_cookie_reply"), 1);
        assert_eq!(count(&l.a, "rx_cookie_reply_invalid"), 2);
        let mut bad_mac2 = retry[0].1.clone();
        bad_mac2[130] ^= 1;
        assert!(l.b.on_udp(ep(A_EP), &bad_mac2, l.now, l.unix).is_empty());
        assert_eq!(count(&l.b, "mac2_accepted"), 0);
        let response = l.b.on_udp(ep(A_EP), &retry[0].1, l.now, l.unix);
        assert_eq!(count(&l.b, "mac2_accepted"), 1);
        assert_eq!(count(&l.b, "init_challenged"), 107);
        assert_eq!(count(&l.b, "tx_cookie_reply"), 104);
        pump(&mut l, vec![], response);
        assert!(l.a.on_udp(ep(B_EP), reply, l.now, l.unix).is_empty());
        assert_eq!(count(&l.a, "rx_cookie_reply"), 1);
        assert_eq!(count(&l.a, "rx_cookie_reply_invalid"), 3);
        assert!(
            l.a.on_udp(ep(B_EP), &reply[..reply.len() - 1], l.now, l.unix)
                .is_empty()
        );
        assert_eq!(count(&l.a, "rx_cookie_reply_invalid"), 4);
        let snapshot = serde_json::to_value(l.b.status(l.now, l.unix)).unwrap();
        for (name, expected) in [
            ("tx_cookie_reply", 104),
            ("init_challenged", 107),
            ("cookie_reply_ratelimited", 3),
            ("cookie_reply_ratelimited_peer", 2),
            ("cookie_reply_ratelimited_unknown", 1),
            ("mac2_accepted", 1),
        ] {
            assert_eq!(snapshot["counters"][name], expected);
        }
        let snapshot = serde_json::to_value(l.a.status(l.now, l.unix)).unwrap();
        assert_eq!(snapshot["counters"]["rx_cookie_reply"], 1);
        assert_eq!(snapshot["counters"]["rx_cookie_reply_invalid"], 4);
    }

    #[test]
    fn peer_status_exposes_probe_and_optional_role() {
        let mut l = without_static_endpoints();
        let before = serde_json::to_value(l.a.status(l.now, l.unix)).unwrap();
        assert!(before["peers"][0].get("role").is_none());
        assert_eq!(
            before["peers"][0]["probe"],
            serde_json::json!({
                "failures": 0, "hold_secs": null, "relay_wanted": false
            })
        );
        l.a.peers[0].probe_failures = 2;
        l.a.peers[0].hold_until = Some(l.now + Duration::from_secs(20));
        l.a.peers[0].relay_wanted = true;
        let after = serde_json::to_value(l.a.status(l.now, l.unix)).unwrap();
        assert_eq!(
            after["peers"][0]["probe"],
            serde_json::json!({
                "failures": 2, "hold_secs": 20, "relay_wanted": true
            })
        );
        let expired =
            serde_json::to_value(l.a.status(l.now + Duration::from_secs(21), l.unix)).unwrap();
        assert!(expired["peers"][0]["probe"]["hold_secs"].is_null());
    }

    #[test]
    fn display_names_reach_the_status_without_touching_identity() {
        let mut l = lab();
        let before = serde_json::to_value(l.a.status(l.now, l.unix)).unwrap();
        assert!(before["peers"][0]["name"].is_null() && before["hostname"].is_null());
        let names = HashMap::from([
            ([2; 16], "el otro".to_string()),
            ([9; 16], "sin par".to_string()),
        ]);
        l.a.set_metadata(
            Some("este equipo".into()),
            crate::sync::PeerMetadata {
                names,
                roles: HashMap::from([([2; 16], "server")]),
                services: HashMap::from([(
                    [2; 16],
                    vec![crate::services::PeerService {
                        port: 8443,
                        proto: crate::services::Proto::Tcp,
                        scheme: crate::services::Scheme::Https,
                        label: Some("panel".into()),
                    }],
                )]),
                versions: HashMap::from([(
                    [2; 16],
                    crate::versions::PeerVersions {
                        list: vec![crate::versions::ComponentVersion {
                            component: crate::versions::Component::Desktop,
                            version: "0.1.31".into(),
                            commit: "dfe72ae".into(),
                        }],
                        at: "2026-11-16T10:20:30Z".into(),
                    },
                )]),
            },
        );
        let after = serde_json::to_value(l.a.status(l.now, l.unix)).unwrap();
        assert_eq!(after["hostname"], "este equipo");
        assert_eq!(after["peers"][0]["name"], "el otro");
        assert_eq!(after["peers"][0]["role"], "server");
        assert_eq!(
            after["peers"][0]["services"],
            serde_json::json!([{"port":8443,"proto":"tcp","scheme":"https","label":"panel"}])
        );
        assert_eq!(before["peers"][0]["services"], serde_json::json!([]));
        // Un nombre sin par en la configuración no crea pares ni cambia claves.
        assert_eq!(after["peers"].as_array().unwrap().len(), 1);
        assert_eq!(
            after["peers"][0]["public_key"],
            before["peers"][0]["public_key"]
        );
        assert_eq!(
            after["peers"][0]["versions"],
            serde_json::json!([{"component":"desktop","version":"0.1.31","commit":"dfe72ae"}])
        );
        assert_eq!(after["peers"][0]["versions_at"], "2026-11-16T10:20:30Z");
        // Un par que nunca informó queda «sin informar»: lista vacía y fecha nula, distinto de «sin componentes».
        assert_eq!(before["peers"][0]["versions"], serde_json::json!([]));
        assert!(before["peers"][0]["versions_at"].is_null());
        // Las versiones propias son `null` hasta la primera detección y después la lista, aunque sea vacía.
        assert!(before["versions"].is_null());
        l.a.set_versions(vec![]);
        assert_eq!(
            serde_json::to_value(l.a.status(l.now, l.unix)).unwrap()["versions"],
            serde_json::json!([])
        );
    }

    #[test]
    fn mac2_counter_counts_valid_mac_without_load_but_not_zero_or_invalid() {
        let mut l = lab();
        let source = Source::direct(ep(A_EP)).unwrap();
        let value = l.b.cookie_secrets.as_ref().unwrap().cookie(&source);
        let noise = [0; proto::NOISE_MSG1_LEN];
        for cookie in [None, Some(&[9; 16]), Some(&*value)] {
            let dg = cookie::encode_init(9, &noise, &l.b.keys.public, cookie).unwrap();
            assert!(l.b.on_udp(ep(A_EP), &dg, l.now, l.unix).is_empty());
        }
        assert_eq!(l.b.counters.0["mac2_accepted"], 1);
        assert!(!l.b.counters.0.contains_key("init_challenged"));
        assert!(!l.b.counters.0.contains_key("tx_cookie_reply"));
    }

    /// El directo es sano todo el tiempo y el tráfico llega a ráfagas con silencios de 2 a 40 s. El par contesta a los `reply_ms`
    /// y el relay tarda `relay_ms` en estar listo en ambos lados, como lo pide el runtime ante la sospecha. Devuelve cuántos
    /// cambios de camino hicieron los dos extremos: con un directo que nunca falla, ninguno.
    fn path_switches_with_a_healthy_direct(reply_ms: u64, relay_ms: u64, hours: u64) -> u64 {
        let mut l = lab();
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let mut next_burst = 5_000u64;
        let mut reply_at: Option<u64> = None;
        let mut relay_at: Option<u64> = None;
        let total_ms = hours * 3600 * 1000;
        let mut elapsed = 0u64;
        while elapsed < total_ms {
            l.now += Duration::from_millis(50);
            elapsed += 50;
            if elapsed.is_multiple_of(1000) {
                l.unix += 1;
            }
            if elapsed >= next_burst {
                let out = l.a.on_tun(&v4(1, 2, b"dato"), l.now, l.unix);
                pump(&mut l, out, vec![]);
                reply_at = Some(elapsed + reply_ms);
                next_burst = elapsed + 2_000 + rnd(38_000);
            }
            if reply_at.is_some_and(|t| elapsed >= t) {
                reply_at = None;
                let out = l.b.on_tun(&v4(2, 1, b"ack"), l.now, l.unix);
                pump(&mut l, vec![], out);
            }
            let (oa, ob) = (l.a.on_tick(l.now, l.unix), l.b.on_tick(l.now, l.unix));
            pump(&mut l, oa, ob);
            let (ra, rb) = (
                l.a.take_relay_requests(l.now),
                l.b.take_relay_requests(l.now),
            );
            if (!ra.is_empty() || !rb.is_empty()) && relay_at.is_none() {
                relay_at = Some(elapsed + relay_ms);
            }
            if relay_at.is_some_and(|t| elapsed >= t) {
                relay_at = None;
                let (xa, xb) = (
                    l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, true, l.now),
                    l.b.set_relay_ready(&[1; 16], [17; 16], RelayKind::Udp, true, l.now),
                );
                pump(&mut l, xa, xb);
            }
            let _ = (
                l.a.take_relay_releases(l.now),
                l.b.take_relay_releases(l.now),
            );
            // El relay solo entrega mientras los dos extremos tienen abierta su asignación.
            l.relay_ok = l.a.peers[0].stat[1].ready && l.b.peers[0].stat[1].ready;
        }
        ["path_switches"]
            .iter()
            .map(|k| {
                l.a.counters.0.get(*k).copied().unwrap_or(0)
                    + l.b.counters.0.get(*k).copied().unwrap_or(0)
            })
            .sum()
    }

    /// Un directo sano pero inactivo no se abandona: con un solo camino el par emite un keepalive cada 15 s, más que la ventana de
    /// salud de 9 s, y un relay recién listo (por la sospecha de 4 s tras un silencio) parecía mejor que un directo «caído» antes
    /// de que llegase la respuesta. Y tampoco hacia un relay que el otro extremo ya soltó (cada extremo libera el suyo por su
    /// cuenta y quien lo suelta pasa a keepalive lento, de modo que el otro veía «sano» un relay sin asignación). Ocurría de 0,3 a
    /// 3 veces por hora según lo que tardase el par en contestar, ≥ 5 s en relay cada vez (RTT mayor y tope de caudal del relay).
    #[test]
    fn a_healthy_idle_direct_path_is_not_abandoned_when_a_relay_becomes_ready() {
        for reply_ms in [50, 150, 300, 1000] {
            assert_eq!(
                path_switches_with_a_healthy_direct(reply_ms, 100, 1),
                0,
                "el par contesta a los {reply_ms} ms"
            );
        }
    }

    /// La guarda anterior no retrasa una caída real: con datos sin respuesta, el directo que deja de llegar se abandona dentro de los
    /// 10 s aunque el relay lleve listo solo unos segundos.
    #[test]
    fn a_real_direct_failure_still_fails_over_in_time_with_a_recent_relay() {
        let mut l = lab();
        let out = l.a.on_tun(&v4(1, 2, b"x"), l.now, l.unix);
        pump(&mut l, out, vec![]);
        let (ra, rb) = (
            l.a.set_relay_ready(&[2; 16], [17; 16], RelayKind::Udp, true, l.now),
            l.b.set_relay_ready(&[1; 16], [17; 16], RelayKind::Udp, true, l.now),
        );
        pump(&mut l, ra, rb);
        run(&mut l, 3);
        assert_eq!(l.a.peers[0].active, PathKind::Direct);
        l.direct_ok = false;
        let mut switched_after = None;
        for step in 0..60u64 {
            l.now += Duration::from_millis(250);
            if step % 4 == 0 {
                let out = l.a.on_tun(&v4(1, 2, b"dato"), l.now, l.unix);
                pump(&mut l, out, vec![]);
            }
            let (oa, ob) = (l.a.on_tick(l.now, l.unix), l.b.on_tick(l.now, l.unix));
            pump(&mut l, oa, ob);
            if switched_after.is_none() && l.a.peers[0].active == PathKind::RelayUdp {
                switched_after = Some(step as f64 * 0.25);
            }
        }
        let secs = switched_after.expect("no pasó al relay");
        assert!(secs <= 10.0, "pasó al relay a los {secs} s");
    }

    use atenea_one_identity::{
        AgentState, IssuerCert, LocalKeys, MAX_V3_BODY_LEN, MAX_V3_PEERS, MAX_V3_RULES, SigningKey,
        issue_config, signing_key, verify_config,
    };

    /// Malla de escala de ADR-031: el equipo 1 tiene 499 pares aprobados y su par 0 es un agente real (B).
    const VECINOS: usize = 499;
    /// Par sin regla: la excepción que la conexión automática no puede anular.
    const EXCEPCION: usize = VECINOS - 1;
    const LOCAL: Ipv4Addr = Ipv4Addr::new(10, 77, 255, 254);
    /// Lease de la malla: dentro del máximo de una hora de una configuración (`MAX_CONFIG_VALIDITY_SECS`).
    const AHORA: u64 = 1_000_000;
    const INICIO: u64 = 999_940;
    const FIN: u64 = 1_002_000;
    const CERT_DESDE: u64 = 900_000;
    const CERT_HASTA: u64 = 2_000_000;

    fn id_local() -> DeviceId {
        u128::from(1u8).to_be_bytes()
    }

    fn id_par(i: usize) -> DeviceId {
        u128::from(2 + i as u64).to_be_bytes()
    }

    /// Dirección del túnel del par `i`; nunca coincide con la del equipo local.
    fn dir_par(i: usize) -> Ipv4Addr {
        Ipv4Addr::new(10, 77, (i / 250) as u8, (i % 250 + 1) as u8)
    }

    fn red_malla() -> Prefix {
        Prefix {
            addr: IpAddr::V4(Ipv4Addr::new(10, 77, 0, 0)),
            len: 16,
        }
    }

    fn regla(src: DeviceId, dst: DeviceId) -> Rule {
        Rule {
            src: Selector::Device(src),
            dst: Selector::Device(dst),
            proto: 0,
            port_min: 0,
            port_max: 0,
        }
    }

    /// Firma la configuración con el emisor y la verifica con las claves del equipo, como antes de aplicarla.
    fn firmar_y_verificar(
        mut cfg: DeviceConfig,
        local: LocalKeys,
        emisor: &SigningKey,
        cert: &IssuerCert,
        raiz: &SigningKey,
    ) -> (DeviceConfig, usize) {
        cfg.canonicalize();
        let bytes = issue_config(emisor, cert, &cfg).unwrap();
        let estado = AgentState::new(NET, cfg.device_id, raiz.verifying_key().to_bytes());
        let verificada = verify_config(&bytes, &local, &estado, AHORA).unwrap();
        (verificada.config, bytes.len())
    }

    /// Equipo 1 con 499 pares aprobados (una regla por sentido y pareja, salvo la excepción) y su par 0 real.
    /// Todo se emite, firma, verifica y aplica con las funciones de producción. Devuelve el laboratorio, los bytes
    /// firmados y el tiempo de aplicar la configuración del equipo 1.
    fn malla_499() -> (Lab, usize, Duration) {
        let raiz = signing_key([30; 32]);
        let emisor = signing_key([33; 32]);
        let cert = IssuerCert::issue(
            &raiz,
            NET,
            1,
            CERT_DESDE,
            CERT_HASTA,
            emisor.verifying_key().to_bytes(),
            None,
        )
        .unwrap();
        let (ka, kb) = (StaticKeypair::generate(), StaticKeypair::generate());
        let (ia, ib) = (signing_key([31; 32]), signing_key([32; 32]));
        let claves: Vec<[u8; 32]> = (0..VECINOS)
            .map(|i| {
                if i == 0 {
                    kb.public
                } else {
                    StaticKeypair::generate().public
                }
            })
            .collect();
        let pares_a: Vec<CfgPeer> = (0..VECINOS)
            .map(|i| CfgPeer {
                device_id: id_par(i),
                noise_pubkey: claves[i],
                addrs: vec![IpAddr::V4(dir_par(i))],
                endpoints: if i == 0 { vec![ep(B_EP)] } else { vec![] },
                routes: vec![],
            })
            .collect();
        let reglas_a: Vec<Rule> = (0..VECINOS)
            .filter(|i| *i != EXCEPCION)
            .flat_map(|i| [regla(id_local(), id_par(i)), regla(id_par(i), id_local())])
            .collect();
        let cfg_a = DeviceConfig {
            network_id: NET,
            device_id: id_local(),
            issuer_serial: 1,
            config_version: 1,
            not_before: INICIO,
            not_after: FIN,
            noise_pubkey: ka.public,
            identity_pubkey: ia.verifying_key().to_bytes(),
            mtu: 1400,
            tunnel_addrs: vec![IpAddr::V4(LOCAL)],
            network_prefixes: vec![red_malla()],
            peers: pares_a,
            rules: reglas_a,
            advertised: vec![],
            dns: DnsConfig::default(),
        };
        let cfg_b = DeviceConfig {
            network_id: NET,
            device_id: id_par(0),
            issuer_serial: 1,
            config_version: 1,
            not_before: INICIO,
            not_after: FIN,
            noise_pubkey: kb.public,
            identity_pubkey: ib.verifying_key().to_bytes(),
            mtu: 1400,
            tunnel_addrs: vec![IpAddr::V4(dir_par(0))],
            network_prefixes: vec![red_malla()],
            peers: vec![CfgPeer {
                device_id: id_local(),
                noise_pubkey: ka.public,
                addrs: vec![IpAddr::V4(LOCAL)],
                endpoints: vec![ep(A_EP)],
                routes: vec![],
            }],
            rules: vec![regla(id_par(0), id_local()), regla(id_local(), id_par(0))],
            advertised: vec![],
            dns: DnsConfig::default(),
        };
        let (cfg_a, bytes) = firmar_y_verificar(
            cfg_a,
            LocalKeys {
                noise_pub: ka.public,
                identity_pub: ia.verifying_key().to_bytes(),
            },
            &emisor,
            &cert,
            &raiz,
        );
        let (cfg_b, _) = firmar_y_verificar(
            cfg_b,
            LocalKeys {
                noise_pub: kb.public,
                identity_pub: ib.verifying_key().to_bytes(),
            },
            &emisor,
            &cert,
            &raiz,
        );
        let mut a = Engine::new(NET, ka, 0);
        let inicio = Instant::now();
        a.apply_config(&cfg_a);
        let aplicar = inicio.elapsed();
        let mut b = Engine::new(NET, kb, 0);
        b.apply_config(&cfg_b);
        let lab = Lab {
            a,
            b,
            cfg_a,
            cfg_b,
            now: Instant::now(),
            unix: AHORA,
            direct_ok: true,
            relay_ok: true,
        };
        (lab, bytes, aplicar)
    }

    #[test]
    fn malla_de_499_se_emite_firma_verifica_y_aplica_y_el_arranque_solo_calienta_dieciseis() {
        let (mut l, bytes, aplicar) = malla_499();
        assert_eq!(l.cfg_a.peers.len(), VECINOS);
        assert!(l.cfg_a.peers.len() <= MAX_V3_PEERS);
        assert_eq!(l.cfg_a.rules.len(), 2 * (VECINOS - 1));
        assert!(l.cfg_a.rules.len() <= MAX_V3_RULES);
        assert_eq!(l.cfg_a.wire_version(), 3);
        assert!(bytes <= 251 + MAX_V3_BODY_LEN);
        let json = serde_json::to_string(&l.a.status(l.now, l.unix)).unwrap();
        assert!(json.len() < (4 << 20), "estado IPC de {} bytes", json.len());
        eprintln!(
            "ADR-031 malla 499: configuración {bytes} B, aplicar {aplicar:?}, estado IPC {} B",
            json.len()
        );
        // Un minuto de temporizadores sin tráfico. El arranque (ADR-032) sondea como mucho `WARMUP_MAX_PEERS`
        // pares; sin respuesta vuelven a reposo y los otros 483 no llegan a iniciar nada.
        let mut tardios = 0;
        for tick in 0..240 {
            l.now += Duration::from_millis(250);
            let emitidos = l.a.on_tick(l.now, l.unix).len() + l.b.on_tick(l.now, l.unix).len();
            if tick >= 120 {
                tardios += emitidos;
            }
        }
        assert_eq!(l.a.counters.0["warm_up"] as usize, WARMUP_MAX_PEERS);
        assert!(
            l.a.peers[WARMUP_MAX_PEERS..]
                .iter()
                .all(|p| p.last_data.is_none() && p.pending.is_none() && p.current.is_none())
        );
        assert_eq!(tardios, 0, "pasado el sondeo de arranque no sale nada");
        let estado = l.a.status(l.now, l.unix);
        assert_eq!(estado.peers.len(), VECINOS);
        assert!(
            estado
                .peers
                .iter()
                .all(|p| p.session.is_none() && p.path == "none")
        );
    }

    #[test]
    fn solo_las_parejas_con_regla_reciben_trafico() {
        let (mut l, _, _) = malla_499();
        // Pareja con regla en ambos sentidos: el primer paquete levanta el túnel y llega al TUN del par.
        let hacia_b = build_ipv4(LOCAL, dir_par(0), b"permitido");
        let out = l.a.on_tun(&hacia_b, l.now, l.unix);
        let (_, recibido_b) = pump(&mut l, out, vec![]);
        assert_eq!(recibido_b, vec![hacia_b]);
        let desde_b = build_ipv4(dir_par(0), LOCAL, b"respuesta");
        let out = l.b.on_tun(&desde_b, l.now, l.unix);
        let (recibido_a, _) = pump(&mut l, vec![], out);
        assert_eq!(recibido_a, vec![desde_b]);
        // Excepción: sin regla no sale nada y no se intenta ningún handshake con ese par.
        let hacia_excepcion = build_ipv4(LOCAL, dir_par(EXCEPCION), b"excepcion");
        assert!(l.a.on_tun(&hacia_excepcion, l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["tx_acl_denied"], 1);
        // Destino fuera de la malla: sin ruta.
        let fuera = build_ipv4(LOCAL, Ipv4Addr::new(10, 77, 200, 200), b"fuera");
        assert!(l.a.on_tun(&fuera, l.now, l.unix).is_empty());
        assert_eq!(l.a.counters.0["tx_no_route"], 1);
        // De los 499 pares solo el que tiene tráfico tiene sesión.
        let con_sesion: Vec<DeviceId> =
            l.a.status(l.now, l.unix)
                .peers
                .into_iter()
                .filter(|p| p.session.is_some())
                .map(|p| p.device_id)
                .collect();
        assert_eq!(con_sesion, vec![id_par(0)]);
        assert_eq!(l.a.counters.0["handshakes_initiator"], 1);
    }

    #[test]
    fn el_unico_tunel_que_sobrevive_es_el_del_par_con_trafico() {
        let (mut l, _, _) = malla_499();
        let hacia_b = build_ipv4(LOCAL, dir_par(0), b"x");
        let out = l.a.on_tun(&hacia_b, l.now, l.unix);
        pump(&mut l, out, vec![]);
        // Veinte segundos sin tráfico: el keepalive de cada 15 s va solo a B y ningún otro par emite nada.
        let mut destinos = Vec::new();
        for _ in 0..80 {
            l.now += Duration::from_millis(250);
            for salida in l.a.on_tick(l.now, l.unix) {
                match salida {
                    Out::Udp(to, _) => destinos.push(to),
                    _ => panic!("salida no UDP sin tráfico"),
                }
            }
        }
        assert!(!destinos.is_empty(), "el túnel con B mantiene su keepalive");
        assert!(destinos.iter().all(|to| *to == ep(B_EP)));
    }

    /// Más de 499 pares o más de 1536 reglas: el emisor no firma nada; justo en el límite sí.
    #[test]
    fn quinientos_pares_o_mas_de_1536_reglas_no_se_emiten() {
        let (l, _, _) = malla_499();
        let mut quinientos = l.cfg_a.clone();
        quinientos.peers.push(CfgPeer {
            device_id: id_par(VECINOS),
            noise_pubkey: StaticKeypair::generate().public,
            addrs: vec![IpAddr::V4(dir_par(VECINOS))],
            endpoints: vec![],
            routes: vec![],
        });
        quinientos.canonicalize();
        assert_eq!(
            quinientos.encode(),
            Err(atenea_one_identity::Error::InvalidStructure)
        );
        quinientos.peers.pop();
        assert!(quinientos.encode().is_ok(), "499 pares sí se emiten");
        // 996 reglas de la malla más 541 TCP distintas entre dos pares existentes: 1537.
        let mut demasiadas = l.cfg_a.clone();
        demasiadas.rules.extend((1..=541u16).map(|puerto| Rule {
            src: Selector::Device(id_par(0)),
            dst: Selector::Device(id_par(1)),
            proto: 6,
            port_min: puerto,
            port_max: puerto,
        }));
        demasiadas.canonicalize();
        assert_eq!(demasiadas.rules.len(), MAX_V3_RULES + 1);
        assert_eq!(
            demasiadas.encode(),
            Err(atenea_one_identity::Error::InvalidStructure)
        );
        demasiadas.rules.pop();
        assert!(demasiadas.encode().is_ok(), "1536 reglas sí se emiten");
        // Lo rechazado nunca se aplica: el motor de la malla sigue con sus 499 pares.
        assert_eq!(l.a.status(l.now, l.unix).peers.len(), VECINOS);
    }
}
