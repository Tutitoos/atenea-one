// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::print_stderr)] // soporte de pruebas
mod common;
use atenea_one_control_plane::{AppState, config::Config, router};
use atenea_one_identity::{generate_seed, signing_key};
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::*;
use serde_json::json;
use tower::ServiceExt;
use uuid::Uuid;

fn enroll_request(peer: &str, real_ip: Option<&str>) -> Request<Body> {
    let d = Device::new();
    let mut b = Request::builder()
        .method("POST")
        .uri("/api/v1/enroll")
        .header("content-type", "application/json");
    if let Some(ip) = real_ip {
        b = b.header("x-real-ip", ip);
    }
    let mut r = b
        .body(Body::from(
            json!({"token":"inexistente","bundle":hex::encode(d.bundle.encode()),"name":"límite"})
                .to_string(),
        ))
        .unwrap();
    r.extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::new(
            peer.parse().unwrap(),
            1,
        )));
    r
}

#[tokio::test]
async fn ip_cliente_solo_se_toma_de_proxy_confiable() {
    let Some(t) = TestApp::configured(Config {
        enroll_per_minute: 2,
        trusted_proxies: vec!["198.51.100.0/24".parse().unwrap()],
        ..Config::default()
    })
    .await
    else {
        return;
    };
    // Tras el proxy confiable cada cliente real tiene su cubo.
    for (ip, status) in [
        ("203.0.113.1", StatusCode::UNAUTHORIZED),
        ("203.0.113.1", StatusCode::UNAUTHORIZED),
        ("203.0.113.1", StatusCode::TOO_MANY_REQUESTS),
        ("203.0.113.2", StatusCode::UNAUTHORIZED),
    ] {
        let r = t.send(enroll_request("198.51.100.7", Some(ip))).await;
        assert_eq!(r.status, status, "{ip}");
    }
    // Un peer no confiable no puede elegir su cubo con la cabecera.
    for (spoof, status) in [
        ("203.0.113.10", StatusCode::UNAUTHORIZED),
        ("203.0.113.11", StatusCode::UNAUTHORIZED),
        ("203.0.113.12", StatusCode::TOO_MANY_REQUESTS),
    ] {
        let r = t.send(enroll_request("192.0.2.50", Some(spoof))).await;
        assert_eq!(r.status, status, "{spoof}");
    }
    t.finish().await;
}

#[tokio::test]
async fn login_limitado_por_ip_y_con_tope_de_flujos() {
    let Some(t) = TestApp::configured(Config {
        login_per_minute: 1,
        ..Config::default()
    })
    .await
    else {
        return;
    };
    let login = || {
        let mut r = Request::builder()
            .uri("/auth/login")
            .body(Body::empty())
            .unwrap();
        r.extensions_mut()
            .insert(axum::extract::ConnectInfo(std::net::SocketAddr::new(
                "192.0.2.9".parse().unwrap(),
                1,
            )));
        r
    };
    assert_ne!(t.send(login()).await.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(t.send(login()).await.status, StatusCode::TOO_MANY_REQUESTS);
    t.finish().await;

    // Tope: con los flujos vigentes llenos ya no se rechaza a quien llega (se expulsa el más antiguo).
    let Some(t) = TestApp::new().await else {
        return;
    };
    sqlx::query("INSERT INTO oidc_flows(state_hash,pkce_verifier,nonce,expires_at) SELECT sha256(convert_to(g::text,'UTF8')),'v','n',now()+interval '5 minutes' FROM generate_series(1,10000) g")
        .execute(&t.pool)
        .await
        .unwrap();
    assert_ne!(t.send(login()).await.status, StatusCode::TOO_MANY_REQUESTS);
    t.finish().await;
}

#[tokio::test]
async fn login_comparte_cubo_dentro_de_una_ipv6_64() {
    let Some(t) = TestApp::configured(Config {
        login_per_minute: 1,
        ..Config::default()
    })
    .await
    else {
        return;
    };
    let login = |ip: &str| {
        let mut r = Request::builder()
            .uri("/auth/login")
            .body(Body::empty())
            .unwrap();
        r.extensions_mut()
            .insert(axum::extract::ConnectInfo(std::net::SocketAddr::new(
                ip.parse().unwrap(),
                1,
            )));
        r
    };
    assert_ne!(
        t.send(login("2001:db8:1:2::1")).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Otra dirección de la misma /64 comparte el cubo; otra /64 tiene el suyo.
    assert_eq!(
        t.send(login("2001:db8:1:2:ffff::9")).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_ne!(
        t.send(login("2001:db8:1:3::1")).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    t.finish().await;
}

#[tokio::test]
async fn purga_flujos_y_sesiones_caducados() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let live = t.user().await;
    sqlx::query("INSERT INTO oidc_flows(state_hash,pkce_verifier,nonce,expires_at) VALUES ('\\x01','v','n',now()-interval '1 minute'),('\\x02','v','n',now()+interval '5 minutes')")
        .execute(&t.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sessions(id,user_id,csrf_hash,csrf_token,created_at,expires_at,last_seen_at) SELECT sha256('viejo'),user_id,csrf_hash,csrf_token,now()-interval '9 hours',now()-interval '1 hour',now()-interval '2 hours' FROM sessions LIMIT 1")
        .execute(&t.pool)
        .await
        .unwrap();
    atenea_one_control_plane::auth::purge(&t.pool)
        .await
        .unwrap();
    let flows: i64 = sqlx::query_scalar("SELECT count(*) FROM oidc_flows")
        .fetch_one(&t.pool)
        .await
        .unwrap();
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&t.pool)
        .await
        .unwrap();
    assert_eq!((flows, sessions), (1, 1));
    let _ = live;
    t.finish().await;
}

async fn approved(t: &TestApp) -> (Session, Uuid, Device) {
    let s = t.user().await;
    let org = t.org(&s).await;
    let root = signing_key(generate_seed());
    let net = t.network(&s, org, &root, "10.61.0.0/24", "fd61::/64").await;
    let token = t.token(&s, net, true).await;
    let d = Device::new();
    assert_eq!(t.enroll(&token, &d).await.status, StatusCode::CREATED);
    t.certificate(&s, net, &root).await;
    (s, net, d)
}

/// Revocar un dispositivo bloquea la red y borra sus códigos sin consumir; un alta con uno de esos códigos
/// debe esperar a la red sin haber tocado el token, o las dos transacciones se esperan mutuamente (deadlock).
#[tokio::test]
async fn alta_y_borrado_de_codigos_concurrentes_no_se_interbloquean() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (s, net, _) = approved(&t).await;
    let token = t.token(&s, net, false).await;
    // El borrado de `revoke_in`, con su orden: primero la red, después los códigos.
    let mut c = connection(&t.pool).await;
    sqlx::query("BEGIN").execute(&mut c).await.unwrap();
    sqlx::query("SELECT id FROM networks WHERE id=$1 FOR UPDATE")
        .bind(net)
        .execute(&mut c)
        .await
        .unwrap();
    let newcomer = Device::new();
    let enroll = t.enroll(&token, &newcomer);
    let revoke = async {
        // Deja que el alta llegue a su espera antes de borrar.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let deleted = sqlx::query(
            "DELETE FROM enrollment_tokens WHERE network_id=$1 AND consumed_at IS NULL",
        )
        .bind(net)
        .execute(&mut c)
        .await;
        sqlx::query("COMMIT").execute(&mut c).await.unwrap();
        deleted
    };
    let (enrolled, deleted) = tokio::join!(enroll, revoke);
    assert_eq!(
        deleted
            .expect("el borrado no debe abortar por interbloqueo")
            .rows_affected(),
        1
    );
    enrolled.error(StatusCode::UNAUTHORIZED, "invalid_token");
    t.finish().await;
}

#[tokio::test]
async fn config_limitada_por_dispositivo_y_auditoria_acotada() {
    let Some(t) = TestApp::configured(Config {
        device_per_minute: 2,
        ..Config::default()
    })
    .await
    else {
        return;
    };
    let (_, _, d) = approved(&t).await;
    for expected in [
        StatusCode::OK,
        StatusCode::OK,
        StatusCode::TOO_MANY_REQUESTS,
    ] {
        let r = t.config(&d, now(), *Uuid::new_v4().as_bytes()).await;
        assert_eq!(r.status, expected, "{}", r.json);
    }
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action='config.issue'")
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(audited, 1);
    t.finish().await;
}

#[tokio::test]
async fn dispositivo_pendiente_no_toma_el_bloqueo_de_la_red() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let s = t.user().await;
    let org = t.org(&s).await;
    let root = signing_key(generate_seed());
    let net = t.network(&s, org, &root, "10.62.0.0/24", "fd62::/64").await;
    let token = t.token(&s, net, false).await;
    let d = Device::new();
    t.enroll(&token, &d).await;
    // Con la fila de la red bloqueada, un pendiente se rechaza sin esperar al bloqueo.
    let mut c = connection(&t.pool).await;
    sqlx::query("BEGIN").execute(&mut c).await.unwrap();
    sqlx::query("SELECT id FROM networks WHERE id=$1 FOR UPDATE")
        .bind(net)
        .execute(&mut c)
        .await
        .unwrap();
    let (ts, nonce) = (now(), *Uuid::new_v4().as_bytes());
    let r = tokio::time::timeout(std::time::Duration::from_secs(5), t.config(&d, ts, nonce))
        .await
        .expect("no debe esperar al bloqueo");
    r.error(StatusCode::FORBIDDEN, "device_not_approved");
    // Tampoco ocupa la caché de nonces compartida: la misma petición repetida no es una repetición (401).
    t.config(&d, ts, nonce)
        .await
        .error(StatusCode::FORBIDDEN, "device_not_approved");
    sqlx::query("ROLLBACK").execute(&mut c).await.unwrap();
    t.finish().await;
}

#[tokio::test]
async fn estado_con_firma_invalida_no_bloquea_la_fila_del_dispositivo() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (_, _, d) = approved(&t).await;
    let mut c = connection(&t.pool).await;
    sqlx::query("BEGIN").execute(&mut c).await.unwrap();
    sqlx::query("SELECT id FROM devices WHERE id=$1 FOR UPDATE")
        .bind(d.id)
        .execute(&mut c)
        .await
        .unwrap();
    let other = Device::new();
    let header = atenea_one_identity::api_auth::sign_request(
        &other.key,
        *d.id.as_bytes(),
        "POST",
        "/api/v1/device/status",
        b"{}",
        now(),
        [7; 16],
    );
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/device/status")
        .header("authorization", header)
        .body(Body::from("{}"))
        .unwrap();
    let r = tokio::time::timeout(std::time::Duration::from_secs(5), t.send(request))
        .await
        .expect("la firma se verifica antes de bloquear");
    r.error(StatusCode::UNAUTHORIZED, "invalid_signature");
    sqlx::query("ROLLBACK").execute(&mut c).await.unwrap();
    t.finish().await;
}

#[tokio::test]
async fn cidr_de_red_debe_ser_privado_y_no_demasiado_amplio() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let s = t.user().await;
    let org = t.org(&s).await;
    let root = signing_key(generate_seed());
    for (v4, v6) in [
        ("0.0.0.0/0", "fd63::/64"),
        ("8.0.0.0/8", "fd63::/64"),
        ("10.0.0.0/7", "fd63::/64"),
        ("10.63.0.0/24", "::/0"),
        ("10.63.0.0/24", "2001:db8::/32"),
        ("10.63.0.0/24", "fc00::/16"),
    ] {
        let r = t.json("POST", &format!("/api/v1/orgs/{org}/networks"), Some(&s), json!({"name":Uuid::new_v4().to_string(),"ipv4_cidr":v4,"ipv6_cidr":v6,"root_anchor":hex::encode(root.verifying_key().to_bytes())})).await;
        r.error(StatusCode::BAD_REQUEST, "invalid_cidr");
    }
    t.network(&s, org, &root, "10.0.0.0/8", "fc00::/32").await;
    // La restricción de base de datos también protege altas fuera de la API.
    let direct = sqlx::query("INSERT INTO networks(id,org_id,name,ipv4_cidr,ipv6_cidr,root_anchor) VALUES($1,$2,'x','8.0.0.0/8','fd64::/64',$3)")
        .bind(Uuid::new_v4())
        .bind(org)
        .bind(vec![1u8; 32])
        .execute(&t.pool)
        .await;
    assert!(direct.is_err());
    t.finish().await;
}

#[tokio::test]
async fn endpoints_fijados_se_sanean() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (s, net, d) = approved(&t).await;
    for bad in [
        json!(["127.0.0.1:1234"]),
        json!(["224.0.0.1:1234"]),
        json!(["0.0.0.0:1234"]),
        json!(["[::1]:1234"]),
        json!(["192.0.2.1:0"]),
    ] {
        let r = t
            .json(
                "PATCH",
                &format!("/api/v1/networks/{net}/devices/{}", d.id),
                Some(&s),
                json!({"endpoints":bad}),
            )
            .await;
        r.error(StatusCode::BAD_REQUEST, "invalid_endpoints");
    }
    sqlx::query("UPDATE devices SET endpoints=$1 WHERE id=$2")
        .bind(json!(["127.0.0.1:1234", "192.0.2.8:443", "[fe80::1]:443"]))
        .bind(d.id)
        .execute(&t.pool)
        .await
        .unwrap();
    let mut connection = t.pool.acquire().await.unwrap();
    let devices = atenea_one_control_plane::issue::load_devices(&mut connection, net)
        .await
        .unwrap();
    assert_eq!(
        devices[0].endpoints,
        vec!["192.0.2.8:443".parse::<std::net::SocketAddr>().unwrap()]
    );
    drop(connection);
    t.finish().await;
}

async fn inventory(t: &TestApp, s: &Session, net: Uuid, query: &str) -> Reply {
    t.json(
        "GET",
        &format!("/api/v1/networks/{net}/devices{query}"),
        Some(s),
        serde_json::Value::Null,
    )
    .await
}

/// `?revocados=0` omite los revocados del inventario (que no se borran y crecen sin límite); sin parámetro o con `1`
/// la respuesta es la de siempre; cualquier otro valor es 400.
#[tokio::test]
async fn el_inventario_puede_omitir_los_revocados() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (s, net, d) = approved(&t).await;
    assert_eq!(
        inventory(&t, &s, net, "")
            .await
            .json
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        t.action(&s, net, d.id, "revoke").await.status,
        StatusCode::OK
    );
    let all = inventory(&t, &s, net, "").await;
    assert_eq!(all.json.as_array().unwrap().len(), 1, "{}", all.json);
    assert_eq!(all.json[0]["status"], "revoked");
    let one = inventory(&t, &s, net, "?revocados=1").await;
    assert_eq!(one.json.as_array().unwrap().len(), 1);
    let live = inventory(&t, &s, net, "?revocados=0").await;
    assert_eq!(live.status, StatusCode::OK);
    assert!(live.json.as_array().unwrap().is_empty(), "{}", live.json);
    inventory(&t, &s, net, "?revocados=x")
        .await
        .error(StatusCode::BAD_REQUEST, "invalid_request");
    t.finish().await;
}

#[tokio::test]
async fn token_sin_cache_y_revocacion_idempotente() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (s, net, d) = approved(&t).await;
    let r = t
        .json(
            "POST",
            &format!("/api/v1/networks/{net}/enrollment-tokens"),
            Some(&s),
            json!({"ttl_secs":600}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.headers["cache-control"], "no-store");
    assert_eq!(r.headers["x-content-type-options"], "nosniff");
    assert_eq!(
        t.action(&s, net, d.id, "revoke").await.status,
        StatusCode::OK
    );
    let first: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT revoked_at FROM devices WHERE id=$1")
            .bind(d.id)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(
        t.action(&s, net, d.id, "revoke").await.status,
        StatusCode::OK
    );
    let second: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT revoked_at FROM devices WHERE id=$1")
            .bind(d.id)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(first, second);
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action='device.revoke'")
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(audits, 1);
    t.action(&s, net, Uuid::new_v4(), "revoke")
        .await
        .error(StatusCode::NOT_FOUND, "not_found");
    t.finish().await;
}

#[tokio::test]
async fn tope_de_flujos_oidc_expulsa_los_mas_antiguos_sin_rechazar() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    sqlx::query("INSERT INTO oidc_flows(state_hash,pkce_verifier,nonce,created_at,expires_at) SELECT sha256(convert_to(g::text,'UTF8')),'v','n',now()-interval '1 minute',now()+interval '5 minutes' FROM generate_series(1,9990) g")
        .execute(&t.pool)
        .await
        .unwrap();
    let tasks: Vec<_> = (0..40u32)
        .map(|i| {
            let pool = t.pool.clone();
            tokio::spawn(async move {
                atenea_one_control_plane::auth::insert_flow(&pool, &i.to_be_bytes(), "v", "n")
                    .await
                    .is_ok()
            })
        })
        .collect();
    let mut ok = 0;
    for task in tasks {
        ok += usize::from(task.await.unwrap());
    }
    // Entran los 40 y el total no pasa del tope: salen 30 de los antiguos, ninguno de los nuevos.
    assert_eq!(ok, 40);
    let (total, fresh): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE length(state_hash)=4) FROM oidc_flows",
    )
    .fetch_one(&t.pool)
    .await
    .unwrap();
    assert_eq!((total, fresh), (10_000, 40));
    t.finish().await;
}

fn leave_request(
    device: &Device,
    key: &atenea_one_identity::SigningKey,
    nonce: [u8; 16],
) -> Request<Body> {
    let auth = atenea_one_identity::api_auth::sign_request(
        key,
        *device.id.as_bytes(),
        "POST",
        "/api/v1/device/leave",
        b"",
        now(),
        nonce,
    );
    Request::builder()
        .method("POST")
        .uri("/api/v1/device/leave")
        .header("authorization", auth)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn salida_con_cuerpo_invalido_no_consume_el_nonce() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (_, _, d) = approved(&t).await;
    let auth = atenea_one_identity::api_auth::sign_request(
        &d.key,
        *d.id.as_bytes(),
        "POST",
        "/api/v1/device/leave",
        b"x",
        now(),
        [30; 16],
    );
    t.send(
        Request::builder()
            .method("POST")
            .uri("/api/v1/device/leave")
            .header("authorization", auth)
            .body(Body::from("x"))
            .unwrap(),
    )
    .await
    .error(StatusCode::BAD_REQUEST, "invalid_request");
    assert_eq!(
        t.send(leave_request(&d, &d.key, [30; 16])).await.status,
        StatusCode::OK
    );
    t.finish().await;
}

#[tokio::test]
async fn salida_firmada_revoca_solo_al_propietario_y_es_idempotente() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (s, net, d) = approved(&t).await;
    let (_, other_net, other) = approved(&t).await;
    let sibling = Device::new();
    let token = t.token(&s, net, true).await;
    assert_eq!(t.enroll(&token, &sibling).await.status, StatusCode::CREATED);
    let allocated: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ip_allocations WHERE device_id=$1")
            .bind(d.id)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(allocated, 2);
    let pending = Device::new();
    assert_eq!(
        t.json(
            "PUT",
            &format!("/api/v1/networks/{net}/join-policy"),
            Some(&s),
            json!({"policy":"con_solicitud"})
        )
        .await
        .status,
        StatusCode::OK
    );
    let reply = t
        .json(
            "POST",
            &format!("/api/v1/networks/{net}/join-requests"),
            None,
            json!({"bundle":hex::encode(pending.bundle.encode()),"name":"pendiente sintético"}),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let unknown = Device::new();
    for request in [
        Request::builder()
            .method("POST")
            .uri("/api/v1/device/leave")
            .body(Body::empty())
            .unwrap(),
        leave_request(&d, &other.key, [10; 16]),
        leave_request(&unknown, &unknown.key, [11; 16]),
    ] {
        t.send(request)
            .await
            .error(StatusCode::UNAUTHORIZED, "invalid_signature");
    }
    let status: String = sqlx::query_scalar("SELECT status FROM devices WHERE id=$1")
        .bind(d.id)
        .fetch_one(&t.pool)
        .await
        .unwrap();
    assert_eq!(status, "approved");
    sqlx::query("INSERT INTO device_routes(id,network_id,device_id,prefix,status,snat) VALUES($1,$2,$3,'192.168.50.0/24','approved',true)").bind(Uuid::new_v4()).bind(net).bind(d.id).execute(&t.pool).await.unwrap();
    // ±65 s: fuera de la ventana de 60 s aunque el reloj avance un par de segundos entre esta lectura y la del servidor.
    for timestamp in [now() - 65, now() + 65] {
        let auth = atenea_one_identity::api_auth::sign_request(
            &d.key,
            *d.id.as_bytes(),
            "POST",
            "/api/v1/device/leave",
            b"",
            timestamp,
            [20; 16],
        );
        t.send(
            Request::builder()
                .method("POST")
                .uri("/api/v1/device/leave")
                .header("authorization", auth)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .error(StatusCode::UNAUTHORIZED, "invalid_signature");
    }
    let auth = atenea_one_identity::api_auth::sign_request(
        &d.key,
        *d.id.as_bytes(),
        "GET",
        "/api/v1/device/config",
        b"",
        now(),
        [21; 16],
    );
    t.send(
        Request::builder()
            .method("POST")
            .uri("/api/v1/device/leave")
            .header("authorization", auth)
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .error(StatusCode::UNAUTHORIZED, "invalid_signature");
    let body = json!({"device_id":other.id,"network_id":other_net}).to_string();
    let auth = atenea_one_identity::api_auth::sign_request(
        &d.key,
        *d.id.as_bytes(),
        "POST",
        "/api/v1/device/leave",
        body.as_bytes(),
        now(),
        [22; 16],
    );
    t.send(
        Request::builder()
            .method("POST")
            .uri("/api/v1/device/leave")
            .header("authorization", auth)
            .body(Body::from(body))
            .unwrap(),
    )
    .await
    .error(StatusCode::BAD_REQUEST, "invalid_request");
    assert_eq!(
        t.send(leave_request(&d, &d.key, [12; 16])).await.status,
        StatusCode::OK
    );
    t.send(leave_request(&d, &d.key, [12; 16]))
        .await
        .error(StatusCode::UNAUTHORIZED, "invalid_signature");
    let first: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT revoked_at FROM devices WHERE id=$1")
            .bind(d.id)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(
        t.send(leave_request(&d, &d.key, [13; 16])).await.status,
        StatusCode::OK
    );
    let second: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT revoked_at FROM devices WHERE id=$1")
            .bind(d.id)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(first, second);
    let allocations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ip_allocations WHERE device_id=$1")
            .bind(d.id)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(allocations, 0);
    let routes: i64 = sqlx::query_scalar("SELECT count(*) FROM device_routes WHERE device_id=$1 AND status='rejected' AND snat IS NULL AND decided_by IS NULL").bind(d.id).fetch_one(&t.pool).await.unwrap();
    assert_eq!(routes, 1);
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE actor_kind='device' AND actor_id=$1 AND target=$1 AND action='device.leave'").bind(d.id.to_string()).fetch_one(&t.pool).await.unwrap();
    assert_eq!(audits, 1);
    t.config(&d, now(), [14; 16])
        .await
        .error(StatusCode::FORBIDDEN, "device_not_approved");
    assert_eq!(
        t.send(leave_request(&pending, &pending.key, [15; 16]))
            .await
            .status,
        StatusCode::OK
    );
    let status: String =
        sqlx::query_scalar("SELECT status FROM devices WHERE id=$1 AND network_id=$2")
            .bind(other.id)
            .bind(other_net)
            .fetch_one(&t.pool)
            .await
            .unwrap();
    assert_eq!(status, "approved");
    let status: String = sqlx::query_scalar("SELECT status FROM devices WHERE id=$1")
        .bind(sibling.id)
        .fetch_one(&t.pool)
        .await
        .unwrap();
    assert_eq!(status, "approved");
    let status: String = sqlx::query_scalar("SELECT status FROM devices WHERE id=$1")
        .bind(pending.id)
        .fetch_one(&t.pool)
        .await
        .unwrap();
    assert_eq!(status, "revoked");
    t.finish().await;
}

#[tokio::test]
async fn salida_respeta_limites_de_cuerpo_y_ritmo() {
    let Some(t) = TestApp::configured(Config {
        device_per_minute: 1,
        ..Config::default()
    })
    .await
    else {
        return;
    };
    let (_, _, d) = approved(&t).await;
    t.send(
        Request::builder()
            .method("POST")
            .uri("/api/v1/device/leave")
            .body(Body::from(vec![0; 1025]))
            .unwrap(),
    )
    .await
    .error(StatusCode::BAD_REQUEST, "invalid_request");
    assert_eq!(
        t.send(leave_request(&d, &d.key, [30; 16])).await.status,
        StatusCode::OK
    );
    t.send(leave_request(&d, &d.key, [31; 16]))
        .await
        .error(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    t.finish().await;
}

async fn setting(pool: &sqlx::PgPool, name: &str) -> String {
    sqlx::query_scalar("SELECT current_setting($1)")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn pool_del_servicio_acota_espera_y_bloqueo_pero_no_las_migraciones() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let options = (*t.pool.connect_options()).clone();
    let service = atenea_one_control_plane::db::pool(options.clone(), true)
        .await
        .unwrap();
    assert_eq!(
        service.options().get_acquire_timeout(),
        std::time::Duration::from_secs(5)
    );
    assert_eq!(setting(&service, "lock_timeout").await, "5s");
    assert_eq!(setting(&service, "statement_timeout").await, "30s");
    // Una migración (p. ej. un índice en una tabla grande) puede superar cualquier plazo.
    let migrator = atenea_one_control_plane::db::pool(options, false)
        .await
        .unwrap();
    assert_eq!(
        setting(&migrator, "statement_timeout").await,
        setting(&t.pool, "statement_timeout").await
    );
    service.close().await;
    migrator.close().await;
    t.finish().await;
}

#[tokio::test]
async fn bloqueo_de_red_vence_por_lock_timeout_y_responde_500() {
    let Some(t) = TestApp::new().await else {
        return;
    };
    let (_, net, d) = approved(&t).await;
    let service = atenea_one_control_plane::db::pool((*t.pool.connect_options()).clone(), true)
        .await
        .unwrap();
    let app = router(AppState::new(
        service.clone(),
        Config::default(),
        t.issuer.clone(),
    ));
    // Con la fila de la red bloqueada, la emisión no espera para siempre: vence `lock_timeout`.
    let mut c = connection(&t.pool).await;
    sqlx::query("BEGIN").execute(&mut c).await.unwrap();
    sqlx::query("SELECT id FROM networks WHERE id=$1 FOR UPDATE")
        .bind(net)
        .execute(&mut c)
        .await
        .unwrap();
    let auth = atenea_one_identity::api_auth::sign_request(
        &d.key,
        *d.id.as_bytes(),
        "GET",
        "/api/v1/device/config",
        b"",
        now(),
        *Uuid::new_v4().as_bytes(),
    );
    let request = Request::builder()
        .uri("/api/v1/device/config")
        .header("authorization", auth)
        .body(Body::empty())
        .unwrap();
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), app.oneshot(request))
        .await
        .expect("el bloqueo debe vencer")
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    sqlx::query("ROLLBACK").execute(&mut c).await.unwrap();
    drop(c);
    service.close().await;
    t.finish().await;
}
