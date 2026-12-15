// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Cliente de relay del agente (docs/protocol/relay-v2.md §6).

use atenea_one_identity::{DeviceId, SigningKey};
use atenea_one_relay_core as wire;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    net::{Ipv6Addr, SocketAddr},
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::{OnceCell, mpsc, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};

const QUEUE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum RelayKind {
    Udp,
    Tls,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct RelayEndpoint {
    #[serde(with = "relay_id_hex")]
    pub relay_id: [u8; 16],
    pub token: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub udp: Option<String>,
    #[serde(default)]
    pub tls: Option<String>,
    #[serde(default)]
    pub tls_name: Option<String>,
}

mod relay_id_hex {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(id: &[u8; 16], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&atenea_one_crypto::hex::encode(id))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 16], D::Error> {
        let text = String::deserialize(d)?;
        let id = atenea_one_crypto::hex::decode::<16>(&text)
            .filter(|id| *id != [0; 16] && atenea_one_crypto::hex::encode(id) == text)
            .ok_or_else(|| serde::de::Error::custom("relay_id inválido"))?;
        Ok(id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayEvent {
    Ready {
        peer: DeviceId,
        relay_id: [u8; 16],
        kind: RelayKind,
    },
    Down {
        peer: DeviceId,
        relay_id: [u8; 16],
        kind: RelayKind,
    },
    Rx {
        peer: DeviceId,
        relay_id: [u8; 16],
        kind: RelayKind,
        datagram: Vec<u8>,
    },
    Rtt {
        peer: DeviceId,
        relay_id: [u8; 16],
        kind: RelayKind,
        ms: u32,
    },
}

#[derive(Debug, Clone, Default)]
pub struct RelayClientConfig {
    pub ca_file: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RelayStatus {
    pub allocations: usize,
    pub entries: Vec<AllocationStatus>,
    pub drops: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AllocationStatus {
    pub peer: String,
    pub transport: RelayKind,
    pub relay: String,
    pub relay_id: String,
    pub state: String,
    pub peer_ready: bool,
    pub rtt_ms: Option<u32>,
    pub pings_sent: u64,
    pub pings_lost: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub drops: BTreeMap<String, u64>,
    pub last_error: Option<String>,
    #[serde(skip)]
    pub(crate) renew_at: u64,
}

struct Entry {
    status: Arc<Mutex<AllocationStatus>>,
    grants: watch::Sender<Vec<RelayEndpoint>>,
    out: mpsc::Sender<([u8; 16], RelayKind, Vec<u8>)>,
    task: JoinHandle<()>,
}

#[derive(Clone, Copy)]
struct Timing {
    retry: Duration,
    ping: Duration,
    renew: Duration,
    connect: Duration,
    /// Primer reintento de UDP mientras la asignación vive por TLS; se duplica tras cada fallo hasta `upgrade_max`.
    upgrade: Duration,
    upgrade_max: Duration,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            retry: Duration::from_secs(1),
            ping: Duration::from_secs(5),
            renew: Duration::from_secs(60),
            connect: Duration::from_secs(10),
            upgrade: Duration::from_secs(30),
            upgrade_max: Duration::from_secs(600),
        }
    }
}

/// Socket UDP dual-stack del hub. macOS asigna a veces a un `[::]:0` un puerto efímero que ya usa un socket IPv4 de otra
/// aplicación (lo comprueba un `bind` explícito, no la elección del puerto) y desde entonces los datagramas IPv4 llegan a ese
/// otro socket: el hub no recibiría nunca nada del relay. Antes de usarlo se comprueba que recibe un datagrama IPv4 de bucle
/// local y, si no, se prueba otro puerto.
async fn bind_hub_socket() -> Result<UdpSocket, &'static str> {
    const TRIES: usize = 4;
    for attempt in 1..=TRIES {
        let socket = socket2::Socket::new(
            socket2::Domain::IPV6,
            socket2::Type::DGRAM,
            Some(socket2::Protocol::UDP),
        )
        .map_err(|_| "udp_socket")?;
        socket.set_only_v6(false).map_err(|_| "udp_dual_stack")?;
        socket
            .set_nonblocking(true)
            .map_err(|_| "udp_nonblocking")?;
        socket
            .bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into())
            .map_err(|_| "udp_bind")?;
        let socket = UdpSocket::from_std(socket.into()).map_err(|_| "udp_socket")?;
        // En el último intento se usa tal cual: sin un bucle local utilizable no se puede comprobar, y un hub sin
        // comprobar es mejor que ninguno.
        if attempt == TRIES || receives_ipv4(&socket).await {
            return Ok(socket);
        }
    }
    Err("udp_socket")
}

/// ¿Llega a `socket` un datagrama IPv4 enviado a su puerto desde el bucle local? Si la prueba no se puede hacer, sí.
async fn receives_ipv4(socket: &UdpSocket) -> bool {
    let Ok(local) = socket.local_addr() else {
        return true;
    };
    let Ok(probe) = std::net::UdpSocket::bind("127.0.0.1:0") else {
        return true;
    };
    if probe
        .send_to(&[0], (std::net::Ipv4Addr::LOCALHOST, local.port()))
        .is_err()
    {
        return true;
    }
    let mut buf = [0; 1];
    matches!(
        timeout(Duration::from_millis(100), socket.recv_from(&mut buf)).await,
        Ok(Ok(_))
    )
}

struct Route {
    addr: SocketAddr,
    id: Option<u64>,
    awaiting: bool,
    input: mpsc::Sender<Vec<u8>>,
    status: Arc<Mutex<AllocationStatus>>,
}
struct Hub {
    socket: Arc<UdpSocket>,
    routes: Arc<Mutex<HashMap<DeviceId, Route>>>,
    gate: Arc<tokio::sync::Mutex<()>>,
    reader: JoinHandle<()>,
}
impl Drop for Hub {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// Lector del socket compartido por las asignaciones UDP: entrega cada datagrama a la ruta que lo espera.
async fn read_hub(
    socket: Arc<UdpSocket>,
    routes: Arc<Mutex<HashMap<DeviceId, Route>>>,
    drops: Arc<Mutex<BTreeMap<String, u64>>>,
) {
    let mut buf = [0; wire::MAX_FRAME + 1];
    loop {
        let (n, src) = match socket.recv_from(&mut buf).await {
            Ok(received) => received,
            Err(e) => {
                // Un error de recepción no es fatal: en Windows el ICMP «puerto inalcanzable» de un envío anterior
                // llega así (WSAECONNRESET). La pausa evita girar en vacío si el error persiste.
                tracing::debug!("recv_from del hub: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let msg = wire::parse(&buf[..n]);
        let id = match &msg {
            Ok(
                wire::Message::Data { alloc_id, .. }
                | wire::Message::Pong { alloc_id, .. }
                | wire::Message::PeerState { alloc_id, .. },
            ) => Some(*alloc_id),
            _ => None,
        };
        let table = routes.lock().unwrap_or_else(PoisonError::into_inner);
        let route = table.values().find(|route| {
            route.addr == src
                && if let Some(id) = id {
                    route.id == Some(id)
                } else {
                    route.awaiting
                }
        });
        if let Some(route) = route {
            if route.input.try_send(buf[..n].to_vec()).is_err() {
                count(
                    &mut route
                        .status
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .drops,
                    "input_queue_full",
                );
            }
        } else {
            count(
                &mut drops.lock().unwrap_or_else(PoisonError::into_inner),
                if msg.is_err() {
                    "malformed"
                } else {
                    "unknown_origin_or_allocation"
                },
            );
        }
    }
}

pub struct RelayClient {
    identity: SigningKey,
    device: DeviceId,
    network: [u8; 16],
    cfg: RelayClientConfig,
    events: mpsc::Sender<RelayEvent>,
    entries: Mutex<HashMap<DeviceId, Entry>>,
    hub: Arc<OnceCell<Hub>>,
    drops: Arc<Mutex<BTreeMap<String, u64>>>,
    timing: Timing,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

fn count(drops: &mut BTreeMap<String, u64>, reason: &str) {
    *drops.entry(reason.into()).or_default() += 1;
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn alloc_error(code: wire::ErrCode) -> &'static str {
    match code {
        wire::ErrCode::UnsupportedVersion => "relay incompatible: se requiere relay-v2",
        wire::ErrCode::Malformed => "mensaje de relay inválido",
        wire::ErrCode::WrongRelay => "relay_id incorrecto",
        wire::ErrCode::Expired => "token_expired",
        _ => "alloc_rejected",
    }
}

pub(crate) fn load_roots(path: Option<&Path>) -> Result<rustls::RootCertStore, String> {
    use rustls::pki_types::{CertificateDer, pem::PemObject};
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(path) = path {
        let pem = std::fs::read(path).map_err(|_| "relay_ca_file: no se puede leer el PEM")?;
        let mut n = 0;
        for cert in CertificateDer::pem_slice_iter(&pem) {
            roots
                .add(cert.map_err(|_| "relay_ca_file: PEM inválido")?)
                .map_err(|_| "relay_ca_file: certificado inválido")?;
            n += 1;
        }
        if n == 0 {
            return Err("relay_ca_file: PEM sin certificados".into());
        }
    }
    Ok(roots)
}

impl RelayClient {
    pub fn new(
        cfg: RelayClientConfig,
        identity: SigningKey,
        device: DeviceId,
        network: [u8; 16],
    ) -> (RelayClient, mpsc::Receiver<RelayEvent>) {
        let (events, rx) = mpsc::channel(QUEUE);
        (
            Self {
                identity,
                device,
                network,
                cfg,
                events,
                entries: Mutex::new(HashMap::new()),
                hub: Arc::new(OnceCell::new()),
                drops: Arc::new(Mutex::new(BTreeMap::new())),
                timing: Timing::default(),
                clock: Arc::new(now),
            },
            rx,
        )
    }

    pub fn open(&self, peer: DeviceId, grants: Vec<RelayEndpoint>) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = entries.get(&peer).filter(|e| !e.task.is_finished()) {
            entry.grants.send_replace(grants);
            return;
        }
        let (grants_tx, grants_rx) = watch::channel(grants);
        let (out, rx) = mpsc::channel(QUEUE);
        let status = Arc::new(Mutex::new(AllocationStatus {
            peer: atenea_one_crypto::hex::encode(&peer),
            transport: RelayKind::Udp,
            relay: String::new(),
            relay_id: String::new(),
            state: "connecting".into(),
            peer_ready: false,
            rtt_ms: None,
            pings_sent: 0,
            pings_lost: 0,
            tx_bytes: 0,
            tx_packets: 0,
            rx_bytes: 0,
            rx_packets: 0,
            drops: BTreeMap::new(),
            last_error: None,
            renew_at: u64::MAX,
        }));
        let worker = Worker {
            peer,
            device: self.device,
            network: self.network,
            relay_id: [0; 16],
            identity: self.identity.clone(),
            cfg: self.cfg.clone(),
            events: self.events.clone(),
            status: status.clone(),
            hub: self.hub.clone(),
            drops: self.drops.clone(),
            timing: self.timing,
            clock: self.clock.clone(),
        };
        let task = tokio::spawn(worker.run(grants_rx, rx));
        entries.insert(
            peer,
            Entry {
                status,
                grants: grants_tx,
                out,
                task,
            },
        );
    }

    pub fn send(&self, peer: DeviceId, relay_id: [u8; 16], kind: RelayKind, datagram: Vec<u8>) {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = entries.get(&peer) else {
            count(
                &mut self.drops.lock().unwrap_or_else(PoisonError::into_inner),
                "not_ready",
            );
            return;
        };
        let mut s = entry.status.lock().unwrap_or_else(PoisonError::into_inner);
        let reason = if datagram.len() > wire::MAX_RELAYED_DATAGRAM {
            Some("oversized")
        } else if s.state != "ready"
            || s.transport != kind
            || s.relay_id != atenea_one_crypto::hex::encode(&relay_id)
        {
            Some("not_ready")
        } else if atenea_one_protocol::parse(&datagram).is_err() {
            Some("invalid_datagram")
        } else if entry.out.try_send((relay_id, kind, datagram)).is_err() {
            Some("queue_full")
        } else {
            None
        };
        if let Some(reason) = reason {
            count(&mut s.drops, reason);
        }
    }

    pub fn close(&self, peer: DeviceId) {
        if let Some(entry) = self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&peer)
        {
            entry.task.abort();
            if let Some(hub) = self.hub.get() {
                hub.routes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&peer);
            }
        }
    }

    /// Solo la credencial confirmada por ALLOC_OK decide cuándo solicitar otra.
    pub fn renewal_requests(&self, unix: u64) -> Vec<DeviceId> {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|(peer, entry)| {
                let status = entry.status.lock().unwrap_or_else(PoisonError::into_inner);
                (status.state == "ready" && unix >= status.renew_at).then_some(*peer)
            })
            .collect()
    }

    pub fn status(&self) -> RelayStatus {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let mut statuses: Vec<_> = entries
            .values()
            .map(|e| {
                e.status
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            })
            .collect();
        statuses.sort_by(|a, b| a.peer.cmp(&b.peer));
        RelayStatus {
            allocations: statuses.len(),
            entries: statuses,
            drops: self
                .drops
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }
}
impl Drop for RelayClient {
    fn drop(&mut self) {
        for entry in self
            .entries
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            entry.task.abort();
        }
    }
}

struct Worker {
    peer: DeviceId,
    device: DeviceId,
    network: [u8; 16],
    relay_id: [u8; 16],
    identity: SigningKey,
    cfg: RelayClientConfig,
    events: mpsc::Sender<RelayEvent>,
    status: Arc<Mutex<AllocationStatus>>,
    hub: Arc<OnceCell<Hub>>,
    drops: Arc<Mutex<BTreeMap<String, u64>>>,
    timing: Timing,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

enum Link {
    Udp {
        socket: Arc<UdpSocket>,
        addr: SocketAddr,
        input: mpsc::Receiver<Vec<u8>>,
    },
    Tls {
        stream: Box<tokio_rustls::client::TlsStream<TcpStream>>,
        decoder: wire::FrameDecoder,
    },
}
/// Negociación de UDP en curso mientras la asignación vive por TLS: es un futuro propio para que el tráfico TLS no se
/// detenga mientras dura.
type UdpProbe<'a> =
    Pin<Box<dyn Future<Output = Result<(Link, Vec<u8>, [u8; 16]), &'static str>> + Send + 'a>>;
impl Link {
    async fn send(&mut self, body: &[u8]) -> Result<(), &'static str> {
        match self {
            Self::Udp { socket, addr, .. } => {
                socket.send_to(body, *addr).await.map_err(|_| "udp_write")?;
            }
            Self::Tls { stream, .. } => {
                stream
                    .write_all(&wire::encode_frame(body).map_err(|_| "frame")?)
                    .await
                    .map_err(|_| "tls_write")?;
            }
        }
        Ok(())
    }
    async fn recv(&mut self) -> Result<Vec<u8>, &'static str> {
        match self {
            Self::Udp { input, .. } => input.recv().await.ok_or("udp_closed"),
            Self::Tls { stream, decoder } => loop {
                if let Some(frame) = decoder.next_frame().map_err(|_| "frame")? {
                    return Ok(frame);
                }
                let mut buf = [0; 2048];
                let n = stream.read(&mut buf).await.map_err(|_| "tls_read")?;
                if n == 0 {
                    return Err("tls_closed");
                }
                decoder.push(&buf[..n]);
            },
        }
    }
}

impl Worker {
    fn grant_token(&self, grants: &[RelayEndpoint]) -> Result<Vec<u8>, &'static str> {
        use base64::Engine as _;
        if grants.is_empty()
            || grants.len() > 4
            || grants.iter().enumerate().any(|(i, r)| {
                r.relay_id == [0; 16]
                    || grants[..i].iter().any(|other| other.relay_id == r.relay_id)
            })
        {
            return Err("concesión relay-v2 inválida");
        }
        let grant = grants
            .iter()
            .find(|r| r.relay_id == self.relay_id)
            .ok_or("concesión relay-v2 retirada")?;
        let token = base64::engine::general_purpose::STANDARD
            .decode(&grant.token)
            .map_err(|_| "token_malformed")?;
        self.valid_token(&token)?;
        Ok(token)
    }
    fn event(&self, event: RelayEvent) {
        if self.events.try_send(event).is_err() {
            count(
                &mut self
                    .status
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .drops,
                "event_queue_full",
            );
        }
    }
    fn alloc(&self, token: &[u8], cookie: &[u8; 16]) -> Vec<u8> {
        let ts = (self.clock)();
        wire::encode_alloc(
            &self.relay_id,
            cookie,
            ts,
            token,
            &wire::sign_alloc(&self.identity, &self.relay_id, cookie, ts, token),
        )
    }
    fn valid_token(&self, token: &[u8]) -> Result<u64, &'static str> {
        let t = wire::RelayToken::parse(token).map_err(|_| "token_malformed")?;
        if t.relay_id != self.relay_id
            || t.network_id != self.network
            || t.src_device != self.device
            || t.src_device == t.dst_device
            || t.dst_device != self.peer
            || t.src_identity_pub != self.identity.verifying_key().to_bytes()
        {
            return Err("token_identity");
        }
        if t.not_after <= (self.clock)()
            || t.not_before > (self.clock)().saturating_add(30)
            || t.not_after <= t.not_before
            || t.not_after - t.not_before > wire::MAX_TOKEN_TTL_SECS
        {
            return Err("token_expired");
        }
        Ok(t.not_after)
    }

    fn confirmed_token(&self, bytes: &[u8]) {
        let Ok(token) = wire::RelayToken::parse(bytes) else {
            return;
        };
        let life = token.not_after.saturating_sub(token.not_before);
        // El ID menor solicita primero; el otro toma el relevo si pierde el evento inverso.
        let margin = if self.device < self.peer { 60 } else { 30 };
        let jitter = u64::from(token.token_id[0] % 6);
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .renew_at = token
            .not_after
            .saturating_sub((margin + jitter).min(life / 3));
    }

    async fn udp(
        &self,
        endpoint: &str,
        token: &[u8],
    ) -> Result<(Link, Vec<u8>, [u8; 16]), &'static str> {
        let addr = timeout(self.timing.connect, tokio::net::lookup_host(endpoint))
            .await
            .map_err(|_| "dns_timeout")?
            .map_err(|_| "dns")?
            .next()
            .ok_or("dns_empty")?;
        let addr = match addr {
            SocketAddr::V4(v4) => SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port()),
            v6 => v6,
        };
        let drops = self.drops.clone();
        let hub = self
            .hub
            .get_or_try_init(|| async {
                let socket = Arc::new(bind_hub_socket().await?);
                let routes: Arc<Mutex<HashMap<DeviceId, Route>>> =
                    Arc::new(Mutex::new(HashMap::new()));
                let reader = tokio::spawn(read_hub(socket.clone(), routes.clone(), drops));
                Ok::<_, &'static str>(Hub {
                    socket,
                    routes,
                    gate: Arc::new(tokio::sync::Mutex::new(())),
                    reader,
                })
            })
            .await?;
        // ALLOC_OK no lleva audiencia: una negociación UDP a la vez por cliente.
        let _guard = hub.gate.lock().await;
        let (tx, input) = mpsc::channel(QUEUE);
        hub.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                self.peer,
                Route {
                    addr,
                    id: None,
                    awaiting: true,
                    input: tx,
                    status: self.status.clone(),
                },
            );
        let mut link = Link::Udp {
            socket: hub.socket.clone(),
            addr,
            input,
        };
        let mut cookie = None;
        for _ in 0..3 {
            link.send(&wire::encode_cookie_req(&self.relay_id)).await?;
            let until = Instant::now() + self.timing.retry;
            loop {
                let body = match tokio::time::timeout_at(until, link.recv()).await {
                    Ok(Ok(body)) => body,
                    _ => break,
                };
                match wire::parse(&body) {
                    Ok(wire::Message::Cookie {
                        relay_id,
                        cookie: c,
                    }) if relay_id == self.relay_id => {
                        cookie = Some(c);
                        link.send(&self.alloc(token, &c)).await?;
                    }
                    Ok(wire::Message::AllocOk { alloc_id, .. }) if let Some(cookie) = cookie => {
                        let mut routes = hub.routes.lock().unwrap_or_else(PoisonError::into_inner);
                        let route = routes.get_mut(&self.peer).ok_or("closed")?;
                        route.id = Some(alloc_id);
                        route.awaiting = false;
                        return Ok((link, body, cookie));
                    }
                    Ok(wire::Message::AllocErr { code }) if cookie.is_some() => {
                        return Err(alloc_error(code));
                    }
                    _ => count(
                        &mut self
                            .status
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .drops,
                        "unexpected",
                    ),
                }
            }
        }
        hub.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.peer);
        Err("udp_timeout")
    }

    async fn tls(
        &self,
        endpoint: &RelayEndpoint,
        token: &[u8],
    ) -> Result<(Link, Vec<u8>, [u8; 16]), &'static str> {
        let addr = endpoint.tls.as_ref().ok_or("tls_unavailable")?;
        let name =
            rustls::pki_types::ServerName::try_from(endpoint.tls_name.clone().ok_or("tls_name")?)
                .map_err(|_| "tls_name")?;
        let roots = load_roots(self.cfg.ca_file.as_deref()).map_err(|_| "tls_ca")?;
        let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| "tls_config")?
        .with_root_certificates(roots)
        .with_no_client_auth();
        cfg.alpn_protocols = vec![wire::ALPN.to_vec()];
        let stream = TcpStream::connect(addr).await.map_err(|_| "tcp_connect")?;
        let stream = tokio_rustls::TlsConnector::from(Arc::new(cfg))
            .connect(name, stream)
            .await
            .map_err(|e| {
                if e.to_string().contains("NoApplicationProtocol") {
                    "relay incompatible: se requiere relay-v2"
                } else {
                    "tls_handshake"
                }
            })?;
        if stream.get_ref().1.alpn_protocol() != Some(wire::ALPN) {
            return Err("relay incompatible: se requiere relay-v2");
        }
        let mut link = Link::Tls {
            stream: Box::new(stream),
            decoder: wire::FrameDecoder::new(),
        };
        link.send(&self.alloc(token, &[0; 16])).await?;
        let first = link.recv().await?;
        Ok((link, first, [0; 16]))
    }

    async fn run(
        mut self,
        mut grants: watch::Receiver<Vec<RelayEndpoint>>,
        mut out: mpsc::Receiver<([u8; 16], RelayKind, Vec<u8>)>,
    ) {
        let relays = grants.borrow_and_update().clone();
        if relays.is_empty()
            || relays.len() > 4
            || relays.iter().enumerate().any(|(i, r)| {
                r.relay_id == [0; 16]
                    || relays[..i].iter().any(|other| other.relay_id == r.relay_id)
            })
        {
            self.down("concesión relay-v2 inválida");
            return;
        }
        for endpoint in &relays {
            self.relay_id = endpoint.relay_id;
            if let Err(e) = self.grant_token(&relays) {
                self.down(e);
                return;
            }
        }
        let mut error = "relay_unavailable";
        for endpoint in relays {
            self.relay_id = endpoint.relay_id;
            let bytes = match self.grant_token(&grants.borrow()) {
                Ok(bytes) => bytes,
                Err(e) => {
                    self.down(e);
                    return;
                }
            };
            {
                let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
                status.relay = endpoint.name.clone();
                status.relay_id = atenea_one_crypto::hex::encode(&self.relay_id);
                status.state = "connecting".into();
            }
            if let Some(addr) = &endpoint.udp {
                self.status
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .transport = RelayKind::Udp;
                match self.udp(addr, &bytes).await {
                    Ok((link, first, _)) => {
                        error = self
                            .connected(link, first, bytes.clone(), &mut grants, &mut out, None)
                            .await;
                        self.down(error);
                    }
                    Err(e) => {
                        error = e;
                        self.down(error);
                    }
                }
                if let Some(hub) = self.hub.get() {
                    hub.routes
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&self.peer);
                }
                if matches!(error, "token_expired" | "token_identity") {
                    return;
                }
            }
            if endpoint.tls.is_some() {
                {
                    let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner);
                    s.transport = RelayKind::Tls;
                    s.state = "connecting".into();
                }
                let bytes = match self.grant_token(&grants.borrow()) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        self.down(e);
                        return;
                    }
                };
                match timeout(self.timing.connect, self.tls(&endpoint, &bytes)).await {
                    Ok(Ok((link, first, _))) => {
                        error = self
                            .connected(
                                link,
                                first,
                                bytes,
                                &mut grants,
                                &mut out,
                                endpoint.udp.as_deref(),
                            )
                            .await;
                    }
                    Ok(Err(e)) => error = e,
                    Err(_) => error = "tls_timeout",
                }
                // Si el enlace acabó en UDP tras volver a negociarlo, su ruta no debe quedar en el hub.
                if let Some(hub) = self.hub.get() {
                    hub.routes
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&self.peer);
                }
                self.down(error);
                if matches!(error, "token_expired" | "token_identity") {
                    return;
                }
            }
        }
        self.down(error);
    }

    fn down(&self, error: &str) {
        let kind = {
            let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner);
            if s.state == "down" {
                return;
            }
            s.state = "down".into();
            s.peer_ready = false;
            s.last_error = Some(error.into());
            s.transport
        };
        self.event(RelayEvent::Down {
            peer: self.peer,
            relay_id: self.relay_id,
            kind,
        });
    }

    async fn renew(
        &self,
        link: &mut Link,
        bytes: &[u8],
    ) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>, &'static str> {
        if matches!(link, Link::Udp { .. }) {
            let hub = self.hub.get().ok_or("closed")?;
            let guard = timeout(self.timing.connect, hub.gate.clone().lock_owned())
                .await
                .map_err(|_| "renew_busy")?;
            hub.routes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_mut(&self.peer)
                .ok_or("closed")?
                .awaiting = true;
            let result = timeout(
                self.timing.connect,
                link.send(&wire::encode_cookie_req(&self.relay_id)),
            )
            .await
            .map_err(|_| "renew_timeout")
            .and_then(|result| result);
            if let Err(error) = result {
                if let Some(route) = hub
                    .routes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_mut(&self.peer)
                {
                    route.awaiting = false;
                }
                return Err(error);
            }
            Ok(Some(guard))
        } else {
            timeout(self.timing.connect, link.send(&self.alloc(bytes, &[0; 16])))
                .await
                .map_err(|_| "renew_timeout")??;
            Ok(None)
        }
    }

    /// Escalona entre pares el primer sondeo de UDP (hasta ~22 % del intervalo) para que no coincidan todos a la vez.
    fn probe_stagger(&self) -> Duration {
        self.timing.upgrade * u32::from(self.peer[0] % 8) / 32
    }

    /// Mantiene viva una asignación hasta que falla. Con una asignación TLS y un relay que también anuncia UDP
    /// (`upgrade`), reintenta UDP de vez en cuando: tras reiniciar un relay el primer intento falla y, sin este
    /// reintento, la asignación se renovaría por TLS indefinidamente.
    async fn connected(
        &self,
        mut link: Link,
        first: Vec<u8>,
        mut active: Vec<u8>,
        token: &mut watch::Receiver<Vec<RelayEndpoint>>,
        out: &mut mpsc::Receiver<([u8; 16], RelayKind, Vec<u8>)>,
        upgrade: Option<&str>,
    ) -> &'static str {
        let (mut id, mut deadline) = match wire::parse(&first) {
            Ok(wire::Message::AllocOk {
                alloc_id,
                ttl_secs,
                peer_ready,
            }) if ttl_secs > 0 && ttl_secs <= 120 => {
                let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner);
                s.state = "ready".into();
                s.peer_ready = peer_ready;
                s.last_error = None;
                (
                    alloc_id,
                    Instant::now() + Duration::from_secs(ttl_secs.into()),
                )
            }
            Ok(wire::Message::AllocErr { code }) => return alloc_error(code),
            _ => return "alloc_response",
        };
        self.confirmed_token(&active);
        let mut kind = self
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .transport;
        self.event(RelayEvent::Ready {
            peer: self.peer,
            relay_id: self.relay_id,
            kind,
        });
        let mut ping = tokio::time::interval(self.timing.ping);
        let mut renew =
            tokio::time::interval_at(Instant::now() + self.timing.renew, self.timing.renew);
        let mut pending: Option<(u64, Instant)> = None;
        let mut nonce = 0u64;
        let mut missed = 0;
        let mut renewal = None;
        let mut candidate: Option<Vec<u8>> = None;
        let mut renewal_until = Instant::now();
        let mut udp_probe_addr = upgrade.filter(|_| kind == RelayKind::Tls);
        let mut probe_every = self.timing.upgrade;
        let mut next_probe = Instant::now() + probe_every + self.probe_stagger();
        let mut probe: Option<UdpProbe<'_>> = None;
        loop {
            let expiry = match self.valid_token(&active) {
                Ok(t) => t,
                Err(e) => return e,
            };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(expiry.saturating_sub((self.clock)()))) => return "token_expired",
                _ = tokio::time::sleep_until(deadline) => return "allocation_expired",
                // Sondeo de UDP como futuro propio: el tráfico TLS sigue fluyendo mientras dura.
                _ = tokio::time::sleep_until(next_probe), if udp_probe_addr.is_some() && probe.is_none() && candidate.is_none() => {
                    let Some(addr) = udp_probe_addr else { continue };
                    let probe_token = active.clone();
                    probe = Some(Box::pin(async move { self.udp(addr, &probe_token).await }));
                }
                result = async { match probe.as_mut() { Some(p) => p.await, None => std::future::pending().await } }, if probe.is_some() => {
                    probe = None;
                    let upgraded = match result {
                        Ok((new_link, first, _)) => match wire::parse(&first) {
                            Ok(wire::Message::AllocOk { alloc_id, ttl_secs, peer_ready }) if ttl_secs > 0 && ttl_secs <= 120 => Some((new_link, alloc_id, ttl_secs, peer_ready)),
                            _ => None,
                        },
                        Err(_) => None,
                    };
                    let Some((new_link, alloc_id, ttl_secs, peer_ready)) = upgraded else {
                        if let Some(hub) = self.hub.get() { hub.routes.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.peer); }
                        probe_every = (probe_every * 2).min(self.timing.upgrade_max);
                        next_probe = Instant::now() + probe_every;
                        continue;
                    };
                    // El relay reasignó la misma asignación al enlace UDP: se suelta el TLS antiguo y se avisa al motor
                    // (primero Ready de UDP, así al caer TLS ya hay otro camino listo y no se pide otro relay).
                    link = new_link;
                    id = alloc_id;
                    deadline = Instant::now() + Duration::from_secs(ttl_secs.into());
                    kind = RelayKind::Udp;
                    udp_probe_addr = None;
                    candidate = None; renewal = None; pending = None; missed = 0;
                    { let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner); s.transport = RelayKind::Udp; s.peer_ready = peer_ready; s.last_error = None; s.rtt_ms = None; }
                    self.event(RelayEvent::Ready { peer: self.peer, relay_id: self.relay_id, kind: RelayKind::Udp });
                    self.event(RelayEvent::Down { peer: self.peer, relay_id: self.relay_id, kind: RelayKind::Tls });
                }
                _ = tokio::time::sleep_until(renewal_until), if candidate.is_some() => {
                    candidate = None; renewal = None;
                    if let Some(hub) = self.hub.get() && let Some(route) = hub.routes.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&self.peer) { route.awaiting = false; }
                    renew.reset_after(Duration::from_secs(5));
                }
                changed = token.changed() => {
                    if changed.is_err() { return "closed"; }
                    token.borrow_and_update();
                    if !token.borrow().iter().any(|g| g.relay_id == self.relay_id) { return "concesión relay-v2 retirada"; }
                    let updated = self.grant_token(&token.borrow());
                    if candidate.is_none() && let Ok(bytes) = updated {
                        match self.renew(&mut link, &bytes).await {
                            Ok(guard) => { renewal = guard; candidate = Some(bytes); renewal_until = Instant::now() + self.timing.connect; }
                            Err(e) => { self.status.lock().unwrap_or_else(PoisonError::into_inner).last_error = Some(e.into()); }
                        }
                    }
                }
                _ = renew.tick() => {
                    if candidate.is_none() {
                        let bytes = self.grant_token(&token.borrow()).unwrap_or_else(|_| active.clone());
                        match self.renew(&mut link, &bytes).await {
                            Ok(guard) => { renewal = guard; candidate = Some(bytes); renewal_until = Instant::now() + self.timing.connect; }
                            Err(e) => { self.status.lock().unwrap_or_else(PoisonError::into_inner).last_error = Some(e.into()); }
                        }
                    }
                }
                _ = ping.tick() => {
                    { let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner); if pending.is_some() { s.pings_lost += 1; missed += 1; } s.pings_sent += 1; }
                    nonce = nonce.wrapping_add(1); pending = Some((nonce, Instant::now()));
                    if timeout(self.timing.connect, link.send(&wire::encode_ping(id, nonce, false))).await != Ok(Ok(())) { return "ping_write"; }
                    if missed >= 3 { return "ping_timeout"; }
                }
                data = out.recv() => {
                    let Some((relay_id, requested, data)) = data else { return "closed"; };
                    if relay_id != self.relay_id || requested != kind { count(&mut self.status.lock().unwrap_or_else(PoisonError::into_inner).drops, "not_ready"); continue; }
                    if timeout(self.timing.connect, link.send(&wire::encode_data(id, &data))).await != Ok(Ok(())) { return "data_write"; }
                    let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner); s.tx_packets += 1; s.tx_bytes += data.len() as u64;
                }
                body = link.recv() => {
                    let body = match body { Ok(b) => b, Err(e) => return e };
                    match wire::parse(&body) {
                        Ok(wire::Message::Cookie { relay_id, cookie }) if renewal.is_some() && relay_id == self.relay_id => {
                            if let Some(bytes) = &candidate {
                                if self.valid_token(bytes).is_err() { continue; }
                                if timeout(self.timing.connect, link.send(&self.alloc(bytes, &cookie))).await != Ok(Ok(())) { return "renew_write"; }
                            }
                        }
                        Ok(wire::Message::AllocOk { alloc_id, ttl_secs, peer_ready }) if candidate.is_some() && ttl_secs > 0 && ttl_secs <= 120 => {
                            let Some(bytes) = candidate.take() else { continue };
                            if self.valid_token(&bytes).is_err() { renewal = None; continue; }
                            active = bytes; self.confirmed_token(&active);
                            id = alloc_id; deadline = Instant::now() + Duration::from_secs(ttl_secs.into()); self.status.lock().unwrap_or_else(PoisonError::into_inner).peer_ready = peer_ready;
                            if let Some(hub) = self.hub.get() && let Some(route) = hub.routes.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&self.peer) { route.id = Some(id); route.awaiting = false; }
                            renewal = None;
                            self.status.lock().unwrap_or_else(PoisonError::into_inner).last_error = None;
                            if self.grant_token(&token.borrow()).is_ok_and(|latest| latest != active) {
                                renew.reset_immediately();
                            }
                        }
                        Ok(wire::Message::AllocErr { code }) if candidate.is_some() => {
                            self.status.lock().unwrap_or_else(PoisonError::into_inner).last_error = Some(alloc_error(code).into());
                            candidate = None; renewal = None;
                            if let Some(hub) = self.hub.get() && let Some(route) = hub.routes.lock().unwrap_or_else(PoisonError::into_inner).get_mut(&self.peer) { route.awaiting = false; }
                            renew.reset_after(Duration::from_secs(5));
                        }
                        Ok(wire::Message::Data { alloc_id, datagram }) if alloc_id == id && datagram.len() <= wire::MAX_RELAYED_DATAGRAM => {
                            { let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner); s.rx_packets += 1; s.rx_bytes += datagram.len() as u64; }
                            self.event(RelayEvent::Rx { peer: self.peer, relay_id: self.relay_id, kind, datagram: datagram.to_vec() });
                        }
                        Ok(wire::Message::PeerState { alloc_id, ready }) if alloc_id == id => self.status.lock().unwrap_or_else(PoisonError::into_inner).peer_ready = ready,
                        Ok(wire::Message::Pong { alloc_id, nonce }) if alloc_id == id => {
                            if let Some((expected, sent)) = pending { if expected == nonce {
                                let measured = sent.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                                let ms = { let mut s = self.status.lock().unwrap_or_else(PoisonError::into_inner); let ms = s.rtt_ms.map_or(measured, |old| ((u64::from(old) * 7 + u64::from(measured)) / 8) as u32); s.rtt_ms = Some(ms); ms };
                                pending = None; missed = 0; self.event(RelayEvent::Rtt { peer: self.peer, relay_id: self.relay_id, kind, ms });
                            } else { count(&mut self.status.lock().unwrap_or_else(PoisonError::into_inner).drops, "unexpected_pong"); } }
                        }
                        _ => count(&mut self.status.lock().unwrap_or_else(PoisonError::into_inner).drops, "invalid_message_or_allocation"),
                    }
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
#[path = "relay_real_tests.rs"]
mod real_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn config_validates_relay_ca_file() {
        let base = "interface = \"a0\"\nlisten = \"0.0.0.0:1\"\nipc_socket = \"/s\"\nnoise_key_file = \"/n\"\nidentity_key_file = \"/i\"\nconfig_file = \"/c\"\nstate_dir = \"/d\"\nnetwork_id = \"00112233445566778899aabbccddeeff\"\ndevice_id = \"ffeeddccbbaa99887766554433221100\"\ntrust_anchor = \"0000000000000000000000000000000000000000000000000000000000000001\"\n[coordinator]\nurl = \"https://coord.test\"\nstun = [\"s:1\", \"s:2\"]\n";
        let path =
            std::env::temp_dir().join(format!("atenea-one-config-ca-{}.pem", std::process::id()));
        std::fs::write(&path, "not a certificate").unwrap();
        let text = format!("{base}relay_ca_file = {:?}", path.to_string_lossy());
        assert!(crate::config::Config::parse(&text).is_err());
        let cert = rcgen::generate_simple_self_signed(vec!["relay.test".into()]).unwrap();
        std::fs::write(&path, cert.cert.pem()).unwrap();
        assert!(crate::config::Config::parse(&text).is_ok());
        std::fs::remove_file(path).unwrap();
    }

    fn identity() -> SigningKey {
        SigningKey::from_bytes(&[42; 32])
    }
    fn token(peer: DeviceId) -> Vec<u8> {
        wire::RelayToken::issue(
            &SigningKey::from_bytes(&[3; 32]),
            [6; 16],
            [1; 16],
            [2; 16],
            peer,
            identity().verifying_key().to_bytes(),
            now().saturating_sub(1),
            now() + 300,
            [4; 8],
        )
        .encode()
        .to_vec()
    }
    fn token_b64(peer: DeviceId) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(token(peer))
    }

    fn datagram_bytes() -> Vec<u8> {
        let mut bytes = vec![0; atenea_one_protocol::DATA_OVERHEAD];
        bytes[0] = atenea_one_protocol::VERSION;
        bytes[1] = atenea_one_protocol::TYPE_DATA;
        bytes
    }

    #[tokio::test]
    async fn grants_reject_incoherent_context_before_connecting() {
        use base64::Engine as _;
        let peer = [5; 16];
        let good = RelayEndpoint {
            relay_id: [6; 16],
            token: token_b64(peer),
            name: "lab".into(),
            udp: Some("198.51.100.1:443".into()),
            tls: None,
            tls_name: None,
        };
        for offset in [4, 5, 21, 37, 53, 69] {
            let (client, mut events) = client(None);
            let mut bad = good.clone();
            let mut bytes = token(peer);
            bytes[offset] ^= 1;
            bad.token = base64::engine::general_purpose::STANDARD.encode(bytes);
            client.open(peer, vec![bad]);
            event(&mut events, |e| matches!(e, RelayEvent::Down { .. })).await;
            assert!(client.hub.get().is_none());
        }
        for grants in [Vec::new(), vec![good.clone(); 2], vec![good; 5]] {
            let (client, mut events) = client(None);
            client.open(peer, grants);
            event(&mut events, |e| matches!(e, RelayEvent::Down { .. })).await;
            assert!(client.hub.get().is_none());
        }
    }

    #[tokio::test]
    async fn fallback_uses_the_next_relays_own_grant() {
        use base64::Engine as _;
        let (addr, _, server) = udp_server([9; 16], false).await;
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (client, mut events) = client(None);
        let second_token = wire::RelayToken::issue(
            &SigningKey::from_bytes(&[3; 32]),
            [9; 16],
            [1; 16],
            [2; 16],
            [5; 16],
            identity().verifying_key().to_bytes(),
            now().saturating_sub(1),
            now() + 300,
            [4; 8],
        )
        .encode();
        client.open(
            [5; 16],
            vec![
                RelayEndpoint {
                    relay_id: [6; 16],
                    token: token_b64([5; 16]),
                    name: "silencioso".into(),
                    udp: Some(silent.local_addr().unwrap().to_string()),
                    tls: None,
                    tls_name: None,
                },
                RelayEndpoint {
                    relay_id: [9; 16],
                    token: base64::engine::general_purpose::STANDARD.encode(second_token),
                    name: "segundo".into(),
                    udp: Some(addr),
                    tls: None,
                    tls_name: None,
                },
            ],
        );
        event(
            &mut events,
            |e| matches!(e, RelayEvent::Ready { relay_id, .. } if *relay_id == [9; 16]),
        )
        .await;
        client.send([5; 16], [6; 16], RelayKind::Udp, datagram_bytes());
        assert_eq!(client.status().entries[0].drops["not_ready"], 1);
        server.abort();
    }

    #[test]
    fn allocation_errors_are_explicit() {
        assert_eq!(
            alloc_error(wire::ErrCode::WrongRelay),
            "relay_id incorrecto"
        );
        assert_eq!(
            alloc_error(wire::ErrCode::UnsupportedVersion),
            "relay incompatible: se requiere relay-v2"
        );
        assert_eq!(
            alloc_error(wire::ErrCode::Malformed),
            "mensaje de relay inválido"
        );
    }

    #[tokio::test]
    async fn tls_reports_v2_errors_and_refuses_v1_alpn() {
        for code in [
            wire::ErrCode::WrongRelay,
            wire::ErrCode::UnsupportedVersion,
            wire::ErrCode::Malformed,
        ] {
            let (cfg, ca) = tls_config();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap().to_string();
            let server = tokio::spawn(async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut stream = tokio_rustls::TlsAcceptor::from(cfg)
                    .accept(tcp)
                    .await
                    .unwrap();
                let mut length = [0; 2];
                stream.read_exact(&mut length).await.unwrap();
                let mut body = vec![0; usize::from(u16::from_be_bytes(length))];
                stream.read_exact(&mut body).await.unwrap();
                assert!(
                    matches!(wire::parse(&body), Ok(wire::Message::Alloc { relay_id, .. }) if relay_id == [6; 16])
                );
                stream
                    .write_all(&wire::encode_frame(&wire::encode_alloc_err(code)).unwrap())
                    .await
                    .unwrap();
            });
            let (client, mut events) = client(Some(ca.0.clone()));
            client.open(
                [5; 16],
                vec![RelayEndpoint {
                    relay_id: [6; 16],
                    token: token_b64([5; 16]),
                    name: "lab".into(),
                    udp: None,
                    tls: Some(addr),
                    tls_name: Some("relay.test".into()),
                }],
            );
            event(&mut events, |e| matches!(e, RelayEvent::Down { .. })).await;
            assert_eq!(
                client.status().entries[0].last_error.as_deref(),
                Some(alloc_error(code))
            );
            server.await.unwrap();
        }
        let (cfg, ca) = tls_config();
        let mut cfg = (*cfg).clone();
        cfg.alpn_protocols = vec![b"atenea-relay/1".to_vec()];
        let (addr, _, server) = tls_server(Arc::new(cfg), false).await;
        let (client, mut events) = client(Some(ca.0.clone()));
        client.open(
            [5; 16],
            vec![RelayEndpoint {
                relay_id: [6; 16],
                token: token_b64([5; 16]),
                name: "lab".into(),
                udp: None,
                tls: Some(addr),
                tls_name: Some("relay.test".into()),
            }],
        );
        event(&mut events, |e| matches!(e, RelayEvent::Down { .. })).await;
        assert_eq!(
            client.status().entries[0].last_error.as_deref(),
            Some("relay incompatible: se requiere relay-v2")
        );
        server.abort();
    }
    fn client(ca_file: Option<std::path::PathBuf>) -> (RelayClient, mpsc::Receiver<RelayEvent>) {
        let (mut client, events) =
            RelayClient::new(RelayClientConfig { ca_file }, identity(), [2; 16], [1; 16]);
        client.timing = Timing {
            retry: Duration::from_millis(25),
            ping: Duration::from_millis(30),
            renew: Duration::from_millis(70),
            connect: Duration::from_secs(2),
            upgrade: Duration::from_millis(100),
            upgrade_max: Duration::from_millis(400),
        };
        (client, events)
    }
    async fn event(
        rx: &mut mpsc::Receiver<RelayEvent>,
        matches: impl Fn(&RelayEvent) -> bool,
    ) -> RelayEvent {
        let mut seen = Vec::new();
        let wanted = timeout(Duration::from_secs(4), async {
            loop {
                let e = rx.recv().await.expect("event channel");
                if matches(&e) {
                    return e;
                }
                seen.push(format!("{e:?}"));
            }
        })
        .await;
        wanted.unwrap_or_else(|_| panic!("relay event timeout; eventos vistos: {seen:#?}"))
    }

    /// macOS asignaba al hub (`[::]:0`) el puerto efímero de un socket IPv4 ajeno y el hub se quedaba sordo: ≈0,8 % de las
    /// pasadas de las pruebas del relay con unas decenas de sockets UDP abiertos en el equipo. Con 150 sockets IPv4 abiertos la
    /// colisión es ≈0,9 % por hub: sin la comprobación, 600 hubs fallan varias veces; con ella, ninguna. En Linux y Windows pasa
    /// siempre (el núcleo no mezcla las dos familias al elegir el puerto).
    #[tokio::test]
    async fn the_hub_socket_receives_ipv4_even_when_other_sockets_hold_ephemeral_ports() {
        let others: Vec<std::net::UdpSocket> = (0..150)
            .filter_map(|_| std::net::UdpSocket::bind("0.0.0.0:0").ok())
            .collect();
        let mut deaf = 0;
        for _ in 0..600 {
            let hub = bind_hub_socket().await.unwrap();
            if !receives_ipv4(&hub).await {
                deaf += 1;
            }
        }
        drop(others);
        assert_eq!(deaf, 0, "hubs que no reciben IPv4 de bucle local");
    }

    /// Un error de recepción no puede terminar el lector del hub: sin él, toda negociación UDP posterior acabaría en
    /// `udp_timeout` hasta reiniciar el agente. En Windows el ICMP «puerto inalcanzable» llega así; aquí lo provoca un
    /// socket conectado a un puerto cerrado.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_hub_reader_survives_receive_errors() {
        let closed = std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        socket.connect(closed).await.unwrap();
        let reader = tokio::spawn(read_hub(
            socket.clone(),
            Arc::new(Mutex::new(HashMap::new())),
            Arc::new(Mutex::new(BTreeMap::new())),
        ));
        socket.send(&[0]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!reader.is_finished());
        reader.abort();
    }

    async fn udp_server(
        relay_id: [u8; 16],
        reject: bool,
    ) -> (String, Arc<AtomicUsize>, JoinHandle<()>) {
        udp_server_on(
            UdpSocket::bind("127.0.0.1:0").await.unwrap(),
            relay_id,
            reject,
        )
    }

    /// Servidor sobre un socket ya abierto: un puerto que no se suelta no puede ocupar otra prueba en paralelo (soltarlo y volver
    /// a abrirlo daba `AddrInUse` de vez en cuando).
    fn udp_server_on(
        socket: UdpSocket,
        relay_id: [u8; 16],
        reject: bool,
    ) -> (String, Arc<AtomicUsize>, JoinHandle<()>) {
        let addr = socket.local_addr().unwrap().to_string();
        let allocations = Arc::new(AtomicUsize::new(0));
        let count = allocations.clone();
        let task = tokio::spawn(async move {
            let cookies = wire::CookieMaker::new([9; 32], relay_id);
            let mut buf = [0; wire::MAX_FRAME];
            loop {
                let (n, src) = socket.recv_from(&mut buf).await.unwrap();
                // Un datagrama ajeno (la sonda de 1 byte de `receives_ipv4` de otro hub que cayó en este puerto) no mata el servidor.
                let Ok(message) = wire::parse(&buf[..n]) else {
                    continue;
                };
                let response = match message {
                    wire::Message::CookieReq {
                        relay_id: requested,
                    } => {
                        assert_eq!(requested, relay_id);
                        assert_eq!(n, 64);
                        assert!(buf[19..n].iter().all(|b| *b == 0));
                        socket
                            .send_to(&wire::encode_cookie(&[99; 16], &[1; 16]), src)
                            .await
                            .unwrap();
                        let attacker = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                        attacker
                            .send_to(&wire::encode_cookie(&relay_id, &[1; 16]), src)
                            .await
                            .unwrap();
                        wire::encode_cookie(&relay_id, &cookies.cookie(src, now()))
                    }
                    wire::Message::Alloc {
                        relay_id,
                        cookie,
                        ts,
                        token,
                        sig,
                    } => {
                        assert!(cookies.verify(src, &cookie, now()));
                        let t = wire::RelayToken::parse(token).unwrap();
                        assert_eq!(t.relay_id, relay_id);
                        t.verify(
                            &[SigningKey::from_bytes(&[3; 32]).verifying_key().to_bytes()],
                            now(),
                        )
                        .unwrap();
                        assert!(wire::verify_alloc(
                            &t.src_identity_pub,
                            &relay_id,
                            &cookie,
                            ts,
                            token,
                            &sig
                        ));
                        count.fetch_add(1, Ordering::SeqCst);
                        if reject {
                            wire::encode_alloc_err(wire::ErrCode::Unauthorized)
                        } else {
                            wire::encode_alloc_ok(77, 120, true)
                        }
                    }
                    wire::Message::Ping { alloc_id, nonce } => {
                        wire::encode_ping(alloc_id, nonce, true)
                    }
                    wire::Message::Data { alloc_id, datagram } => {
                        assert_eq!(alloc_id, 77);
                        socket
                            .send_to(&wire::encode_data(999, &datagram_bytes()), src)
                            .await
                            .unwrap();
                        let attacker = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                        attacker
                            .send_to(&wire::encode_data(77, &datagram_bytes()), src)
                            .await
                            .unwrap();
                        socket
                            .send_to(&wire::encode_peer_state(77, false), src)
                            .await
                            .unwrap();
                        wire::encode_data(77, datagram)
                    }
                    _ => panic!("unexpected message"),
                };
                socket.send_to(&response, src).await.unwrap();
            }
        });
        (addr, allocations, task)
    }

    #[tokio::test]
    async fn udp_cookie_proof_data_rtt_renewal_and_close() {
        let (addr, allocations, server) = udp_server([6; 16], false).await;
        let (client, mut events) = client(None);
        let peer = [5; 16];
        client.open(
            peer,
            vec![RelayEndpoint {
                relay_id: [6; 16],
                token: token_b64(peer),
                name: "lab".into(),
                udp: Some(addr),
                tls: None,
                tls_name: None,
            }],
        );
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Ready {
                    kind: RelayKind::Udp,
                    ..
                }
            )
        })
        .await;
        client.send(peer, [6; 16], RelayKind::Udp, datagram_bytes());
        assert!(
            matches!(event(&mut events, |e| matches!(e, RelayEvent::Rx { .. })).await, RelayEvent::Rx { relay_id, datagram, .. } if relay_id == [6; 16] && datagram == datagram_bytes())
        );
        let mut legacy = datagram_bytes();
        legacy[0] = 1;
        client.send(peer, [6; 16], RelayKind::Udp, legacy);
        client.send(peer, [6; 16], RelayKind::Udp, vec![2, 3]);
        client.send(
            peer,
            [6; 16],
            RelayKind::Udp,
            vec![0; wire::MAX_RELAYED_DATAGRAM + 1],
        );
        client.send(peer, [6; 16], RelayKind::Tls, vec![1, 2]);
        timeout(Duration::from_secs(2), async {
            while allocations.load(Ordering::SeqCst) < 2 {
                event(&mut events, |e| matches!(e, RelayEvent::Rtt { .. })).await;
            }
        })
        .await
        .unwrap();
        let status = client.status();
        assert_eq!(status.allocations, 1);
        assert!(status.entries[0].rtt_ms.is_some());
        assert_eq!(status.entries[0].tx_packets, 1);
        assert_eq!(status.entries[0].rx_packets, 1);
        assert_eq!(status.entries[0].drops["oversized"], 1);
        assert_eq!(status.entries[0].drops["not_ready"], 1);
        assert_eq!(status.entries[0].drops["invalid_datagram"], 2);
        assert!(status.drops["unknown_origin_or_allocation"] >= 2);
        assert!(serde_json::to_value(status).unwrap()["entries"][0]["peer"].is_string());
        client.close(peer);
        assert_eq!(client.status().allocations, 0);
        assert!(client.hub.get().unwrap().routes.lock().unwrap().is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn allocation_error_emits_down() {
        let (addr, _, server) = udp_server([6; 16], true).await;
        let (client, mut events) = client(None);
        client.open(
            [5; 16],
            vec![RelayEndpoint {
                relay_id: [6; 16],
                token: token_b64([5; 16]),
                name: "lab".into(),
                udp: Some(addr),
                tls: None,
                tls_name: None,
            }],
        );
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Down {
                    kind: RelayKind::Udp,
                    ..
                }
            )
        })
        .await;
        assert_eq!(
            client.status().entries[0].last_error.as_deref(),
            Some("alloc_rejected")
        );
        server.abort();
    }

    struct TestCa(std::path::PathBuf);
    impl Drop for TestCa {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    fn tls_config() -> (Arc<rustls::ServerConfig>, TestCa) {
        // Contador propio: la marca de tiempo sola puede coincidir entre tests en paralelo (resolución de µs en macOS)
        // y un test acababa confiando en la CA de otro.
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let cert = rcgen::generate_simple_self_signed(vec!["relay.test".into()]).unwrap();
        let path = std::env::temp_dir().join(format!(
            "atenea-one-relay-ca-{}-{}-{}.pem",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, cert.cert.pem()).unwrap();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
        let mut cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key.into())
        .unwrap();
        cfg.alpn_protocols = vec![wire::ALPN.to_vec()];
        (Arc::new(cfg), TestCa(path))
    }
    async fn tls_server(
        cfg: Arc<rustls::ServerConfig>,
        reject: bool,
    ) -> (String, watch::Receiver<usize>, JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let (allocations, observed) = watch::channel(0);
        let task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let Ok(stream) = tokio_rustls::TlsAcceptor::from(cfg).accept(tcp).await else {
                return;
            };
            assert_eq!(
                stream.get_ref().1.protocol_version(),
                Some(rustls::ProtocolVersion::TLSv1_3)
            );
            assert_eq!(stream.get_ref().1.alpn_protocol(), Some(wire::ALPN));
            let mut decoder = wire::FrameDecoder::new();
            let mut stream = stream;
            let mut buf = [0; 2048];
            let mut first = true;
            loop {
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                decoder.push(&buf[..n]);
                while let Some(body) = decoder.next_frame().unwrap() {
                    let message = wire::parse(&body).unwrap();
                    if first {
                        assert!(matches!(message, wire::Message::Alloc { .. }));
                        first = false;
                    }
                    let response = match message {
                        wire::Message::Alloc {
                            relay_id,
                            cookie,
                            ts,
                            token,
                            sig,
                        } => {
                            assert_eq!(cookie, [0; 16]);
                            assert!(wire::verify_alloc(
                                &identity().verifying_key().to_bytes(),
                                &relay_id,
                                &cookie,
                                ts,
                                token,
                                &sig
                            ));
                            // Se notifica después de escribir la respuesta completa.
                            if reject {
                                wire::encode_alloc_err(wire::ErrCode::BadToken)
                            } else {
                                wire::encode_alloc_ok(88, 120, true)
                            }
                        }
                        wire::Message::Ping { alloc_id, nonce } => {
                            wire::encode_ping(alloc_id, nonce, true)
                        }
                        wire::Message::Data { alloc_id, datagram } => {
                            if stream
                                .write_all(
                                    &wire::encode_frame(&wire::encode_data(999, &datagram_bytes()))
                                        .unwrap(),
                                )
                                .await
                                .is_err()
                            {
                                return;
                            }
                            wire::encode_data(alloc_id, datagram)
                        }
                        _ => panic!("unexpected message"),
                    };
                    // Lecturas parciales reales, no solo el decoder aislado.
                    let frame = wire::encode_frame(&response).unwrap();
                    if stream.write_all(&frame[..1]).await.is_err()
                        || stream.write_all(&frame[1..]).await.is_err()
                    {
                        return;
                    }
                    if matches!(message, wire::Message::Alloc { .. }) {
                        allocations.send_modify(|count| *count += 1);
                    }
                }
            }
        });
        (addr, observed, task)
    }

    #[tokio::test]
    async fn udp_timeout_falls_back_to_tls_custom_ca_queue_and_renewal() {
        let (cfg, ca) = tls_config();
        let (addr, mut allocations, server) = tls_server(cfg, false).await;
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (mut client, mut events) = client(Some(ca.0.clone()));
        // Esta prueba mide fallback y renovación, no la pérdida de heartbeats. La fragmentación
        // TLS y la cola no deben competir con los ticks acelerados de las pruebas de timeout.
        client.timing.ping = Timing::default().ping;
        client.open(
            [5; 16],
            vec![RelayEndpoint {
                relay_id: [6; 16],
                token: token_b64([5; 16]),
                name: "lab".into(),
                udp: Some(silent.local_addr().unwrap().to_string()),
                tls: Some(addr),
                tls_name: Some("relay.test".into()),
            }],
        );
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Ready {
                    kind: RelayKind::Tls,
                    ..
                }
            )
        })
        .await;
        client.send([5; 16], [6; 16], RelayKind::Tls, datagram_bytes());
        assert!(
            matches!(event(&mut events, |e| matches!(e, RelayEvent::Rx { .. })).await, RelayEvent::Rx { relay_id, datagram, .. } if relay_id == [6; 16] && datagram == datagram_bytes())
        );
        for _ in 0..QUEUE + 10 {
            client.send([5; 16], [6; 16], RelayKind::Tls, datagram_bytes());
        }
        assert!(client.status().entries[0].drops["queue_full"] >= 10);
        timeout(
            Duration::from_secs(3),
            allocations.wait_for(|count| *count >= 2),
        )
        .await
        .expect("renovación TLS no observada")
        .expect("servidor TLS cerrado antes de renovar");
        assert!(client.status().entries[0].drops["invalid_message_or_allocation"] > 0);
        server.abort();
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Down {
                    kind: RelayKind::Tls,
                    ..
                }
            )
        })
        .await;
        client.close([5; 16]);
    }

    fn tls_and_udp_endpoint(udp: String, tls: String) -> RelayEndpoint {
        RelayEndpoint {
            relay_id: [6; 16],
            token: token_b64([5; 16]),
            name: "lab".into(),
            udp: Some(udp),
            tls: Some(tls),
            tls_name: Some("relay.test".into()),
        }
    }

    /// Tras reiniciar un relay la asignación se negocia por TLS porque UDP aún no responde. Cuando UDP
    /// vuelve, el cliente debe volver a UDP solo: sin cortar el par y sin pedir otra concesión.
    #[tokio::test]
    async fn tls_allocation_returns_to_udp_when_udp_recovers() {
        let (cfg, ca) = tls_config();
        let (tls_addr, _, tls) = tls_server(cfg, false).await;
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let udp_addr = silent.local_addr().unwrap().to_string();
        let (mut client, mut events) = client(Some(ca.0.clone()));
        client.timing.ping = Timing::default().ping;
        client.open(
            [5; 16],
            vec![tls_and_udp_endpoint(udp_addr.clone(), tls_addr)],
        );
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Ready {
                    kind: RelayKind::Tls,
                    ..
                }
            )
        })
        .await;
        assert_eq!(client.status().entries[0].transport, RelayKind::Tls);
        // UDP vuelve: el mismo puerto pasa de mudo a servidor real.
        let (_, udp_allocations, udp) = udp_server_on(silent, [6; 16], false);
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Ready {
                    kind: RelayKind::Udp,
                    ..
                }
            )
        })
        .await;
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Down {
                    kind: RelayKind::Tls,
                    ..
                }
            )
        })
        .await;
        let status = client.status();
        assert_eq!(status.entries[0].transport, RelayKind::Udp);
        assert_eq!(status.entries[0].state, "ready");
        assert!(udp_allocations.load(Ordering::SeqCst) >= 1);
        // Los datos ya van por UDP y vuelven por UDP.
        client.send([5; 16], [6; 16], RelayKind::Udp, datagram_bytes());
        assert!(matches!(
            event(&mut events, |e| matches!(e, RelayEvent::Rx { .. })).await,
            RelayEvent::Rx { kind: RelayKind::Udp, datagram, .. } if datagram == datagram_bytes()
        ));
        client.close([5; 16]);
        udp.abort();
        tls.abort();
    }

    /// Con UDP caído de verdad los sondeos fallan: la asignación TLS no se toca, no queda ninguna ruta UDP
    /// huérfana y el enlace sigue sirviendo datos.
    #[tokio::test]
    async fn failed_udp_probes_leave_the_tls_allocation_untouched() {
        let (cfg, ca) = tls_config();
        let (tls_addr, _, tls) = tls_server(cfg, false).await;
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let udp_addr = silent.local_addr().unwrap().to_string();
        let (mut client, mut events) = client(Some(ca.0.clone()));
        client.timing.ping = Timing::default().ping;
        client.open([5; 16], vec![tls_and_udp_endpoint(udp_addr, tls_addr)]);
        event(&mut events, |e| {
            matches!(
                e,
                RelayEvent::Ready {
                    kind: RelayKind::Tls,
                    ..
                }
            )
        })
        .await;
        // Varios sondeos fallidos (≈120, 320 y 720 ms con estos tiempos).
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let mut cookie_requests = 0;
        let mut buf = [0; 2048];
        while silent.try_recv_from(&mut buf).is_ok() {
            cookie_requests += 1;
        }
        // El primer intento de la concesión inicial envía 3; cada sondeo posterior, otros 3.
        assert!(
            cookie_requests >= 6,
            "no hubo sondeos de UDP: {cookie_requests}"
        );
        let status = client.status();
        assert_eq!(status.entries[0].transport, RelayKind::Tls);
        assert_eq!(status.entries[0].state, "ready");
        // Un sondeo en curso tiene su ruta (≈75 ms de cada ≥400 ms); una ruta huérfana, en cambio, nunca desaparecería.
        let mut absent = 0;
        for _ in 0..20 {
            if !client
                .hub
                .get()
                .unwrap()
                .routes
                .lock()
                .unwrap()
                .contains_key(&[5; 16])
            {
                absent += 1;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            absent >= 10,
            "ruta UDP huérfana tras un sondeo fallido: ausente en {absent} de 20 muestras"
        );
        client.send([5; 16], [6; 16], RelayKind::Tls, datagram_bytes());
        assert!(matches!(
            event(&mut events, |e| matches!(e, RelayEvent::Rx { .. })).await,
            RelayEvent::Rx {
                kind: RelayKind::Tls,
                ..
            }
        ));
        client.close([5; 16]);
        tls.abort();
    }

    #[tokio::test]
    async fn tls_rejects_wrong_name_and_untrusted_ca_and_alloc_error() {
        for (name, trusted, reject, expected) in [
            ("wrong.test", true, false, "tls_handshake"),
            ("relay.test", false, false, "tls_handshake"),
            ("relay.test", true, true, "alloc_rejected"),
        ] {
            let (cfg, ca) = tls_config();
            let (addr, _, server) = tls_server(cfg, reject).await;
            let (client, mut events) = client(trusted.then(|| ca.0.clone()));
            client.open(
                [5; 16],
                vec![RelayEndpoint {
                    relay_id: [6; 16],
                    token: token_b64([5; 16]),
                    name: "lab".into(),
                    udp: None,
                    tls: Some(addr),
                    tls_name: Some(name.into()),
                }],
            );
            event(&mut events, |e| matches!(e, RelayEvent::Down { .. })).await;
            assert_eq!(
                client.status().entries[0].last_error.as_deref(),
                Some(expected)
            );
            server.abort();
        }
    }

    #[tokio::test]
    async fn invalid_refresh_preserves_live_allocation() {
        let (addr, _, server) = udp_server([6; 16], false).await;
        let (client, mut events) = client(None);
        let mut endpoint = RelayEndpoint {
            relay_id: [6; 16],
            token: token_b64([5; 16]),
            name: "lab".into(),
            udp: Some(addr),
            tls: None,
            tls_name: None,
        };
        client.open([5; 16], vec![endpoint.clone()]);
        event(&mut events, |e| matches!(e, RelayEvent::Ready { .. })).await;
        endpoint.token = "invalid".into();
        client.open([5; 16], vec![endpoint]);
        client.send([5; 16], [6; 16], RelayKind::Udp, datagram_bytes());
        let observed = event(&mut events, |e| {
            matches!(e, RelayEvent::Down { .. } | RelayEvent::Rx { .. })
        })
        .await;
        assert!(matches!(observed, RelayEvent::Rx { .. }), "{observed:?}");
        server.abort();
    }

    #[tokio::test]
    async fn token_refresh_keeps_allocation_and_expiry_emits_down() {
        token_renewal_with_clock(false).await;
    }

    #[tokio::test]
    async fn rejected_refresh_keeps_old_deadline_and_fails_closed() {
        token_renewal_with_clock(true).await;
    }

    async fn token_renewal_with_clock(reject: bool) {
        use base64::Engine as _;
        use std::sync::atomic::AtomicU64;
        let base = now();
        let clock = Arc::new(AtomicU64::new(base));
        let server_clock = clock.clone();
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap().to_string();
        let (observed, mut allocations) = watch::channel((0, false));
        let (allow_refresh, mut allow_refresh_rx) = watch::channel(false);
        let server = tokio::spawn(async move {
            let cookies = wire::CookieMaker::new([9; 32], [6; 16]);
            let mut count = 0;
            let mut refresh_seen = false;
            let mut buf = [0; wire::MAX_FRAME];
            loop {
                let (n, src) = socket.recv_from(&mut buf).await.unwrap();
                let unix = server_clock.load(Ordering::SeqCst);
                let Ok(message) = wire::parse(&buf[..n]) else {
                    continue;
                };
                let response = match message {
                    wire::Message::CookieReq { .. } => {
                        wire::encode_cookie(&[6; 16], &cookies.cookie(src, unix))
                    }
                    wire::Message::Alloc {
                        relay_id,
                        cookie,
                        ts,
                        token,
                        sig,
                    } => {
                        assert!(cookies.verify(src, &cookie, unix));
                        assert!(unix.abs_diff(ts) <= 30);
                        let token_parsed = wire::RelayToken::parse(token).unwrap();
                        token_parsed
                            .verify(
                                &[SigningKey::from_bytes(&[3; 32]).verifying_key().to_bytes()],
                                unix,
                            )
                            .unwrap();
                        assert_eq!(relay_id, token_parsed.relay_id);
                        assert!(wire::verify_alloc(
                            &token_parsed.src_identity_pub,
                            &relay_id,
                            &cookie,
                            ts,
                            token,
                            &sig
                        ));
                        count += 1;
                        let refreshing = token_parsed.not_before == base + 240;
                        if refreshing && !refresh_seen {
                            refresh_seen = true;
                            observed.send_replace((count, refresh_seen));
                            allow_refresh_rx.wait_for(|allowed| *allowed).await.unwrap();
                        }
                        if reject && refreshing {
                            wire::encode_alloc_err(wire::ErrCode::RateLimited)
                        } else {
                            wire::encode_alloc_ok(77, 120, true)
                        }
                    }
                    wire::Message::Ping { alloc_id, nonce } => {
                        wire::encode_ping(alloc_id, nonce, true)
                    }
                    wire::Message::Data { alloc_id, datagram } => {
                        assert_eq!(alloc_id, 77);
                        wire::encode_data(alloc_id, datagram)
                    }
                    _ => panic!("unexpected relay message"),
                };
                socket.send_to(&response, src).await.unwrap();
                observed.send_replace((count, refresh_seen));
            }
        });
        let (mut client, mut events) = client(None);
        let client_clock = clock.clone();
        client.clock = Arc::new(move || client_clock.load(Ordering::SeqCst));
        client.timing = Timing::default();
        let make_token = |start, end| {
            base64::engine::general_purpose::STANDARD.encode(
                wire::RelayToken::issue(
                    &SigningKey::from_bytes(&[3; 32]),
                    [6; 16],
                    [1; 16],
                    [2; 16],
                    [5; 16],
                    identity().verifying_key().to_bytes(),
                    start,
                    end,
                    [4; 8],
                )
                .encode(),
            )
        };
        let mut endpoint = RelayEndpoint {
            relay_id: [6; 16],
            token: make_token(base, base + 300),
            name: "lab".into(),
            udp: Some(addr),
            tls: None,
            tls_name: None,
        };
        client.open([5; 16], vec![endpoint.clone()]);
        event(&mut events, |e| matches!(e, RelayEvent::Ready { .. })).await;
        // Encolar el RTT inicial antes de renovar: consumirlo NO confirma ALLOC_OK.
        timeout(Duration::from_secs(2), async {
            while client.status().entries[0].rtt_ms.is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(client.renewal_requests(base + 230).is_empty());
        clock.store(base + 240, Ordering::SeqCst);
        for peer in client.renewal_requests(base + 240) {
            endpoint.token = make_token(base + 240, base + 540);
            client.open(peer, vec![endpoint.clone()]);
            timeout(
                Duration::from_secs(2),
                allocations.wait_for(|(_, refresh_seen)| *refresh_seen),
            )
            .await
            .unwrap()
            .unwrap();
        }
        // El servidor ha recibido el refresco, pero todavía retiene ALLOC_OK/ERR.
        // Incluso con un RTT disponible, la credencial confirmada sigue siendo la vieja.
        event(&mut events, |e| matches!(e, RelayEvent::Rtt { .. })).await;
        assert!(client.status().entries[0].renew_at < base + 300);
        allow_refresh.send_replace(true);
        timeout(Duration::from_secs(2), async {
            loop {
                let status = client.status().entries[0].clone();
                assert_eq!(status.state, "ready", "{status:?}");
                let processed = if reject {
                    status.last_error.as_deref() == Some("alloc_rejected")
                } else {
                    status.renew_at > base + 300
                };
                if processed {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let after = client.status().entries[0].pings_sent;
        let before_jump = client.status().entries[0].clone();
        clock.store(base + if reject { 299 } else { 300 }, Ordering::SeqCst);
        client.send([5; 16], [6; 16], RelayKind::Udp, datagram_bytes());
        let received = event(&mut events, |e| {
            matches!(e, RelayEvent::Rx { .. } | RelayEvent::Down { .. })
        })
        .await;
        assert!(
            matches!(received, RelayEvent::Rx { .. }),
            "{received:?}; before_jump={before_jump:?}; after_jump={:?}",
            client.status().entries[0]
        );
        assert!(client.status().entries[0].pings_sent >= after);
        clock.store(base + if reject { 300 } else { 540 }, Ordering::SeqCst);
        // Despertar el select tras adelantar el reloj Unix inyectado, sin esperar
        // cinco segundos reales de heartbeat ni enviar un ALLOC nuevo.
        endpoint.token = make_token(base, base + 300);
        client.open([5; 16], vec![endpoint]);
        event(&mut events, |e| matches!(e, RelayEvent::Down { .. })).await;
        assert_eq!(
            client.status().entries[0].last_error.as_deref(),
            Some("token_expired")
        );
        assert!(allocations.borrow().0 <= 2, "no renewal storm");
        server.abort();
    }
}
