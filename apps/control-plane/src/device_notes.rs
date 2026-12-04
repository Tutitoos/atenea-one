// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Notas de los administradores sobre un dispositivo. Privadas: solo las leen administradores y owners, nunca un
//! miembro por invitación ni un token de servicio, y el texto no se copia a la auditoría.
use crate::{AppState, api::ApiError, audit, auth, networks};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

const MAX_NOTE: usize = 500;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteInput {
    note: String,
}

/// Administrador u owner con sesión de usuario; un token de servicio no entra aunque solo lea.
async fn admin(
    s: &AppState,
    h: &HeaderMap,
    net: Uuid,
    write: bool,
) -> Result<(Uuid, Uuid), ApiError> {
    if auth::bearer_service(h) {
        return Err(ApiError::forbidden("forbidden"));
    }
    networks::access_as(s, h, net, write, "admin").await
}

async fn device_exists(s: &AppState, net: Uuid, dev: Uuid) -> Result<(), ApiError> {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM devices WHERE id=$1 AND network_id=$2")
        .bind(dev)
        .bind(net)
        .fetch_optional(&s.pool)
        .await?
        .map(|_| ())
        .ok_or_else(ApiError::not_found)
}

fn view(dev: Uuid, row: Option<(String, chrono::DateTime<chrono::Utc>)>) -> Value {
    match row {
        Some((note, at)) => json!({"device_id":dev,"note":note,"updated_at":at}),
        None => json!({"device_id":dev,"note":null,"updated_at":null}),
    }
}

pub async fn get(
    State(s): State<AppState>,
    Path((net, dev)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    admin(&s, &h, net, false).await?;
    device_exists(&s, net, dev).await?;
    let row = sqlx::query_as("SELECT note,updated_at FROM device_notes WHERE device_id=$1")
        .bind(dev)
        .fetch_optional(&s.pool)
        .await?;
    Ok(Json(view(dev, row)))
}

pub async fn list(
    State(s): State<AppState>,
    Path(net): Path<Uuid>,
    h: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    admin(&s, &h, net, false).await?;
    let rows: Vec<(Uuid, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT device_id,note,updated_at FROM device_notes WHERE network_id=$1 ORDER BY device_id",
    )
    .bind(net)
    .fetch_all(&s.pool)
    .await?;
    Ok(Json(json!(
        rows.into_iter()
            .map(|(dev, note, at)| view(dev, Some((note, at))))
            .collect::<Vec<_>>()
    )))
}

pub async fn set(
    State(s): State<AppState>,
    Path((net, dev)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
    Json(b): Json<NoteInput>,
) -> Result<Json<Value>, ApiError> {
    let (user, org) = admin(&s, &h, net, true).await?;
    let note = b.note.trim();
    let length = note.chars().count();
    if length == 0 || length > MAX_NOTE {
        return Err(ApiError::bad("invalid_note"));
    }
    device_exists(&s, net, dev).await?;
    let mut tx = s.pool.begin().await?;
    let row = sqlx::query_as(
        "INSERT INTO device_notes (device_id,network_id,note,updated_by) VALUES ($1,$2,$3,$4) \
         ON CONFLICT (device_id) DO UPDATE SET note=$3,updated_by=$4,updated_at=now() RETURNING note,updated_at",
    )
    .bind(dev)
    .bind(net)
    .bind(note)
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        "user",
        user,
        Some(org),
        Some(net),
        "device.note",
        dev,
        json!({"length":length}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(view(dev, Some(row))))
}

pub async fn remove(
    State(s): State<AppState>,
    Path((net, dev)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let (user, org) = admin(&s, &h, net, true).await?;
    let mut tx = s.pool.begin().await?;
    let gone = sqlx::query("DELETE FROM device_notes WHERE device_id=$1 AND network_id=$2")
        .bind(dev)
        .bind(net)
        .execute(&mut *tx)
        .await?;
    if gone.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit::record(
        &mut tx,
        "user",
        user,
        Some(org),
        Some(net),
        "device.note_remove",
        dev,
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
