// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
use crate::{AppState, api::ApiError, audit, networks};
use axum::{
    Json,
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::net::SocketAddr;
use uuid::Uuid;
pub fn name(value: &str) -> Result<&str, ApiError> {
    if value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err(ApiError::bad("invalid_name"));
    }
    let value = value.trim();
    if !(1..=64).contains(&value.chars().count()) {
        return Err(ApiError::bad("invalid_name"));
    }
    Ok(value)
}
fn role(value: &Value) -> Result<&str, ApiError> {
    match value.as_str() {
        Some(role @ ("device" | "server")) => Ok(role),
        _ => Err(ApiError::bad("invalid_request")),
    }
}
fn present_role<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}
#[derive(Deserialize)]
pub struct Token {
    ttl_secs: u64,
    #[serde(default)]
    auto_approve: bool,
    #[serde(default, deserialize_with = "present_role")]
    role: Option<Value>,
}
pub async fn token(
    State(s): State<AppState>,
    Path(net): Path<Uuid>,
    Query(q): Query<networks::CodeQuery>,
    h: HeaderMap,
    Json(b): Json<Token>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    let with_connectivity = q.wants_connectivity()?;
    let (u, org, enroller_only) = networks::access_enroll(&s, &h, net).await?;
    // ADR-028 D6: quien solo es `enroller` aprueba con la huella completa; un código `auto_approve` se la saltaría.
    if enroller_only && b.auto_approve {
        return Err(ApiError::forbidden("forbidden"));
    }
    let role = b.role.as_ref().map(role).transpose()?.unwrap_or("device");
    if !(60..=86400).contains(&b.ttl_secs) {
        return Err(ApiError::bad("invalid_ttl"));
    }
    let mut tx = s.pool.begin().await?;
    let (id, body) = issue_token(
        &s,
        &mut tx,
        net,
        b.ttl_secs,
        b.auto_approve,
        role,
        with_connectivity,
        Some(u),
        None,
    )
    .await?;
    audit::record(
        &mut tx,
        "user",
        u,
        Some(org),
        Some(net),
        "token.create",
        id,
        json!({"auto_approve":b.auto_approve,"role":role}),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, TOKEN_HEADERS, Json(body)))
}
/// Un token nunca debe quedar en cachés intermedias.
pub const TOKEN_HEADERS: [(&str, &str); 2] = [
    ("cache-control", "no-store"),
    ("x-content-type-options", "nosniff"),
];
/// Crea el token de unión y la respuesta que lo muestra una sola vez. El autor es un usuario o un dispositivo
/// delegado (ADR-026); la auditoría es de quien llama.
#[allow(clippy::too_many_arguments)]
pub async fn issue_token(
    s: &AppState,
    tx: &mut sqlx::PgConnection,
    net: Uuid,
    ttl_secs: u64,
    auto_approve: bool,
    role: &str,
    with_connectivity: bool,
    user: Option<Uuid>,
    device: Option<Uuid>,
) -> Result<(Uuid, Value), ApiError> {
    let raw = URL_SAFE_NO_PAD.encode(atenea_one_identity::generate_seed());
    let id = Uuid::now_v7();
    let expires = chrono::Utc::now() + chrono::Duration::seconds(ttl_secs as i64);
    let r = sqlx::query("SELECT root_anchor,name FROM networks WHERE id=$1")
        .bind(net)
        .fetch_one(&mut *tx)
        .await?;
    let (root, net_name): (Vec<u8>, String) = (r.get("root_anchor"), r.get("name"));
    // Un nombre o URL que no caben en el código (con el bloque de conectividad incluido) no impiden crear el
    // token: `code` es null y el operador puede pedirlo con `?conectividad=0`.
    let code = networks::join_code(s, net, &net_name, &root, Some(&raw), with_connectivity).ok();
    let connectivity = if code.is_some() {
        networks::connectivity_json(s, with_connectivity)
    } else {
        Value::Null
    };
    let anchor: [u8; 32] = root
        .as_slice()
        .try_into()
        .map_err(|_| ApiError::internal())?;
    let fingerprint = atenea_one_identity::anchor_fingerprint(&anchor);
    sqlx::query("INSERT INTO enrollment_tokens(id,network_id,token_hash,created_by,created_by_device,expires_at,auto_approve,role) VALUES($1,$2,$3,$4,$5,$6,$7,$8)").bind(id).bind(net).bind(Sha256::digest(raw.as_bytes()).as_slice()).bind(user).bind(device).bind(expires).bind(auto_approve).bind(role).execute(&mut *tx).await?;
    Ok((
        id,
        json!({"token":raw,"expires_at":expires,"join":{"url":s.config.public_url,"token":raw,"network_id":net,"root_anchor":hex::encode(root)},"code":code,"root_anchor_fingerprint":fingerprint,"connectivity":connectivity}),
    ))
}
#[derive(Deserialize)]
pub struct Enrollment {
    token: String,
    bundle: String,
    name: String,
    #[serde(default)]
    name_auto: bool,
    #[serde(default)]
    config_v3: bool,
}
pub async fn enroll(
    State(s): State<AppState>,
    source: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    h: HeaderMap,
    Json(b): Json<Enrollment>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let ip = crate::client_ip(&s.config, source.map(|a| a.0.0.ip()), &h);
    crate::take(&s.rate, crate::ip_group(ip), s.config.enroll_per_minute)?;
    let (name, bytes, bundle) = validated(&b.name, &b.bundle)?;
    let dev = Uuid::from_bytes(bundle.device_id);
    let mut tx = s.pool.begin().await?;
    let hash = Sha256::digest(b.token.as_bytes());
    let invalid = || ApiError::new(StatusCode::UNAUTHORIZED, "invalid_token");
    // Mismo orden de bloqueo que `revoke_in` (red y después tokens): consumir el token antes de bloquear la red
    // dejaba a ambas transacciones esperando a la otra. La lectura sin bloqueo solo localiza la red; el `UPDATE`
    // vuelve a comprobarlo todo con la red ya bloqueada.
    let net: Uuid = sqlx::query_scalar("SELECT network_id FROM enrollment_tokens WHERE token_hash=$1 AND consumed_at IS NULL AND expires_at>now()")
        .bind(hash.as_slice())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(invalid)?;
    sqlx::query("SELECT id FROM networks WHERE id=$1 FOR UPDATE")
        .bind(net)
        .execute(&mut *tx)
        .await?;
    let row=sqlx::query("UPDATE enrollment_tokens SET consumed_at=now(),consumed_by_device=$2 WHERE token_hash=$1 AND network_id=$3 AND consumed_at IS NULL AND expires_at>now() RETURNING auto_approve,role,created_by_device").bind(hash.as_slice()).bind(dev).bind(net).fetch_optional(&mut *tx).await?.ok_or_else(invalid)?;
    let auto: bool = row.get("auto_approve");
    networks::check_device_quota(&mut tx, net, s.config.personal_max_devices).await?;
    insert(
        &mut tx,
        net,
        dev,
        name,
        b.name_auto,
        bytes,
        &bundle,
        "token",
        &row.get::<String, _>("role"),
        b.config_v3,
    )
    .await?;
    // Quién lo dio de alta (ADR-026): nulo si el código lo creó un usuario.
    sqlx::query("UPDATE devices SET enrolled_by_device=$2 WHERE id=$1")
        .bind(dev)
        .bind(row.get::<Option<Uuid>, _>("created_by_device"))
        .execute(&mut *tx)
        .await?;
    if auto {
        approve_pending(&mut tx, net, dev).await?;
    }
    let org: Uuid = sqlx::query_scalar("SELECT org_id FROM networks WHERE id=$1")
        .bind(net)
        .fetch_one(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        "device",
        dev,
        Some(org),
        Some(net),
        "device.enroll",
        dev,
        json!({"auto_approve":auto}),
    )
    .await?;
    tx.commit().await?;
    s.panel.changed(net, "devices");
    s.panel.changed(net, "audit");
    Ok((
        StatusCode::CREATED,
        Json(json!({"device_id":dev,"network_id":net,"status":if auto{"approved"}else{"pending"}})),
    ))
}
/// Valida nombre y bundle (compartido por `enroll` y `request_join`).
fn validated<'a>(
    name_in: &'a str,
    bundle_hex: &str,
) -> Result<(&'a str, Vec<u8>, atenea_one_identity::DeviceBundle), ApiError> {
    let name = name(name_in)?;
    let bytes = hex::decode(bundle_hex).map_err(|_| ApiError::bad("invalid_bundle"))?;
    let bundle = atenea_one_identity::DeviceBundle::parse(&bytes)
        .map_err(|_| ApiError::bad("invalid_bundle"))?;
    bundle
        .verify()
        .map_err(|_| ApiError::bad("invalid_bundle"))?;
    Ok((name, bytes, bundle))
}
#[allow(clippy::too_many_arguments)]
async fn insert(
    tx: &mut sqlx::PgConnection,
    net: Uuid,
    dev: Uuid,
    name: &str,
    name_auto: bool,
    bytes: Vec<u8>,
    bundle: &atenea_one_identity::DeviceBundle,
    origin: &str,
    role: &str,
    config_v3: bool,
) -> Result<(), ApiError> {
    sqlx::query("INSERT INTO devices(id,network_id,name,status,noise_pubkey,identity_pubkey,bundle,name_source,hostname,join_origin,role,config_v3) VALUES($1,$2,$3,'pending',$4,$5,$6,$7,$8,$9,$10,$11)").bind(dev).bind(net).bind(name).bind(bundle.noise_pubkey.as_slice()).bind(bundle.identity_pubkey.as_slice()).bind(bytes).bind(if name_auto { "device" } else { "admin" }).bind(name_auto.then_some(name)).bind(origin).bind(role).bind(config_v3).execute(tx).await?;
    Ok(())
}
#[derive(Deserialize)]
pub struct JoinRequest {
    bundle: String,
    name: String,
    #[serde(default)]
    name_auto: bool,
    #[serde(default)]
    config_v3: bool,
}
/// Solicitud de unión sin token (red `con_solicitud`): crea un dispositivo `pending` que un
/// administrador aprueba comparando huellas. Red inexistente y red cerrada responden igual.
pub async fn request_join(
    State(s): State<AppState>,
    source: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    Path(net): Path<Uuid>,
    h: HeaderMap,
    Json(b): Json<JoinRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let ip = crate::client_ip(&s.config, source.map(|a| a.0.0.ip()), &h);
    crate::take(&s.rate, crate::ip_group(ip), s.config.enroll_per_minute)?;
    let (name, bytes, bundle) = validated(&b.name, &b.bundle)?;
    let dev = Uuid::from_bytes(bundle.device_id);
    let mut tx = s.pool.begin().await?;
    // La fila de la red serializa el conteo y la inserción entre solicitudes concurrentes.
    let org: Uuid = sqlx::query_scalar(
        "SELECT org_id FROM networks WHERE id=$1 AND join_policy='con_solicitud' FOR UPDATE",
    )
    .bind(net)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    sqlx::query("DELETE FROM devices WHERE network_id=$1 AND status='pending' AND join_origin='request' AND enrolled_at < now() - $2 * interval '1 second'")
        .bind(net)
        .bind(s.config.join_request_ttl_secs as i64)
        .execute(&mut *tx)
        .await?;
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM devices WHERE network_id=$1 AND status='pending' AND join_origin='request'")
        .bind(net)
        .fetch_one(&mut *tx)
        .await?;
    if pending >= i64::from(s.config.max_pending_join_requests) {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_pending",
        ));
    }
    networks::check_device_quota(&mut tx, net, s.config.personal_max_devices).await?;
    insert(
        &mut tx,
        net,
        dev,
        name,
        b.name_auto,
        bytes,
        &bundle,
        "request",
        "device",
        b.config_v3,
    )
    .await?;
    audit::record(
        &mut tx,
        "device",
        dev,
        Some(org),
        Some(net),
        "device.join_requested",
        dev,
        json!({"fingerprint":bundle.fingerprint(),"name_auto":b.name_auto}),
    )
    .await?;
    tx.commit().await?;
    s.panel.changed(net, "devices");
    s.panel.changed(net, "audit");
    Ok((
        StatusCode::CREATED,
        Json(json!({"device_id":dev,"network_id":net,"status":"pending"})),
    ))
}
/// `?revocados=0` omite los dispositivos revocados (que nunca se borran y crecen sin límite en redes con rotación);
/// `1` o ausente, el inventario completo.
#[derive(Deserialize)]
pub struct ListQuery {
    revocados: Option<String>,
}
pub async fn list(
    State(s): State<AppState>,
    Path(net): Path<Uuid>,
    Query(q): Query<ListQuery>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let with_revoked = match q.revocados.as_deref() {
        None | Some("1") => true,
        Some("0") => false,
        _ => return Err(ApiError::bad("invalid_request")),
    };
    networks::access(&s, &h, net, false).await?;
    let rows = sqlx::query(
        "SELECT d.id,d.enrolled_by_device,d.name,d.role,d.name_source,d.hostname,d.services,d.services_at,d.versions,d.versions_at,d.status,d.join_origin,d.bundle,d.endpoints,d.enrolled_at,d.approved_at,d.revoked_at,d.last_config_at,(SELECT host(addr) FROM ip_allocations WHERE device_id=d.id AND family=4) ipv4,(SELECT host(addr) FROM ip_allocations WHERE device_id=d.id AND family=6) ipv6,r.reported_at,r.nat_mapping,r.paths,r.forwarding_ok,r.dns,r.routes,GREATEST(0,floor(extract(epoch FROM now()-r.reported_at))::bigint) age_secs FROM devices d LEFT JOIN device_reports r ON r.device_id=d.id WHERE d.network_id=$1 AND ($2 OR d.status<>'revoked') ORDER BY d.id",
    )
    .bind(net)
    .bind(with_revoked)
    .fetch_all(&s.pool)
    .await?;
    let mut out = Vec::new();
    for r in rows {
        let name_source: String = r.get("name_source");
        let hostname: Option<String> = r.get("hostname");
        let bytes: Vec<u8> = r.get("bundle");
        let b =
            atenea_one_identity::DeviceBundle::parse(&bytes).map_err(|_| ApiError::internal())?;
        let reported_at: Option<chrono::DateTime<chrono::Utc>> = r.get("reported_at");
        let age: i64 = r.get("age_secs");
        let connection = if reported_at.is_none() {
            "unknown"
        } else if age < 90 {
            "online"
        } else if age < 600 {
            "stale"
        } else {
            "offline"
        };
        let report = reported_at.map(|at|json!({"reported_at":at,"age_secs":age,"nat_mapping":r.get::<Option<String>,_>("nat_mapping"),"paths":r.get::<Value,_>("paths"),"forwarding_ok":r.get::<Option<bool>,_>("forwarding_ok"),"dns":r.get::<Option<String>,_>("dns"),"routes":r.get::<Option<Value>,_>("routes")}));
        out.push(json!({"role":r.get::<String,_>("role"),"id":r.get::<Uuid,_>("id"),"device_id":r.get::<Uuid,_>("id"),"name":r.get::<String,_>("name"),"name_source":name_source,"hostname":hostname,"services":r.get::<Value,_>("services"),"services_at":r.get::<Option<chrono::DateTime<chrono::Utc>>,_>("services_at"),"versions":r.get::<Value,_>("versions"),"versions_at":r.get::<Option<chrono::DateTime<chrono::Utc>>,_>("versions_at"),"status":r.get::<String,_>("status"),"join_origin":r.get::<String,_>("join_origin"),"enrolled_by_device":r.get::<Option<Uuid>,_>("enrolled_by_device"),"endpoints":r.get::<Value,_>("endpoints"),"fingerprint":b.fingerprint(),"ipv4":r.get::<Option<String>,_>("ipv4"),"ipv6":r.get::<Option<String>,_>("ipv6"),"enrolled_at":r.get::<chrono::DateTime<chrono::Utc>,_>("enrolled_at"),"approved_at":r.get::<Option<chrono::DateTime<chrono::Utc>>,_>("approved_at"),"revoked_at":r.get::<Option<chrono::DateTime<chrono::Utc>>,_>("revoked_at"),"last_config_at":r.get::<Option<chrono::DateTime<chrono::Utc>>,_>("last_config_at"),"report":report,"connection":connection}));
    }
    Ok(Json(json!(out)))
}
pub async fn approve(
    State(s): State<AppState>,
    Path((net, dev)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    let (u, org, enroller_only) = networks::access_enroll(&s, &h, net).await?;
    let mut tx = s.pool.begin().await?;
    // ADR-028 D6: quien solo es `enroller` aprueba escribiendo la huella completa, como un delegado (ADR-026).
    // Un administrador no la necesita: el cuerpo, si lo hay, se ignora.
    if enroller_only {
        #[derive(Deserialize)]
        struct Approval {
            fingerprint: String,
        }
        let approval: Approval =
            serde_json::from_slice(&body).map_err(|_| ApiError::bad("invalid_request"))?;
        let bundle: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT bundle FROM devices WHERE id=$1 AND network_id=$2")
                .bind(dev)
                .bind(net)
                .fetch_optional(&mut *tx)
                .await?;
        let bundle = bundle.ok_or_else(ApiError::not_found)?;
        let bundle =
            atenea_one_identity::DeviceBundle::parse(&bundle).map_err(|_| ApiError::internal())?;
        if bundle.fingerprint() != approval.fingerprint {
            return Err(ApiError::conflict("fingerprint_mismatch"));
        }
    }
    let addresses = approve_pending(&mut tx, net, dev).await?;
    audit::record(
        &mut tx,
        "user",
        u,
        Some(org),
        Some(net),
        "device.approve",
        dev,
        if enroller_only {
            json!({"addresses":addresses,"by":"enroller"})
        } else {
            json!({"addresses":addresses})
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"device_id":dev,"status":"approved"})))
}
/// Aprueba un dispositivo pendiente bajo el bloqueo de la red y devuelve sus direcciones; la auditoría es de quien llama.
/// ADR-031: la transición pasa por `issue::record_approval`, que fija el orden y el ajuste vigente y valida la red antes del commit.
pub async fn approve_pending(
    tx: &mut sqlx::PgConnection,
    net: Uuid,
    dev: Uuid,
) -> Result<Vec<String>, ApiError> {
    sqlx::query("SELECT id FROM networks WHERE id=$1 FOR UPDATE")
        .bind(net)
        .execute(&mut *tx)
        .await?;
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM devices WHERE id=$1 AND network_id=$2 FOR UPDATE")
            .bind(dev)
            .bind(net)
            .fetch_optional(&mut *tx)
            .await?;
    let status = status.ok_or_else(ApiError::not_found)?;
    if status != "pending" {
        return Err(ApiError::conflict("device_not_pending"));
    }
    networks::allocate(&mut *tx, net, dev).await?;
    sqlx::query("UPDATE devices SET status='approved',approved_at=now() WHERE id=$1")
        .bind(dev)
        .execute(&mut *tx)
        .await?;
    crate::issue::record_approval(&mut *tx, net, dev).await?;
    Ok(sqlx::query_scalar(
        "SELECT host(addr) FROM ip_allocations WHERE device_id=$1 ORDER BY family",
    )
    .bind(dev)
    .fetch_all(&mut *tx)
    .await?)
}

/// Pares con conexión automática de un dispositivo de la red (ADR-031). La regla vive en `issue::auto_peers`.
pub async fn auto_peers(
    State(s): State<AppState>,
    Path((net, dev)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Json<Vec<Uuid>>, ApiError> {
    networks::access(&s, &h, net, false).await?;
    let mut conn = s.pool.acquire().await?;
    Ok(Json(crate::issue::auto_peers(&mut conn, net, dev).await?))
}

/// Quita la conexión automática de una pareja que hoy lo es (ADR-031). La regla vive en `issue::block_auto_peer`.
pub async fn except_auto_peer(
    State(s): State<AppState>,
    Path((net, dev, peer)): Path<(Uuid, Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let (u, org) = networks::access(&s, &h, net, true).await?;
    let mut tx = s.pool.begin().await?;
    crate::issue::block_auto_peer(&mut tx, net, dev, peer).await?;
    audit::record(
        &mut tx,
        "user",
        u,
        Some(org),
        Some(net),
        "auto_peer.block",
        dev,
        json!({"peer":peer}),
    )
    .await?;
    tx.commit().await?;
    s.panel.changed(net, "devices");
    s.panel.changed(net, "audit");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize)]
pub struct ConnectApprovedBody {
    approved: usize,
}

fn connect_json(p: &crate::issue::ConnectApproved, applied: bool) -> Value {
    let fits = match &p.fits {
        None => json!({"ok":true}),
        Some(e) => json!({"ok":false,"code":e.code,"device_id":e.device}),
    };
    json!({"approved":p.approved,"pairs_total":p.pairs_total,"pairs_new":p.pairs_new,"exceptions_kept":p.exceptions_kept,"manual_approved":p.manual_approved,"fits":fits,"applied":applied})
}

/// Vista previa de «conectar todos los aprobados actuales» (ADR-034). No escribe.
pub async fn connect_approved_preview(
    State(s): State<AppState>,
    Path(net): Path<Uuid>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    networks::access_as(&s, &h, net, false, "admin").await?;
    let mut conn = s.pool.acquire().await?;
    let plan = crate::issue::connect_approved_preview(&mut conn, net).await?;
    Ok(Json(connect_json(&plan, false)))
}

/// Conecta a todos los aprobados actuales (ADR-034). La regla vive en `issue::connect_approved`.
pub async fn connect_approved(
    State(s): State<AppState>,
    Path(net): Path<Uuid>,
    h: HeaderMap,
    Json(b): Json<ConnectApprovedBody>,
) -> Result<Json<Value>, ApiError> {
    let (u, org) = networks::access(&s, &h, net, true).await?;
    let mut tx = s.pool.begin().await?;
    let (plan, previous) = crate::issue::connect_approved(&mut tx, net, b.approved).await?;
    if let Some(previous) = previous {
        audit::record(
            &mut tx,
            "user",
            u,
            Some(org),
            Some(net),
            "network.connect_approved",
            net,
            json!({"pairs_new":plan.pairs_new,"previous":previous}),
        )
        .await?;
    }
    tx.commit().await?;
    s.panel.changed(net, "devices");
    s.panel.changed(net, "audit");
    Ok(Json(connect_json(&plan, true)))
}
pub async fn revoke(
    State(s): State<AppState>,
    Path((net, dev)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let (u, org) = networks::access(&s, &h, net, true).await?;
    revoke_device(&s, net, dev, Some((u, org))).await?;
    Ok(Json(json!({"device_id":dev,"status":"revoked"})))
}

async fn revoke_device(
    s: &AppState,
    net: Uuid,
    dev: Uuid,
    admin: Option<(Uuid, Uuid)>,
) -> Result<(), ApiError> {
    let mut tx = s.pool.begin().await?;
    let (actor_kind, actor, org, action) = match admin {
        Some((user, org)) => ("user", user, org, "device.revoke"),
        None => {
            let org = sqlx::query_scalar("SELECT org_id FROM networks WHERE id=$1")
                .bind(net)
                .fetch_one(&mut *tx)
                .await?;
            ("device", dev, org, "device.leave")
        }
    };
    revoke_in(&mut tx, net, dev, actor_kind, actor, org, action).await?;
    tx.commit().await?;
    if admin.is_none() {
        s.panel.changed(net, "devices");
        s.panel.changed(net, "audit");
    }
    Ok(())
}
/// Revoca dentro de la transacción de quien llama. El actor es un usuario, el propio dispositivo que se retira
/// o un dispositivo delegado (ADR-026).
pub async fn revoke_in(
    tx: &mut sqlx::PgConnection,
    net: Uuid,
    dev: Uuid,
    actor_kind: &str,
    actor: Uuid,
    org: Uuid,
    action: &str,
) -> Result<(), ApiError> {
    sqlx::query("SELECT id FROM networks WHERE id=$1 FOR UPDATE")
        .bind(net)
        .execute(&mut *tx)
        .await?;
    let result = sqlx::query(
        "UPDATE devices SET status='revoked',revoked_at=now() WHERE id=$1 AND network_id=$2 AND status<>'revoked'",
    )
    .bind(dev)
    .bind(net)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        // Idempotente: ya revocado no reescribe revoked_at ni duplica auditoría.
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM devices WHERE id=$1 AND network_id=$2)",
        )
        .bind(dev)
        .bind(net)
        .fetch_one(&mut *tx)
        .await?;
        return if exists {
            Ok(())
        } else {
            Err(ApiError::not_found())
        };
    }
    // Los códigos de unión sin usar que creó el dispositivo (delegado, ADR-026) mueren con él: con su permiso
    // retirado, un código vivo permitiría seguir dando de alta equipos en su nombre hasta que caducara.
    sqlx::query("DELETE FROM enrollment_tokens WHERE created_by_device=$1 AND consumed_at IS NULL")
        .bind(dev)
        .execute(&mut *tx)
        .await?;
    let freed: Vec<String> =
        sqlx::query_scalar("DELETE FROM ip_allocations WHERE device_id=$1 RETURNING host(addr)")
            .bind(dev)
            .fetch_all(&mut *tx)
            .await?;
    sqlx::query("UPDATE device_routes SET status='rejected',snat=NULL,decided_at=now(),decided_by=$2 WHERE device_id=$1").bind(dev).bind((actor_kind == "user").then_some(actor)).execute(&mut *tx).await?;
    // La dirección liberada se reasigna al siguiente dispositivo aprobado: lo que apuntaba a ella (reglas
    // con ese /32 o /128 exacto, servidor DNS) se retira aquí para que no lo herede.
    let orphans = sqlx::query("DELETE FROM access_policies WHERE network_id=$1 AND ((src->>'kind'='prefix' AND (src->>'prefix')::inet = ANY($2::inet[])) OR (dst->>'kind'='prefix' AND (dst->>'prefix')::inet = ANY($2::inet[]))) RETURNING id,src,dst,proto,port_min,port_max").bind(net).bind(&freed).fetch_all(&mut *tx).await?;
    for policy in &orphans {
        audit::record(
            &mut *tx,
            actor_kind,
            actor,
            Some(org),
            Some(net),
            "policy.delete",
            policy.get::<Uuid, _>("id"),
            json!({"reason":"address_released","device_id":dev,"src":policy.get::<Value,_>("src"),"dst":policy.get::<Value,_>("dst"),"proto":policy.get::<i16,_>("proto"),"port_min":policy.get::<i32,_>("port_min"),"port_max":policy.get::<i32,_>("port_max")}),
        )
        .await?;
    }
    let mut dns = crate::dns::load(&mut *tx, net).await?;
    let servers = dns.servers.len();
    dns.servers.retain(|a| !freed.contains(&a.to_string()));
    if dns.servers.len() != servers {
        sqlx::query("UPDATE networks SET dns_servers=$2 WHERE id=$1")
            .bind(net)
            .bind(json!(dns.servers))
            .execute(&mut *tx)
            .await?;
        audit::record(
            &mut *tx,
            actor_kind,
            actor,
            Some(org),
            Some(net),
            "dns.set",
            net,
            json!({"reason":"address_released","device_id":dev,"servers":dns.servers,"domains":dns.domains}),
        )
        .await?;
    }
    // Un dispositivo revocado no conserva permisos de administración delegada (ADR-026).
    crate::grants::withdraw(&mut *tx, net, dev, actor_kind, actor, org, "device_revoked").await?;
    audit::record(
        &mut *tx,
        actor_kind,
        actor,
        Some(org),
        Some(net),
        action,
        dev,
        json!({}),
    )
    .await?;
    Ok(())
}

pub async fn leave(
    State(s): State<AppState>,
    h: HeaderMap,
    uri: axum::http::Uri,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    let invalid = || ApiError::new(StatusCode::UNAUTHORIZED, "invalid_signature");
    let signed = atenea_one_identity::api_auth::parse_authorization(
        h.get("authorization")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(invalid)?,
    )
    .map_err(|_| invalid())?;
    let now = crate::api::now() as u64;
    if now.abs_diff(signed.ts) > 60 {
        return Err(invalid());
    }
    let dev = Uuid::from_bytes(signed.device_id);
    let row = sqlx::query("SELECT network_id,identity_pubkey FROM devices WHERE id=$1")
        .bind(dev)
        .fetch_optional(&s.pool)
        .await?
        .ok_or_else(invalid)?;
    let key: [u8; 32] = row
        .get::<Vec<u8>, _>("identity_pubkey")
        .try_into()
        .map_err(|_| invalid())?;
    atenea_one_identity::api_auth::verify_request(
        &signed,
        &key,
        "POST",
        uri.path_and_query().map_or(uri.path(), |p| p.as_str()),
        &body,
    )
    .map_err(|_| invalid())?;
    crate::take(&s.device_rate, dev, s.config.device_per_minute)?;
    // Un cuerpo inválido no consume nonce; `leave` admite cualquier estado, así que su consumo queda acotado
    // por la cuota de nonces de su red.
    if !body.is_empty() {
        return Err(ApiError::bad("invalid_request"));
    }
    crate::claim_nonce(&s.nonces, row.get("network_id"), dev, signed.nonce, now)?;
    revoke_device(&s, row.get("network_id"), dev, None).await?;
    Ok(Json(json!({"device_id":dev,"status":"revoked"})))
}
#[derive(Deserialize)]
pub struct Update {
    name: Option<String>,
    #[serde(default)]
    use_system_name: bool,
    endpoints: Option<Vec<SocketAddr>>,
    #[serde(default, deserialize_with = "present_role")]
    role: Option<Value>,
}
pub async fn update(
    State(s): State<AppState>,
    Path((net, dev)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
    Json(b): Json<Update>,
) -> Result<Json<Value>, ApiError> {
    let (u, org) = networks::access(&s, &h, net, true).await?;
    let role = b.role.as_ref().map(role).transpose()?;
    if b.name.is_some() && b.use_system_name {
        return Err(ApiError::bad("invalid_request"));
    }
    let name = b.name.as_deref().map(name).transpose()?;
    let endpoints = b.endpoints.map(|mut e| {
        e.sort();
        e.dedup();
        e
    });
    if endpoints.as_ref().is_some_and(|e| {
        e.len() > 4
            || atenea_one_nat_traversal::sanitize_candidates(e.iter().copied(), 4).len() != e.len()
    }) {
        return Err(ApiError::bad("invalid_endpoints"));
    }
    let endpoints = endpoints.map(|e| json!(e));
    let mut tx = s.pool.begin().await?;
    sqlx::query("SELECT id FROM networks WHERE id=$1 FOR UPDATE")
        .bind(net)
        .execute(&mut *tx)
        .await?;
    let before = sqlx::query(
        "SELECT role,name,endpoints FROM devices WHERE id=$1 AND network_id=$2 FOR UPDATE",
    )
    .bind(dev)
    .bind(net)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let previous: String = before.get("role");
    if b.use_system_name {
        let hostname: Option<Option<String>> = sqlx::query_scalar(
            "SELECT hostname FROM devices WHERE id=$1 AND network_id=$2 FOR UPDATE",
        )
        .bind(dev)
        .bind(net)
        .fetch_optional(&mut *tx)
        .await?;
        if hostname.ok_or_else(ApiError::not_found)?.is_none() {
            return Err(ApiError::conflict("no_system_name"));
        }
    }
    let after = sqlx::query("UPDATE devices SET name=CASE WHEN $5 THEN hostname ELSE COALESCE($3,name) END,name_source=CASE WHEN $5 THEN 'device' WHEN $3 IS NOT NULL THEN 'admin' ELSE name_source END,endpoints=COALESCE($4,endpoints),role=COALESCE($6,role) WHERE id=$1 AND network_id=$2 RETURNING name,endpoints").bind(dev).bind(net).bind(name).bind(endpoints).bind(b.use_system_name).bind(role).fetch_optional(&mut *tx).await?.ok_or_else(ApiError::not_found)?;
    if let Some(role) = role.filter(|role| *role != previous) {
        audit::record(
            &mut tx,
            "user",
            u,
            Some(org),
            Some(net),
            "device.role",
            dev,
            json!({"previous":previous,"new":role}),
        )
        .await?;
    }
    audit::record(
        &mut tx,
        "user",
        u,
        Some(org),
        Some(net),
        "device.update",
        dev,
        json!({"old":{"name":before.get::<String,_>("name"),"endpoints":before.get::<Value,_>("endpoints")},"new":{"name":after.get::<String,_>("name"),"endpoints":after.get::<Value,_>("endpoints")}}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"device_id":dev})))
}
