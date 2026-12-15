// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Presencia y rendezvous sin estado duradero; las pistas nunca autentican una ruta.
mod anchors;
mod auth;
pub mod config;
mod presence;
mod rate;
pub mod stun;
use atenea_one_identity::{DeviceId, NetworkId, PublicKey};
use axum::{
    Json, Router,
    body::{Bytes, to_bytes},
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use config::Config;
use presence::{Event, Presence};
use rate::Rates;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, watch};

#[derive(Debug)]
pub struct ApiError(StatusCode, &'static str);
impl ApiError {
    fn auth() -> Self {
        Self(StatusCode::UNAUTHORIZED, "invalid_signature")
    }
    fn invalid() -> Self {
        Self(StatusCode::FORBIDDEN, "invalid_config")
    }
    fn rate() -> Self {
        Self(StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    }
    fn unavailable() -> Self {
        Self(StatusCode::NOT_FOUND, "peer_unavailable")
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = (
            self.0,
            Json(json!({"error":{"code":self.1,"message":self.1}})),
        )
            .into_response();
        response
            .extensions_mut()
            .insert(atenea_one_observability::ErrorCode(self.1));
        response
    }
}
struct Memory {
    presences: HashMap<DeviceId, Presence>,
    nonces: auth::Nonces,
    announce: Rates<DeviceId>,
    /// Anuncios por origen (IPv4 o /64 IPv6), antes de leer el cuerpo y verificar la firma.
    announce_ip: Rates<IpAddr>,
    pair: Rates<(DeviceId, DeviceId)>,
    device: Rates<DeviceId>,
    relay_pair: rate::Window<(DeviceId, DeviceId)>,
    relay_device: rate::Window<DeviceId>,
    relay_grants: rate::Window<(DeviceId, DeviceId)>,
    polls_device: HashMap<DeviceId, usize>,
    polls_network: HashMap<NetworkId, usize>,
    seq: u64,
}
pub struct Coordinator {
    config: Config,
    anchors: Vec<PublicKey>,
    remote_anchors: RwLock<HashMap<NetworkId, PublicKey>>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    memory: Mutex<Memory>,
    polls: Semaphore,
    relay_signer: Option<atenea_one_identity::SigningKey>,
    pub metrics: atenea_one_observability::Metrics,
}
struct PollGuard {
    state: Arc<Coordinator>,
    device: DeviceId,
    network: NetworkId,
}
impl Drop for PollGuard {
    fn drop(&mut self) {
        let mut m = self
            .state
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = m.polls_device.get_mut(&self.device) {
            *count -= 1;
            if *count == 0 {
                m.polls_device.remove(&self.device);
            }
        }
        if let Some(count) = m.polls_network.get_mut(&self.network) {
            *count -= 1;
            if *count == 0 {
                m.polls_network.remove(&self.network);
            }
        }
    }
}
impl Coordinator {
    pub fn new(config: Config) -> Result<Arc<Self>, &'static str> {
        Self::with_clock(
            config,
            Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            }),
        )
    }
    pub fn with_clock(
        config: Config,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Result<Arc<Self>, &'static str> {
        let anchors = config.validate()?;
        let relay_signer = config.relay_signing_key()?;
        Ok(Arc::new(Self {
            memory: Mutex::new(Memory {
                presences: HashMap::new(),
                nonces: auth::Nonces::new(config.max_nonces),
                announce: Rates::new(config.max_rate_entries),
                announce_ip: Rates::new(config.max_rate_entries),
                pair: Rates::new(config.max_rate_entries),
                device: Rates::new(config.max_rate_entries),
                relay_pair: rate::Window::new(config.max_rate_entries, 5, 1),
                relay_device: rate::Window::new(config.max_rate_entries, 60, 10),
                // Dos emisiones/minuto: cuatro concesiones direccionales, cada una con ≤4 tokens.
                relay_grants: rate::Window::new(config.max_rate_entries, 60, 2),
                polls_device: HashMap::new(),
                polls_network: HashMap::new(),
                seq: 0,
            }),
            polls: Semaphore::new(config.max_long_polls),
            config,
            anchors,
            remote_anchors: Default::default(),
            clock,
            relay_signer,
            metrics: Default::default(),
        }))
    }
    pub fn sweep(&self) {
        presence::sweep(
            &mut self
                .memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .presences,
            (self.clock)(),
        );
    }
    /// Estáticas (valen para cualquier red) ∪ la raíz remota de **esa** red (ADR-018 § 3.4 y § 4).
    fn anchors_for(&self, network: &NetworkId) -> Vec<PublicKey> {
        let mut all = self.anchors.clone();
        if let Some(k) = self
            .remote_anchors
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(network)
            && !all.contains(k)
        {
            all.push(*k);
        }
        all
    }
    /// Una consulta al control plane. `Ok(n)`: anclas remotas ahora vigentes. Si falla, no cambia nada.
    pub fn refresh_anchors(&self) -> Result<usize, &'static str> {
        let source = self
            .config
            .anchors_source
            .as_ref()
            .ok_or("anchors_source no configurado")?;
        let list = anchors::fetch(source)?;
        let n = list.len();
        *self
            .remote_anchors
            .write()
            .unwrap_or_else(PoisonError::into_inner) = list;
        Ok(n)
    }
    /// Sondeo periódico; sin `anchors_source` termina de inmediato. Falla estática: ante error conserva la lista.
    pub async fn run_anchors(self: Arc<Self>, mut stop: watch::Receiver<bool>) {
        let Some(source) = &self.config.anchors_source else {
            return;
        };
        let mut interval = tokio::time::interval(Duration::from_secs(source.interval_secs));
        let mut last = None;
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let me = Arc::clone(&self);
                    match tokio::task::spawn_blocking(move || me.refresh_anchors()).await {
                        Ok(Ok(n)) => {
                            if last != Some(n) {
                                tracing::info!(anclas_remotas = n, "anclas remotas actualizadas");
                                last = Some(n);
                            }
                        }
                        Ok(Err(e)) => tracing::warn!(error = e, "anclas remotas: se conserva la última lista"),
                        Err(_) => tracing::warn!("anclas remotas: tarea abortada"),
                    }
                }
                changed = stop.changed() => { if changed.is_err() || *stop.borrow() { break; } }
            }
        }
    }
    pub async fn run_sweeper(self: Arc<Self>, mut stop: watch::Receiver<bool>) {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! { _=interval.tick()=>self.sweep(), changed=stop.changed()=>{if changed.is_err() || *stop.borrow(){break;}} }
        }
    }
    pub fn metrics_text(&self) -> String {
        self.sweep();
        format!(
            "{}# TYPE atenea_one_presences gauge\natenea_one_presences {}\n# TYPE atenea_one_long_polls gauge\natenea_one_long_polls {}\n",
            self.metrics.encode(),
            self.memory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .presences
                .len(),
            self.config.max_long_polls - self.polls.available_permits()
        )
    }
}
pub fn router(state: Arc<Coordinator>) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/v1/announce", post(announce))
        .route("/v1/rendezvous", post(rendezvous))
        .route("/v1/relay", post(relay))
        .route("/v1/events", get(events))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "not_found") })
        .method_not_allowed_fallback(|| async {
            ApiError(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed")
        })
        .layer(axum::middleware::from_fn_with_state(
            (REQUEST_TIMEOUT, EVENTS_TIMEOUT),
            request_timeout,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.metrics.clone(),
            atenea_one_observability::record,
        ))
        .with_state(state)
}
/// Plazo de una petición, cuerpo incluido: el cuerpo se lee antes de autenticar y, sin plazo, un
/// cliente lento retiene la conexión.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// El long-poll de eventos espera hasta 30 s por contrato: su plazo es mayor, no inexistente.
const EVENTS_TIMEOUT: Duration = Duration::from_secs(40);
async fn request_timeout(
    State((general, events)): State<(Duration, Duration)>,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let limit = if request.uri().path() == "/v1/events" {
        events
    } else {
        general
    };
    match tokio::time::timeout(limit, next.run(request)).await {
        Ok(response) => response,
        Err(_) => ApiError(StatusCode::REQUEST_TIMEOUT, "request_timeout").into_response(),
    }
}
/// Solo el anuncio lleva una configuración firmada; el resto de peticiones son un JSON breve o no tienen cuerpo, y
/// no deben leerse hasta `max_body_bytes` antes de verificar la firma.
const SMALL_BODY_BYTES: usize = 16 * 1024;
async fn body(request: Request, max: usize) -> Result<(Method, Uri, HeaderMap, Bytes), ApiError> {
    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, max)
        .await
        .map_err(|_| ApiError(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large"))?;
    Ok((parts.method, parts.uri, parts.headers, bytes))
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(bytes).map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid_request"))
}
async fn health(State(s): State<Arc<Coordinator>>) -> Json<Value> {
    s.sweep();
    Json(
        json!({"status":"ok","presence":s.memory.lock().unwrap_or_else(PoisonError::into_inner).presences.len()}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Announce {
    config: String,
    candidates: Vec<SocketAddr>,
}
async fn announce(
    State(s): State<Arc<Coordinator>>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|v| v.0.ip())
        .ok_or(ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "missing_remote_address",
        ))?;
    let observed = client_ip(&s.config, peer, request.headers());
    // Antes de leer hasta `max_body_bytes` y verificar la firma: el límite por dispositivo llega después y no
    // frena a quien inventa configuraciones.
    let per_minute = s.config.announce_per_ip_per_minute;
    if !s
        .memory
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .announce_ip
        .allow(
            ip_group(observed),
            (s.clock)(),
            f64::from(per_minute) / 60.0,
            per_minute,
        )
    {
        return Err(ApiError::rate());
    }
    let (method, uri, headers, bytes) = body(request, s.config.max_body_bytes).await?;
    let now = (s.clock)();
    let req = auth::parse(&headers, now)?;
    let data: Announce = decode(&bytes)?;
    let file = STANDARD
        .decode(data.config)
        .map_err(|_| ApiError::invalid())?;
    // La red declarada elige las anclas; `inspect_config` comprueba después que es la del certificado firmado.
    let network = atenea_one_identity::claimed_network(&file).ok_or_else(ApiError::invalid)?;
    let (_, config) = atenea_one_identity::inspect_config(&file, &s.anchors_for(&network), now)
        .map_err(|_| ApiError::invalid())?;
    if config.device_id != req.device_id {
        return Err(ApiError::auth());
    }
    let candidates = atenea_one_nat_traversal::sanitize_candidates(data.candidates, 8);
    let mut m = s.memory.lock().unwrap_or_else(PoisonError::into_inner);
    presence::sweep(&mut m.presences, now);
    // La presencia va por `device_id`: otra red no puede quedarse con la de un dispositivo conectado.
    if m.presences
        .get(&req.device_id)
        .is_some_and(|p| p.network_id != config.network_id)
    {
        return Err(ApiError::invalid());
    }
    m.nonces.verify(
        &req,
        config.network_id,
        &config.identity_pubkey,
        (&method, &uri),
        &bytes,
        now,
    )?;
    if !m.announce.allow(
        req.device_id,
        now,
        1.0 / s.config.announce_interval_secs as f64,
        1,
    ) {
        return Err(ApiError::rate());
    }
    if !m.presences.contains_key(&req.device_id) && m.presences.len() >= s.config.max_presences {
        return Err(ApiError::rate());
    }
    let expires = now
        .saturating_add(s.config.presence_ttl_secs)
        .min(config.not_after.saturating_add(30));
    let notify = m
        .presences
        .get(&req.device_id)
        .map(|p| p.notify.clone())
        .unwrap_or_default();
    notify.notify_waiters();
    m.presences.insert(
        req.device_id,
        Presence {
            network_id: config.network_id,
            identity_pubkey: config.identity_pubkey,
            peers: config.peers.iter().map(|p| p.device_id).collect(),
            candidates,
            expires,
            events: VecDeque::new(),
            notify,
        },
    );
    Ok(Json(
        json!({"ttl_secs":expires.saturating_sub(now),"observed_ip":observed}),
    ))
}
/// Origen del cliente: `X-Real-IP` solo si la conexión viene de un proxy de confianza y trae una única cabecera
/// (como el control plane); si no, el par TCP. Detrás de Caddy, el par TCP es Caddy.
fn client_ip(config: &Config, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    let trusted = config.trusted_proxies.iter().any(|n| n.contains(&peer));
    if trusted
        && headers.get_all("x-real-ip").iter().count() == 1
        && let Some(ip) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok())
    {
        return ip;
    }
    peer
}

/// Clave de cuota por origen: IPv6 por /64 (lo que se entrega a un solo cliente).
fn ip_group(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v) => IpAddr::V6(std::net::Ipv6Addr::from(u128::from(v) & !0u128 << 64)),
        v4 => v4,
    }
}
fn authenticate(
    m: &mut Memory,
    headers: &HeaderMap,
    method: &Method,
    uri: &Uri,
    bytes: &[u8],
    now: u64,
) -> Result<DeviceId, ApiError> {
    let req = auth::parse(headers, now)?;
    presence::sweep(&mut m.presences, now);
    let presence = m
        .presences
        .get(&req.device_id)
        .ok_or(ApiError(StatusCode::CONFLICT, "not_announced"))?;
    m.nonces.verify(
        &req,
        presence.network_id,
        &presence.identity_pubkey,
        (method, uri),
        bytes,
        now,
    )?;
    Ok(req.device_id)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rendezvous {
    peer: String,
}
async fn rendezvous(
    State(s): State<Arc<Coordinator>>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let (method, uri, headers, bytes) =
        body(request, s.config.max_body_bytes.min(SMALL_BODY_BYTES)).await?;
    let now = (s.clock)();
    let data: Rendezvous = decode(&bytes)?;
    let peer: DeviceId = hex::decode(data.peer)
        .ok()
        .and_then(|p| p.try_into().ok())
        .ok_or_else(ApiError::unavailable)?;
    let mut m = s.memory.lock().unwrap_or_else(PoisonError::into_inner);
    let id = authenticate(&mut m, &headers, &method, &uri, &bytes, now)?;
    if !m.device.allow(
        id,
        now,
        f64::from(s.config.rendezvous_per_minute) / 60.0,
        s.config.rendezvous_per_minute,
    ) || !m.pair.allow(
        (id, peer),
        now,
        1.0 / s.config.rendezvous_pair_interval_secs as f64,
        1,
    ) {
        return Err(ApiError::rate());
    }
    let (own, target) = authorized_pair(&m, id, peer)?;
    let candidates = target.candidates.clone();
    let own_candidates = own.candidates.clone();
    m.seq = m.seq.wrapping_add(1);
    let event = Event::Connect {
        peer: hex::encode(id),
        candidates: own_candidates,
        seq: m.seq,
    };
    if let Some(target) = m.presences.get_mut(&peer) {
        target.enqueue(event, now);
    }
    Ok(Json(
        json!({"peer":hex::encode(peer),"candidates":candidates}),
    ))
}
fn authorized_pair(
    m: &Memory,
    id: DeviceId,
    peer: DeviceId,
) -> Result<(&Presence, &Presence), ApiError> {
    let own = m.presences.get(&id).ok_or_else(ApiError::auth)?;
    let target = m
        .presences
        .get(&peer)
        .filter(|target| {
            target.network_id == own.network_id
                && own.peers.binary_search(&peer).is_ok()
                && target.peers.binary_search(&id).is_ok()
        })
        .ok_or_else(ApiError::unavailable)?;
    Ok((own, target))
}

async fn relay(
    State(s): State<Arc<Coordinator>>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let (method, uri, headers, bytes) =
        body(request, s.config.max_body_bytes.min(SMALL_BODY_BYTES)).await?;
    let now = (s.clock)();
    let data: Rendezvous = decode(&bytes)?;
    let peer: DeviceId = hex::decode(data.peer)
        .ok()
        .and_then(|p| p.try_into().ok())
        .ok_or_else(ApiError::unavailable)?;
    let mut m = s.memory.lock().unwrap_or_else(PoisonError::into_inner);
    let id = authenticate(&mut m, &headers, &method, &uri, &bytes, now)?;
    let signer = s
        .relay_signer
        .as_ref()
        .filter(|_| !s.config.relays.is_empty())
        .ok_or(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "relay_unavailable",
        ))?;
    let pair = if id < peer { (id, peer) } else { (peer, id) };
    if !m.relay_device.allow(id, now) {
        return Err(ApiError::rate());
    }
    let (own, target) = authorized_pair(&m, id, peer)?;
    let network = own.network_id;
    let own_key = own.identity_pubkey;
    let target_key = target.identity_pubkey;
    if !m.relay_pair.allow(pair, now) || !m.relay_grants.allow(pair, now) {
        return Err(ApiError::rate());
    }
    let issue = |relay: &config::Relay, src, dst, key| {
        let random = atenea_one_identity::generate_seed();
        STANDARD.encode(
            atenea_one_relay_core::RelayToken::issue(
                signer,
                relay.relay_id.0,
                network,
                src,
                dst,
                key,
                now,
                now.saturating_add(s.config.relay_token_ttl_secs),
                std::array::from_fn(|i| random[i]),
            )
            .encode(),
        )
    };
    let mut relays = Vec::with_capacity(s.config.relays.len());
    let mut inverse = Vec::with_capacity(s.config.relays.len());
    for relay in &s.config.relays {
        relays.push(presence::RelayGrant {
            relay: relay.clone(),
            token: issue(relay, id, peer, own_key),
        });
        inverse.push(presence::RelayGrant {
            relay: relay.clone(),
            token: issue(relay, peer, id, target_key),
        });
    }
    atenea_one_observability::event(
        atenea_one_observability::Event::RelayTokensIssued,
        (2 * s.config.relays.len()) as u64,
    );
    m.seq = m.seq.wrapping_add(1);
    let event = Event::Relay {
        peer: hex::encode(id),
        relays: inverse,
        ttl_secs: s.config.relay_token_ttl_secs,
        seq: m.seq,
    };
    if let Some(target) = m.presences.get_mut(&peer) {
        target.enqueue(event, now);
    }
    Ok(Json(
        json!({"relays":relays,"ttl_secs":s.config.relay_token_ttl_secs}),
    ))
}
async fn events(
    State(s): State<Arc<Coordinator>>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let (method, uri, headers, bytes) =
        body(request, s.config.max_body_bytes.min(SMALL_BODY_BYTES)).await?;
    let wait = match uri.query() {
        None => 25,
        Some(q) => q
            .strip_prefix("wait=")
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|n| *n <= 30)
            .ok_or(ApiError(StatusCode::BAD_REQUEST, "invalid_request"))?,
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
    let (id, _permit, _quota) = {
        let mut m = s.memory.lock().unwrap_or_else(PoisonError::into_inner);
        let id = authenticate(&mut m, &headers, &method, &uri, &bytes, (s.clock)())?;
        let network = m.presences.get(&id).ok_or_else(ApiError::auth)?.network_id;
        if m.polls_device.get(&id).copied().unwrap_or(0) >= 2
            || m.polls_network.get(&network).copied().unwrap_or(0)
                >= s.config.max_long_polls.div_ceil(4).max(1)
        {
            return Err(ApiError::rate());
        }
        let permit = s.polls.try_acquire().map_err(|_| ApiError::rate())?;
        *m.polls_device.entry(id).or_default() += 1;
        *m.polls_network.entry(network).or_default() += 1;
        let quota = PollGuard {
            state: s.clone(),
            device: id,
            network,
        };
        (id, permit, quota)
    };
    loop {
        let notify = {
            let m = s.memory.lock().unwrap_or_else(PoisonError::into_inner);
            m.presences
                .get(&id)
                .map(|p| p.notify.clone())
                .ok_or(ApiError(StatusCode::CONFLICT, "not_announced"))?
        };
        // Registrar antes de leer la cola evita perder una notificación entre lectura y espera.
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let (queued, expires) = {
            let mut m = s.memory.lock().unwrap_or_else(PoisonError::into_inner);
            presence::sweep(&mut m.presences, (s.clock)());
            let p = m
                .presences
                .get_mut(&id)
                .ok_or(ApiError(StatusCode::CONFLICT, "not_announced"))?;
            (p.drain((s.clock)()), p.expires)
        };
        if !queued.is_empty() || tokio::time::Instant::now() >= deadline {
            return Ok(Json(json!({"events":queued})));
        }
        let remaining = Duration::from_secs(expires.saturating_sub((s.clock)()));
        let until = deadline.min(tokio::time::Instant::now() + remaining);
        tokio::select! { _=notified=>{}, _=tokio::time::sleep_until(until)=>{} }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn peticion_lenta_se_corta_con_408_y_el_long_poll_tiene_su_plazo() {
        let app = Router::new()
            .route("/lenta", get(std::future::pending::<&'static str>))
            .route(
                "/v1/events",
                get(|| async {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    "listo"
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                (Duration::from_millis(50), Duration::from_secs(5)),
                request_timeout,
            ));
        let request = |path: &str| {
            axum::http::Request::builder()
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let cut = app.clone().oneshot(request("/lenta")).await.unwrap();
        assert_eq!(cut.status(), StatusCode::REQUEST_TIMEOUT);
        // Tarda más que el plazo general (50 ms) pero cabe en el suyo.
        let poll = app.oneshot(request("/v1/events")).await.unwrap();
        assert_eq!(poll.status(), StatusCode::OK);
    }
}
