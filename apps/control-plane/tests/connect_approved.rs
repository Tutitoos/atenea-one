// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::print_stderr)] // soporte de pruebas
//! ADR-034: conectar de una vez los dispositivos ya aprobados de una red.
mod common;

use atenea_one_identity::{generate_seed, signing_key};
use axum::http::StatusCode;
use common::{Device, Session, TestApp};
use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

async fn network(t: &TestApp, s: &Session, auto: bool, v4: &str, v6: &str) -> Uuid {
    let org = t.org(s).await;
    let root = signing_key(generate_seed());
    t.network_with(s, org, &root, v4, v6, auto).await
}

/// Dispositivo aprobado con la red en el estado que se indica.
async fn approved(t: &TestApp, s: &Session, net: Uuid, auto: bool) -> Device {
    set_auto(t, s, net, auto).await;
    let d = Device::new();
    let token = t.token(s, net, true).await;
    assert_eq!(t.enroll(&token, &d).await.status, StatusCode::CREATED);
    d
}

async fn set_auto(t: &TestApp, s: &Session, net: Uuid, on: bool) {
    let r = t
        .json(
            "PATCH",
            &format!("/api/v1/networks/{net}"),
            Some(s),
            json!({"auto_connect": on}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
}

async fn order(t: &TestApp, d: &Device) -> (i64, bool) {
    let row =
        sqlx::query("SELECT approval_order,auto_connect_on_approval FROM devices WHERE id=$1")
            .bind(d.id)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    (
        row.get("approval_order"),
        row.get("auto_connect_on_approval"),
    )
}

async fn auto_peers(t: &TestApp, s: &Session, net: Uuid, d: &Device) -> Vec<Uuid> {
    let r = t
        .json(
            "GET",
            &format!("/api/v1/networks/{net}/devices/{}/auto-peers", d.id),
            Some(s),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let mut peers: Vec<Uuid> = r
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().parse().unwrap())
        .collect();
    peers.sort();
    peers
}

fn sorted(devices: &[&Device]) -> Vec<Uuid> {
    let mut out: Vec<Uuid> = devices.iter().map(|d| d.id).collect();
    out.sort();
    out
}

fn path(net: Uuid) -> String {
    format!("/api/v1/networks/{net}/connect-approved")
}

async fn audits(t: &TestApp, net: Uuid) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT detail FROM audit_events WHERE network_id=$1 AND action='network.connect_approved'",
    )
    .bind(net)
    .fetch_all(&t.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn conecta_a_todos_los_aprobados_con_excepciones_idempotencia_y_auditoria() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let s = t.user().await;
    let net = network(&t, &s, false, "10.140.0.0/16", "fd40::/64").await;
    // A y B se aprobaron en manual; C con el ajuste activo; D otra vez en manual; E es anterior a ADR-031 (orden 0).
    let a = approved(&t, &s, net, false).await;
    let b = approved(&t, &s, net, false).await;
    let c = approved(&t, &s, net, true).await;
    let d = approved(&t, &s, net, false).await;
    let e = approved(&t, &s, net, false).await;
    sqlx::query("UPDATE devices SET approval_order=0 WHERE id=$1")
        .bind(e.id)
        .execute(&t.pool)
        .await
        .unwrap();
    // Un pendiente no participa.
    let pending = Device::new();
    let token = t.token(&s, net, false).await;
    assert_eq!(t.enroll(&token, &pending).await.status, StatusCode::CREATED);
    // C era el único con conexiones: con A, B y E, que son anteriores. Una excepción A-C debe sobrevivir.
    let cut = t
        .json(
            "DELETE",
            &format!(
                "/api/v1/networks/{net}/devices/{}/auto-peers/{}",
                c.id, a.id
            ),
            Some(&s),
            Value::Null,
        )
        .await;
    assert_eq!(cut.status, StatusCode::NO_CONTENT, "{}", cut.json);
    let before = [
        order(&t, &a).await,
        order(&t, &b).await,
        order(&t, &c).await,
        order(&t, &d).await,
        order(&t, &e).await,
    ];

    // La vista previa no escribe.
    let preview = t.json("GET", &path(net), Some(&s), Value::Null).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.json);
    assert_eq!(
        preview.json,
        json!({"approved":5,"pairs_total":9,"pairs_new":7,"exceptions_kept":1,"manual_approved":4,"fits":{"ok":true},"applied":false})
    );
    assert_eq!(
        before,
        [
            order(&t, &a).await,
            order(&t, &b).await,
            order(&t, &c).await,
            order(&t, &d).await,
            order(&t, &e).await
        ]
    );

    // Un número distinto de aprobados es una confirmación sobre otra cosa: no cambia nada.
    t.json("POST", &path(net), Some(&s), json!({"approved":4}))
        .await
        .error(StatusCode::CONFLICT, "stale_preview");
    assert_eq!(order(&t, &e).await, (0, false));
    assert!(audits(&t, net).await.is_empty());

    let done = t
        .json("POST", &path(net), Some(&s), json!({"approved":5}))
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.json);
    assert_eq!(done.json["applied"], true);
    assert_eq!(done.json["pairs_new"], 7);
    // Todos con todos menos la excepción; el pendiente sigue fuera.
    assert_eq!(auto_peers(&t, &s, net, &a).await, sorted(&[&b, &d, &e]));
    assert_eq!(auto_peers(&t, &s, net, &c).await, sorted(&[&b, &d, &e]));
    assert_eq!(auto_peers(&t, &s, net, &e).await, sorted(&[&a, &b, &c, &d]));
    // Órdenes únicos, ajuste activo en todos, y los que ya tenían orden lo conservan.
    let after = [
        order(&t, &a).await,
        order(&t, &b).await,
        order(&t, &c).await,
        order(&t, &d).await,
        order(&t, &e).await,
    ];
    assert!(after.iter().all(|(_, auto)| *auto));
    let mut orders: Vec<i64> = after.iter().map(|(o, _)| *o).collect();
    assert_eq!(
        orders[..4],
        before[..4].iter().map(|(o, _)| *o).collect::<Vec<_>>()[..]
    );
    orders.sort_unstable();
    orders.dedup();
    assert_eq!(orders.len(), 5);
    assert!(after[4].0 > after[3].0);
    assert_eq!(order(&t, &pending).await, (0, false));
    // La acción no toca el ajuste de la red.
    let setting: bool = sqlx::query_scalar("SELECT auto_connect FROM networks WHERE id=$1")
        .bind(net)
        .fetch_one(&t.pool)
        .await
        .unwrap();
    assert!(!setting);
    // Auditoría con los valores anteriores de los cuatro modificados (A, B, D, E).
    let log = audits(&t, net).await;
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["pairs_new"], 7);
    let previous = log[0]["previous"].as_array().unwrap();
    assert_eq!(previous.len(), 4);
    let e_before = previous
        .iter()
        .find(|p| p["device_id"] == json!(e.id))
        .unwrap();
    assert_eq!(e_before["approval_order"], 0);
    assert_eq!(e_before["auto_connect_on_approval"], false);

    // Idempotente: no cambia nada, no vuelve a auditar.
    let again = t
        .json("POST", &path(net), Some(&s), json!({"approved":5}))
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.json);
    assert_eq!(again.json["pairs_new"], 0);
    assert_eq!(again.json["manual_approved"], 0);
    assert_eq!(again.json["exceptions_kept"], 1);
    assert_eq!(
        after,
        [
            order(&t, &a).await,
            order(&t, &b).await,
            order(&t, &c).await,
            order(&t, &d).await,
            order(&t, &e).await
        ]
    );
    assert_eq!(audits(&t, net).await.len(), 1);
    t.finish().await;
}

#[tokio::test]
async fn quien_no_es_admin_no_puede_ni_ver_ni_aplicar() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let s = t.user().await;
    let net = network(&t, &s, false, "10.141.0.0/16", "fd41::/64").await;
    let d = approved(&t, &s, net, false).await;
    sqlx::query("UPDATE devices SET approval_order=0 WHERE id=$1")
        .bind(d.id)
        .execute(&t.pool)
        .await
        .unwrap();
    let other = t.user().await;
    let seen = t.json("GET", &path(net), Some(&other), Value::Null).await;
    assert!(seen.status.is_client_error(), "{}", seen.json);
    let tried = t
        .json("POST", &path(net), Some(&other), json!({"approved":1}))
        .await;
    assert!(tried.status.is_client_error(), "{}", tried.json);
    assert_eq!(order(&t, &d).await, (0, false));
    t.finish().await;
}

#[tokio::test]
async fn si_la_red_no_cabe_se_rechaza_entera_sin_cambios_parciales() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let s = t.user().await;
    let net = network(&t, &s, false, "10.142.0.0/16", "fd42::/64").await;
    // 130 agentes anteriores sin config_v3 y sin conexiones automáticas: conectarlos da 129 pares y 258 reglas a cada
    // uno, por encima de los 256 de v1/v2.
    let mut ids = Vec::new();
    for n in 1..=130_u32 {
        let d = Device::new();
        sqlx::query("INSERT INTO devices (id,network_id,name,status,noise_pubkey,identity_pubkey,bundle,approved_at,approval_order,auto_connect_on_approval) VALUES ($1,$2,'anterior','approved',$3,$4,$5,now(),0,false)")
            .bind(d.id).bind(net).bind(d.bundle.noise_pubkey.to_vec()).bind(d.bundle.identity_pubkey.to_vec()).bind(d.bundle.encode().to_vec())
            .execute(&t.pool).await.unwrap();
        for (family, addr) in [
            (4_i16, format!("10.142.{}.{}", n / 256, n % 256)),
            (6_i16, format!("fd42::{n:x}")),
        ] {
            sqlx::query("INSERT INTO ip_allocations (network_id,device_id,family,addr) VALUES ($1,$2,$3,$4::inet)")
                .bind(net).bind(d.id).bind(family).bind(addr).execute(&t.pool).await.unwrap();
        }
        ids.push(d.id);
    }
    let preview = t.json("GET", &path(net), Some(&s), Value::Null).await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.json);
    assert_eq!(preview.json["fits"]["ok"], false);
    assert_eq!(preview.json["fits"]["code"], "config_v3_required");
    let blamed = preview.json["fits"]["device_id"]
        .as_str()
        .unwrap()
        .parse::<Uuid>()
        .unwrap();
    assert!(ids.contains(&blamed));
    let refused = t
        .json("POST", &path(net), Some(&s), json!({"approved":130}))
        .await;
    refused.error(StatusCode::CONFLICT, "config_v3_required");
    assert_eq!(refused.json["error"]["device_id"], json!(blamed));
    let changed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM devices WHERE network_id=$1 AND (approval_order<>0 OR auto_connect_on_approval)",
    )
    .bind(net)
    .fetch_one(&t.pool)
    .await
    .unwrap();
    assert_eq!(changed, 0);
    assert!(audits(&t, net).await.is_empty());
    t.finish().await;
}

/// La acción y una aprobación compiten por el mismo bloqueo de red: gane quien gane, el resultado es coherente.
/// Si la acción va primero, la aprobación posterior sigue el ajuste de la red (desactivado: sin conexiones);
/// si la aprobación va primero, la confirmación queda obsoleta (`stale_preview`) y no cambia nada.
#[tokio::test]
async fn la_accion_y_una_aprobacion_concurrentes_no_dejan_estados_intermedios() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let s = t.user().await;
    let mut applied = 0;
    for round in 0..12_u8 {
        let net = network(
            &t,
            &s,
            false,
            &format!("10.{}.0.0/16", 150 + round),
            &format!("fd{:02x}::/64", 0x50 + round),
        )
        .await;
        let a = approved(&t, &s, net, false).await;
        let b = approved(&t, &s, net, false).await;
        let c = approved(&t, &s, net, false).await;
        let newcomer = Device::new();
        let token = t.token(&s, net, true).await;
        let url = path(net);
        let (action, enrolled) = tokio::join!(
            t.json("POST", &url, Some(&s), json!({"approved":3})),
            t.enroll(&token, &newcomer)
        );
        assert_eq!(enrolled.status, StatusCode::CREATED);
        let orders: Vec<i64> = sqlx::query_scalar(
            "SELECT approval_order FROM devices WHERE network_id=$1 AND status='approved' ORDER BY approval_order",
        )
        .bind(net)
        .fetch_all(&t.pool)
        .await
        .unwrap();
        assert_eq!(orders.len(), 4, "ronda {round}");
        assert!(
            orders.windows(2).all(|w| w[0] < w[1]) && orders[0] > 0,
            "órdenes repetidos o sin asignar: {orders:?} (ronda {round})"
        );
        if action.status == StatusCode::OK {
            applied += 1;
            assert_eq!(action.json["applied"], true);
            assert_eq!(auto_peers(&t, &s, net, &a).await, sorted(&[&b, &c]));
            assert_eq!(auto_peers(&t, &s, net, &b).await, sorted(&[&a, &c]));
            assert_eq!(auto_peers(&t, &s, net, &c).await, sorted(&[&a, &b]));
            assert!(
                auto_peers(&t, &s, net, &newcomer).await.is_empty(),
                "la aprobación posterior debe seguir el ajuste desactivado (ronda {round})"
            );
            assert_eq!(audits(&t, net).await.len(), 1);
        } else {
            action.error(StatusCode::CONFLICT, "stale_preview");
            for d in [&a, &b, &c, &newcomer] {
                assert!(auto_peers(&t, &s, net, d).await.is_empty(), "ronda {round}");
                assert!(!order(&t, d).await.1, "ronda {round}");
            }
            assert!(audits(&t, net).await.is_empty());
        }
    }
    println!(
        "acción primero: {applied} de 12 rondas; aprobación primero: {}",
        12 - applied
    );
    t.finish().await;
}
