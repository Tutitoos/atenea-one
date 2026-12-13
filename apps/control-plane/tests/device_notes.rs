// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::print_stderr)] // soporte de pruebas
//! Notas de los administradores sobre un dispositivo: privadas, acotadas y auditadas sin su texto.
mod common;

use atenea_one_identity::{generate_seed, signing_key};
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::{Device, Session, TestApp};
use serde_json::{Value, json};
use uuid::Uuid;

struct World {
    t: TestApp,
    owner: Session,
    org: Uuid,
    net: Uuid,
    dev: Uuid,
}

async fn world() -> Option<World> {
    let t = TestApp::new().await?;
    let owner = t.user().await;
    let org = t.org(&owner).await;
    let root = signing_key(generate_seed());
    let net = t
        .network(&owner, org, &root, "10.87.0.0/24", "fd87::/64")
        .await;
    let token = t.token(&owner, net, true).await;
    let r = t.enroll(&token, &Device::new()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
    let dev = Uuid::parse_str(r.json["device_id"].as_str().unwrap()).unwrap();
    Some(World {
        t,
        owner,
        org,
        net,
        dev,
    })
}

fn path(w: &World) -> String {
    format!("/api/v1/networks/{}/devices/{}/note", w.net, w.dev)
}

async fn call(w: &World, method: &str, s: &Session, body: Value) -> common::Reply {
    w.t.json(method, &path(w), Some(s), body).await
}

#[tokio::test]
async fn un_administrador_guarda_sustituye_y_borra_la_nota() {
    let Some(w) = world().await else { return };
    let vacia = call(&w, "GET", &w.owner, json!(null)).await;
    assert_eq!(vacia.status, StatusCode::OK, "{}", vacia.json);
    assert_eq!(vacia.json["note"], Value::Null);

    let r = call(
        &w,
        "PUT",
        &w.owner,
        json!({"note":"  Router del almacén  "}),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["note"], "Router del almacén");
    let r = call(&w, "PUT", &w.owner, json!({"note":"Ahora en la oficina"})).await;
    assert_eq!(r.json["note"], "Ahora en la oficina");
    let r = call(&w, "GET", &w.owner, json!(null)).await;
    assert_eq!(r.json["note"], "Ahora en la oficina");
    assert!(r.json["updated_at"].is_string());

    let r = call(&w, "DELETE", &w.owner, json!(null)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&w, "GET", &w.owner, json!(null)).await;
    assert_eq!(r.json["note"], Value::Null);
    call(&w, "DELETE", &w.owner, json!(null))
        .await
        .error(StatusCode::NOT_FOUND, "not_found");
    w.t.finish().await;
}

#[tokio::test]
async fn una_nota_vacia_o_demasiado_larga_se_rechaza_y_no_cambia_la_anterior() {
    let Some(w) = world().await else { return };
    call(&w, "PUT", &w.owner, json!({"note":"Original"})).await;
    for note in ["", "   ", &"a".repeat(501)] {
        call(&w, "PUT", &w.owner, json!({"note":note}))
            .await
            .error(StatusCode::BAD_REQUEST, "invalid_note");
    }
    // 500 caracteres multibyte caben: el límite cuenta caracteres, no bytes.
    let r = call(&w, "PUT", &w.owner, json!({"note":"ñ".repeat(500)})).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    call(&w, "PUT", &w.owner, json!({"note":"x".repeat(501)})).await;
    let r = call(&w, "GET", &w.owner, json!(null)).await;
    assert_eq!(r.json["note"].as_str().unwrap().chars().count(), 500);
    w.t.finish().await;
}

#[tokio::test]
async fn solo_administradores_acceden_y_dispositivo_ajeno_es_404() {
    let Some(w) = world().await else { return };
    call(&w, "PUT", &w.owner, json!({"note":"Secreta"})).await;

    // Un viewer por invitación y un usuario sin relación no leen ni escriben.
    let viewer = w.t.user().await;
    let r =
        w.t.json(
            "POST",
            &format!("/api/v1/networks/{}/invitations", w.net),
            Some(&w.owner),
            json!({"role":"viewer"}),
        )
        .await;
    let token = r.json["token"].as_str().unwrap().to_owned();
    let r =
        w.t.json(
            "POST",
            "/api/v1/invitations/accept",
            Some(&viewer),
            json!({"token":token}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let stranger = w.t.user().await;
    for s in [&viewer, &stranger] {
        for (method, body) in [
            ("GET", json!(null)),
            ("PUT", json!({"note":"x"})),
            ("DELETE", json!(null)),
        ] {
            let r = call(&w, method, s, body).await;
            assert!(
                r.status == StatusCode::FORBIDDEN || r.status == StatusCode::NOT_FOUND,
                "{method}: {}",
                r.json
            );
            assert!(!r.body.windows(7).any(|b| b == b"Secreta"));
        }
    }

    // Un token de servicio de solo lectura tampoco.
    let r =
        w.t.json(
            "POST",
            &format!("/api/v1/orgs/{}/service-tokens", w.org),
            Some(&w.owner),
            json!({"name":"asistente","ttl_secs":3600}),
        )
        .await;
    let service = r.json["token"].as_str().unwrap().to_owned();
    let r =
        w.t.send(
            Request::builder()
                .uri(path(&w))
                .header("authorization", format!("Bearer {service}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(!r.body.windows(7).any(|b| b == b"Secreta"));

    // La lista general de dispositivos no la incluye.
    let r =
        w.t.json(
            "GET",
            &format!("/api/v1/networks/{}/devices", w.net),
            Some(&w.owner),
            json!(null),
        )
        .await;
    assert!(!String::from_utf8_lossy(&r.body).contains("Secreta"));

    let ajeno = format!("/api/v1/networks/{}/devices/{}/note", w.net, Uuid::new_v4());
    w.t.json("GET", &ajeno, Some(&w.owner), json!(null))
        .await
        .error(StatusCode::NOT_FOUND, "not_found");
    w.t.finish().await;
}

#[tokio::test]
async fn la_auditoria_registra_el_cambio_sin_el_texto() {
    let Some(w) = world().await else { return };
    call(&w, "PUT", &w.owner, json!({"note":"Texto confidencial"})).await;
    call(&w, "DELETE", &w.owner, json!(null)).await;
    let r =
        w.t.json(
            "GET",
            &format!("/api/v1/networks/{}/audit", w.net),
            Some(&w.owner),
            json!(null),
        )
        .await;
    let text = String::from_utf8_lossy(&r.body).into_owned();
    assert!(
        text.contains("device.note\"") && text.contains("device.note_remove"),
        "{text}"
    );
    assert!(!text.contains("confidencial"));
    w.t.finish().await;
}

#[tokio::test]
async fn la_lista_devuelve_solo_las_notas_existentes_y_solo_a_administradores() {
    let Some(w) = world().await else { return };
    let list = format!("/api/v1/networks/{}/device-notes", w.net);
    let r = w.t.json("GET", &list, Some(&w.owner), json!(null)).await;
    assert_eq!(r.json, json!([]));
    call(&w, "PUT", &w.owner, json!({"note":"Router del almacén"})).await;
    let r = w.t.json("GET", &list, Some(&w.owner), json!(null)).await;
    assert_eq!(r.json.as_array().unwrap().len(), 1, "{}", r.json);
    assert_eq!(r.json[0]["device_id"], w.dev.to_string());
    assert_eq!(r.json[0]["note"], "Router del almacén");

    let stranger = w.t.user().await;
    let r = w.t.json("GET", &list, Some(&stranger), json!(null)).await;
    assert!(r.status == StatusCode::FORBIDDEN || r.status == StatusCode::NOT_FOUND);
    let r =
        w.t.json(
            "POST",
            &format!("/api/v1/orgs/{}/service-tokens", w.org),
            Some(&w.owner),
            json!({"name":"asistente","ttl_secs":3600}),
        )
        .await;
    let service = r.json["token"].as_str().unwrap().to_owned();
    let r =
        w.t.send(
            Request::builder()
                .uri(&list)
                .header("authorization", format!("Bearer {service}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(!String::from_utf8_lossy(&r.body).contains("almacén"));
    w.t.finish().await;
}
