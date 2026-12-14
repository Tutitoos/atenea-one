// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use openidconnect::{
    AccessTokenHash, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce,
    OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

use crate::{AppState, accounts, api::ApiError};

fn unauthorized(code: &'static str) -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, code)
}

fn hash(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

/// Token CSRF de una sesión, derivado de su cookie: no se guarda en la base de datos (que solo tiene el hash del
/// token de sesión), así que una fuga de lectura de la BD no lo revela. Solo lo calcula quien presenta la cookie.
pub fn csrf_for(session_token: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"atenea-csrf-v1:");
    digest.update(session_token.as_bytes());
    hex::encode(digest.finalize())
}

// Rechazar cookies duplicadas evita interpretaciones distintas entre intermediarios.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut found = None;
    for value in headers.get_all(header::COOKIE) {
        for part in value.to_str().ok()?.split(';') {
            let Some((key, value)) = part.trim().split_once('=') else {
                continue;
            };
            if key == name {
                if found.is_some() || value.is_empty() || value.len() > 512 {
                    return None;
                }
                found = Some(value);
            }
        }
    }
    found
}

/// Cookie de sesión del panel (ADR-042). La versión de transición emite `atenea_one_session` y sigue aceptando
/// `atenea_session`, que `get_session` sustituye por la nueva; la de retirada solo leerá la nueva.
const SESSION_COOKIE: &str = "atenea_one_session";
// shortcut: se deja de aceptar en la versión de retirada (renombrar-a-atenea-one, fase 11).
const OLD_SESSION_COOKIE: &str = "atenea_session";

/// Token de sesión del navegador: el de la cookie nueva o, si falta, el de la anterior.
fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    cookie(headers, SESSION_COOKIE).or_else(|| cookie(headers, OLD_SESSION_COOKIE))
}

pub(crate) fn set_cookie(
    state: &AppState,
    name: &str,
    value: &str,
    path: &str,
    max_age: u32,
) -> Result<HeaderValue, ApiError> {
    let secure = if state.config.dev_insecure_cookies {
        ""
    } else {
        "; Secure"
    };
    HeaderValue::from_str(&format!(
        "{name}={value}; HttpOnly; SameSite=Lax; Path={path}; Max-Age={max_age}{secure}"
    ))
    .map_err(|_| ApiError::internal())
}

pub(crate) fn private_response(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Sesiones vivas por usuario. Al abrir una más se cierran las más antiguas: sin tope, cada inicio de sesión (o
/// cada cookie perdida) dejaba una fila hasta 8 h, y el almacén crecía sin límite por cuenta.
pub const MAX_SESSIONS_PER_USER: i64 = 20;

/// Abre una sesión de 8 h para `user` dentro de `tx` y rota la previa del navegador; devuelve su cookie.
/// La confirmación de `tx` es del llamador: sin ella la sesión no existe.
pub(crate) async fn start_session(
    state: &AppState,
    tx: &mut sqlx::PgConnection,
    headers: &HeaderMap,
    user: Uuid,
) -> Result<HeaderValue, ApiError> {
    let token = CsrfToken::new_random_len(32);
    if let Some(previous) = session_cookie(headers) {
        sqlx::query("DELETE FROM sessions WHERE id = $1")
            .bind(hash(previous).as_slice())
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(
        "INSERT INTO sessions (id, user_id, created_at, expires_at, last_seen_at) \
         VALUES ($1, $2, now(), now() + interval '8 hours', now())",
    )
    .bind(hash(token.secret()).as_slice())
    .bind(user)
    .execute(&mut *tx)
    .await?;
    // Recuento y poda serializados por usuario: dos inicios simultáneos no superan el tope.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM sessions WHERE user_id = $1 AND id NOT IN \
         (SELECT id FROM sessions WHERE user_id = $1 ORDER BY created_at DESC, id LIMIT $2)",
    )
    .bind(user)
    .bind(MAX_SESSIONS_PER_USER)
    .execute(&mut *tx)
    .await?;
    set_cookie(state, SESSION_COOKIE, token.secret(), "/", 28800)
}

async fn discover(state: &AppState) -> Result<(CoreProviderMetadata, reqwest::Client), ApiError> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| ApiError::internal())?;
    let issuer =
        IssuerUrl::new(state.config.oidc_issuer.clone()).map_err(|_| ApiError::internal())?;
    let metadata = CoreProviderMetadata::discover_async(issuer, &http)
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "oidc_unavailable"))?;
    Ok((metadata, http))
}

/// Tope de flujos OIDC vigentes; evita crecimiento ilimitado por llamadas anónimas.
const MAX_PENDING_FLOWS: i64 = 10_000;

/// Tope duro: recuento e inserción serializados en una transacción corta. Lleno, se expulsan los
/// flujos más antiguos en vez de rechazar el nuevo: una inundación anónima ya no deja a nadie sin
/// iniciar sesión, solo acorta el tiempo que tiene cada inicio para completarse.
pub async fn insert_flow(
    pool: &sqlx::PgPool,
    state_hash: &[u8],
    verifier: &str,
    nonce: &str,
) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(7311705)")
        .execute(&mut *tx)
        .await?;
    let pending: i64 =
        sqlx::query_scalar("SELECT count(*) FROM oidc_flows WHERE expires_at > now()")
            .fetch_one(&mut *tx)
            .await?;
    if pending >= MAX_PENDING_FLOWS {
        sqlx::query(
            "DELETE FROM oidc_flows WHERE state_hash IN (SELECT state_hash FROM oidc_flows \
             WHERE expires_at > now() ORDER BY created_at, state_hash LIMIT $1)",
        )
        .bind(pending - MAX_PENDING_FLOWS + 1)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO oidc_flows (state_hash, pkce_verifier, nonce, created_at, expires_at) \
         VALUES ($1, $2, $3, now(), now() + interval '10 minutes')",
    )
    .bind(state_hash)
    .bind(verifier)
    .bind(nonce)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Borra flujos OIDC y sesiones caducados (expiración absoluta, antigüedad 8 h o inactividad 1 h).
pub async fn purge(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM oidc_flows WHERE expires_at <= now()")
        .execute(pool)
        .await?;
    sqlx::query(
        "DELETE FROM sessions WHERE expires_at <= now() \
         OR created_at <= now() - interval '8 hours' \
         OR last_seen_at <= now() - interval '1 hour'",
    )
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM login_failures WHERE updated_at <= now() - interval '1 hour'")
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn login(
    State(state): State<AppState>,
    source: Option<axum::Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let ip = crate::client_ip(&state.config, source.map(|a| a.0.0.ip()), &headers);
    crate::take(
        &state.login_rate,
        crate::ip_group(ip),
        state.config.login_per_minute,
    )?;
    let (metadata, _) = discover(&state).await?;
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(state.config.oidc_client_id.clone()),
        Some(ClientSecret::new(state.config.oidc_client_secret.clone())),
    )
    .set_redirect_uri(
        RedirectUrl::new(state.config.oidc_redirect_url.clone())
            .map_err(|_| ApiError::internal())?,
    );
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (url, flow_state, nonce) = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            || CsrfToken::new_random_len(32),
            Nonce::new_random,
        )
        .add_scope(Scope::new("email".into()))
        .add_scope(Scope::new("profile".into()))
        .set_pkce_challenge(challenge)
        .url();
    insert_flow(
        &state.pool,
        &hash(flow_state.secret()),
        verifier.secret(),
        nonce.secret(),
    )
    .await?;
    let mut response = private_response(Redirect::to(url.as_str()).into_response());
    response.headers_mut().insert(
        header::SET_COOKIE,
        set_cookie(
            &state,
            "atenea_oidc",
            flow_state.secret(),
            "/auth/callback",
            600,
        )?,
    );
    Ok(response)
}

#[derive(Deserialize)]
pub struct Callback {
    pub state: String,
    pub code: Option<String>,
    pub error: Option<String>,
}

pub async fn callback(
    State(state): State<AppState>,
    Query(query): Query<Callback>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let browser_state =
        cookie(&headers, "atenea_oidc").ok_or_else(|| unauthorized("invalid_oidc"))?;
    if hash(browser_state) != hash(&query.state) {
        return Err(unauthorized("invalid_oidc"));
    }
    // DELETE se confirma antes del intercambio: ni fallos ni carreras permiten reutilizar el flujo.
    let flow = sqlx::query(
        "DELETE FROM oidc_flows WHERE state_hash = $1 AND expires_at > now() \
         RETURNING pkce_verifier, nonce",
    )
    .bind(hash(&query.state).as_slice())
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| unauthorized("invalid_oidc"))?;
    if query.error.is_some() {
        return Err(unauthorized("invalid_oidc"));
    }
    let code = query
        .code
        .filter(|code| !code.is_empty())
        .ok_or_else(|| unauthorized("invalid_oidc"))?;
    let (metadata, http) = discover(&state).await?;
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(state.config.oidc_client_id.clone()),
        Some(ClientSecret::new(state.config.oidc_client_secret.clone())),
    )
    .set_redirect_uri(
        RedirectUrl::new(state.config.oidc_redirect_url.clone())
            .map_err(|_| ApiError::internal())?,
    );
    let tokens = client
        .exchange_code(AuthorizationCode::new(code))
        .map_err(|_| ApiError::internal())?
        .set_pkce_verifier(PkceCodeVerifier::new(flow.try_get("pkce_verifier")?))
        .request_async(&http)
        .await
        .map_err(|_| unauthorized("invalid_oidc"))?;
    let id_token = tokens
        .id_token()
        .ok_or_else(|| unauthorized("invalid_oidc"))?;
    let verifier = client.id_token_verifier();
    let nonce = Nonce::new(flow.try_get("nonce")?);
    // La biblioteca verifica firma/JWKS, issuer, audiencia, expiración y nonce.
    let claims = id_token
        .claims(&verifier, &nonce)
        .map_err(|_| unauthorized("invalid_oidc"))?;
    if let Some(expected) = claims.access_token_hash() {
        let actual = AccessTokenHash::from_token(
            tokens.access_token(),
            id_token
                .signing_alg()
                .map_err(|_| unauthorized("invalid_oidc"))?,
            id_token
                .signing_key(&verifier)
                .map_err(|_| unauthorized("invalid_oidc"))?,
        )
        .map_err(|_| unauthorized("invalid_oidc"))?;
        if actual != *expected {
            return Err(unauthorized("invalid_oidc"));
        }
    }
    let display = claims
        .name()
        .and_then(|name| name.get(None))
        .map(|name| name.as_str().to_owned());
    // Solo un correo verificado por el IdP puede servir de clave de membresía (`orgs::add_member`).
    let email = claims
        .email()
        .filter(|_| claims.email_verified() == Some(true))
        .map(|email| email.as_str());
    let mut tx = state.pool.begin().await?;
    let user_id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (id, oidc_issuer, oidc_subject, email, display_name, created_at) \
         VALUES ($1, $2, $3, $4, $5, now()) \
         ON CONFLICT (oidc_issuer, oidc_subject) DO UPDATE \
         SET email = EXCLUDED.email, display_name = EXCLUDED.display_name RETURNING id",
    )
    .bind(Uuid::now_v7())
    .bind(claims.issuer().as_str())
    .bind(claims.subject().as_str())
    .bind(email)
    .bind(display.as_deref())
    .fetch_one(&mut *tx)
    .await?;
    accounts::ensure_personal(&mut tx, user_id, display.as_deref()).await?;
    let session_cookie = start_session(&state, &mut tx, &headers, user_id).await?;
    let flow_cookie = set_cookie(&state, "atenea_oidc", "", "/auth/callback", 0)?;
    let mut response = private_response(Redirect::to(&state.config.public_url).into_response());
    tx.commit().await?;
    response
        .headers_mut()
        .append(header::SET_COOKIE, session_cookie);
    response
        .headers_mut()
        .append(header::SET_COOKIE, flow_cookie);
    Ok(response)
}

/// `Authorization: Bearer atsvc_<43 base64url>` (ADR-020); un único encabezado con esa forma exacta.
fn service_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let token = values.next()?.to_str().ok()?.strip_prefix("Bearer ")?;
    (values.next().is_none() && token.len() == 49 && token.starts_with("atsvc_")).then_some(token)
}

/// ¿Intenta la petición autenticarse con un token de servicio, aunque esté mal formado?
pub fn bearer_service(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::AUTHORIZATION)
        .iter()
        .any(|value| value.as_bytes().starts_with(b"Bearer atsvc_"))
}

/// Solo la cookie del navegador: rechaza al usuario interno de un token de servicio (eventos, sesión).
pub fn browser_only(headers: &HeaderMap) -> Result<(), ApiError> {
    session_cookie(headers)
        .map(|_| ())
        .ok_or_else(|| ApiError::forbidden("forbidden"))
}

/// Una petición con cookie que cambia estado o abre el WebSocket debe venir del origen del panel (`PUBLIC_URL`).
/// Complementa al token CSRF: un navegador siempre envía `Origin` en POST/PUT/PATCH/DELETE y en el WebSocket.
/// Sin la cabecera (curl, scripts) pasa en las escrituras (`required` = false) y no en el WebSocket.
pub(crate) fn check_origin(
    state: &AppState,
    headers: &HeaderMap,
    required: bool,
    what: &'static str,
) -> Result<(), ApiError> {
    let expected = reqwest::Url::parse(&state.config.public_url)
        .map_err(|_| ApiError::internal())?
        .origin()
        .ascii_serialization();
    let received = headers.get("origin").and_then(|v| v.to_str().ok());
    if received == Some(expected.as_str()) || (received.is_none() && !required) {
        return Ok(());
    }
    // Causa habitual de «Desconectado» en el panel: PUBLIC_URL no coincide con el origen con el que se abrió. Los orígenes no
    // son secretos; `received` lo envía el cliente, así que se recorta y se registra con `?` (escapado).
    tracing::warn!(
        expected = %expected,
        received = ?received.map(|o| o.chars().take(200).collect::<String>()),
        rechazada = what,
        "el Origin no coincide con PUBLIC_URL"
    );
    Err(ApiError::forbidden("invalid_origin"))
}

/// Token válido, no caducado ni revocado; la consulta por petición hace inmediata la revocación.
/// CSRF vacío: el token solo sirve para lecturas. Registra `service_token.use` como mucho una vez por hora.
async fn service_authenticated(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Uuid, String), ApiError> {
    let token = service_token(headers).ok_or_else(|| unauthorized("invalid_session"))?;
    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(
        "WITH old AS (SELECT id, last_used_at FROM service_tokens \
         WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now() FOR UPDATE) \
         UPDATE service_tokens t SET last_used_at = now() FROM old WHERE t.id = old.id \
         RETURNING t.id, t.user_id, t.org_id, \
         (old.last_used_at IS NULL OR old.last_used_at < now() - interval '1 hour') AS audit",
    )
    .bind(hash(token).as_slice())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| unauthorized("invalid_session"))?;
    // Tras autenticar: las claves del límite son solo tokens válidos.
    crate::take(
        &state.session_rate,
        (hash(token), "service"),
        state.config.service_per_minute,
    )?;
    let user_id: Uuid = row.try_get("user_id")?;
    if row.try_get("audit")? {
        crate::audit::record(
            &mut tx,
            "user",
            user_id,
            Some(row.try_get("org_id")?),
            None,
            "service_token.use",
            row.try_get("id")?,
            json!({}),
        )
        .await?;
    }
    tx.commit().await?;
    Ok((user_id, String::new()))
}

async fn authenticated(
    state: &AppState,
    headers: &HeaderMap,
    write: bool,
) -> Result<(Uuid, String), ApiError> {
    // Sesión y token a la vez: gana la cookie. Un token nunca autoriza escrituras (`api::read_only_token` las corta antes).
    let Some(token) = session_cookie(headers) else {
        if write && bearer_service(headers) {
            return Err(ApiError::forbidden("service_token_read_only"));
        }
        return service_authenticated(state, headers).await;
    };
    let mut tx = state.pool.begin().await?;
    // El bloqueo de UPDATE serializa renovaciones y logout; un CSRF inválido revierte la renovación.
    let row = sqlx::query(
        "UPDATE sessions SET last_seen_at = now() \
         WHERE id = $1 AND expires_at > now() \
         AND created_at > now() - interval '8 hours' \
         AND last_seen_at > now() - interval '1 hour' \
         RETURNING user_id",
    )
    .bind(hash(token).as_slice())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| unauthorized("invalid_session"))?;
    if write {
        check_origin(state, headers, false, "escritura con cookie")?;
        let mut values = headers.get_all("x-csrf-token").iter();
        let csrf = values
            .next()
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty() && value.len() <= 512)
            .ok_or_else(|| ApiError::forbidden("csrf"))?;
        if values.next().is_some() || hash(csrf) != hash(&csrf_for(token)) {
            return Err(ApiError::forbidden("csrf"));
        }
    }
    let result = (row.try_get("user_id")?, csrf_for(token));
    tx.commit().await?;
    Ok(result)
}

pub async fn session(state: &AppState, headers: &HeaderMap, write: bool) -> Result<Uuid, ApiError> {
    Ok(authenticated(state, headers, write).await?.0)
}

/// Se llama después de autenticar y autorizar; la clave no conserva la cookie en claro.
pub fn limit_session(
    state: &AppState,
    headers: &HeaderMap,
    operation: &'static str,
    per_minute: u32,
) -> Result<(), ApiError> {
    let token = session_cookie(headers)
        .or_else(|| service_token(headers))
        .ok_or_else(|| unauthorized("invalid_session"))?;
    crate::take(&state.session_rate, (hash(token), operation), per_minute)
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    session(&state, &headers, true).await?;
    let token = session_cookie(&headers).ok_or_else(|| unauthorized("invalid_session"))?;
    sqlx::query("DELETE FROM sessions WHERE id = $1")
        .bind(hash(token).as_slice())
        .execute(&state.pool)
        .await?;
    let mut response = private_response(StatusCode::NO_CONTENT.into_response());
    // Se borran las dos: un navegador que aún no pasó por `get_session` conserva la anterior.
    for name in [SESSION_COOKIE, OLD_SESSION_COOKIE] {
        response
            .headers_mut()
            .append(header::SET_COOKIE, set_cookie(&state, name, "", "/", 0)?);
    }
    Ok(response)
}

pub async fn get_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (user_id, csrf_token) = authenticated(&state, &headers, false).await?;
    if csrf_token.is_empty() {
        return Err(ApiError::forbidden("forbidden"));
    }
    let user = sqlx::query("SELECT id, email, display_name FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| unauthorized("invalid_session"))?;
    let memberships = sqlx::query(
        "SELECT org_id, role FROM memberships WHERE user_id = $1 ORDER BY org_id",
    )
    .bind(user_id)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(|row| -> Result<_, sqlx::Error> {
        Ok(json!({"org_id": row.try_get::<Uuid, _>("org_id")?, "role": row.try_get::<String, _>("role")?}))
    })
    .collect::<Result<Vec<_>, _>>()?;
    let mut response = private_response(
        Json(json!({
            "user": {
                "id": user_id,
                "email": user.try_get::<Option<String>, _>("email")?,
                "display_name": user.try_get::<Option<String>, _>("display_name")?,
            },
            "csrf_token": csrf_token,
            "memberships": memberships,
        }))
        .into_response(),
    );
    // Sesión abierta con la versión anterior: pasa a la cookie nueva con el mismo token (el CSRF no cambia).
    if cookie(&headers, SESSION_COOKIE).is_none()
        && let Some(token) = cookie(&headers, OLD_SESSION_COOKIE)
    {
        let headers = response.headers_mut();
        headers.append(
            header::SET_COOKIE,
            set_cookie(&state, SESSION_COOKIE, token, "/", 28800)?,
        );
        headers.append(
            header::SET_COOKIE,
            set_cookie(&state, OLD_SESSION_COOKIE, "", "/", 0)?,
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_reject_ambiguity_and_read_multiple_headers() {
        let mut headers = HeaderMap::new();
        headers.append(header::COOKIE, HeaderValue::from_static("other=value"));
        headers.append(
            header::COOKIE,
            HeaderValue::from_static("atenea_session=secret"),
        );
        assert_eq!(cookie(&headers, "atenea_session"), Some("secret"));
        headers.append(
            header::COOKIE,
            HeaderValue::from_static("atenea_session=other"),
        );
        assert_eq!(cookie(&headers, "atenea_session"), None);
    }
}
