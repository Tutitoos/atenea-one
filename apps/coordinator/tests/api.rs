// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::print_stderr)] // soporte de pruebas
use atenea_one_coordinator::{Coordinator, config::Config, router};
use atenea_one_identity::{api_auth::sign_request, *};
use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tower::ServiceExt;

struct Lab {
    state: Arc<Coordinator>,
    router: Router,
    now: Arc<AtomicU64>,
    nonce: AtomicU64,
}
impl Lab {
    fn new(mut config: Config) -> Self {
        config.anchors = vec![hex::encode(signing_key([1; 32]).verifying_key().to_bytes())];
        let now = Arc::new(AtomicU64::new(1000));
        let clock = now.clone();
        let state = Coordinator::with_clock(config, Arc::new(move || clock.load(Ordering::SeqCst)))
            .unwrap();
        Self {
            router: router(state.clone()),
            state,
            now,
            nonce: AtomicU64::new(1),
        }
    }
    async fn request(&self, method: &str, path: &str, data: Value, id: u8) -> (StatusCode, Value) {
        let bytes = if data.is_null() {
            vec![]
        } else {
            serde_json::to_vec(&data).unwrap()
        };
        let mut nonce = [0; 16];
        nonce[..8].copy_from_slice(&self.nonce.fetch_add(1, Ordering::SeqCst).to_be_bytes());
        let h = sign_request(
            &signing_key([id; 32]),
            [id; 16],
            method,
            path,
            &bytes,
            self.now.load(Ordering::SeqCst),
            nonce,
        );
        self.raw(method, path, bytes, Some(h)).await
    }
    async fn raw(
        &self,
        method: &str,
        path: &str,
        bytes: Vec<u8>,
        header: Option<String>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if let Some(h) = header {
            req = req.header("authorization", h);
        }
        let mut req = req.body(Body::from(bytes)).unwrap();
        req.extensions_mut().insert(ConnectInfo(
            "192.0.2.10:1234".parse::<SocketAddr>().unwrap(),
        ));
        let response = self.router.clone().oneshot(req).await.unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap())
    }
    async fn announce(&self, id: u8, peers: &[u8]) -> (StatusCode, Value) {
        self.request(
            "POST",
            "/v1/announce",
            announcement(id, peers, 1, 4, 1200, "192.0.2.1:443"),
            id,
        )
        .await
    }
    fn advance(&self, secs: u64) {
        self.now.fetch_add(secs, Ordering::SeqCst);
    }
}
fn announcement(id: u8, peers: &[u8], root: u8, network: u8, end: u64, candidate: &str) -> Value {
    let root = signing_key([root; 32]);
    let issuer = signing_key([2; 32]);
    let cert = IssuerCert::issue(
        &root,
        [network; 16],
        1,
        500,
        5000,
        issuer.verifying_key().to_bytes(),
        None,
    )
    .unwrap();
    let cfg = DeviceConfig {
        network_id: [network; 16],
        device_id: [id; 16],
        issuer_serial: 1,
        config_version: 1,
        not_before: 900,
        not_after: end,
        noise_pubkey: [id + 30; 32],
        identity_pubkey: signing_key([id; 32]).verifying_key().to_bytes(),
        mtu: 1400,
        tunnel_addrs: vec![format!("10.0.0.{id}").parse().unwrap()],
        network_prefixes: vec![Prefix {
            addr: "10.0.0.0".parse().unwrap(),
            len: 24,
        }],
        peers: peers
            .iter()
            .map(|p| Peer {
                device_id: [*p; 16],
                noise_pubkey: [p + 30; 32],
                addrs: vec![format!("10.0.0.{p}").parse().unwrap()],
                endpoints: vec![],
                routes: vec![],
            })
            .collect(),
        rules: vec![],
        advertised: vec![],
        dns: atenea_one_identity::DnsConfig::default(),
    };
    json!({"config":STANDARD.encode(issue_config(&issuer,&cert,&cfg).unwrap()),"candidates":[candidate,"127.0.0.1:3",candidate]})
}
fn peer(id: u8) -> Value {
    json!({"peer":hex::encode([id;16])})
}

#[tokio::test]
async fn admite_anuncio_grande_firmado_y_solo_autoriza_pares_mutuos() {
    let lab = Lab::new(Config::default());
    let issuer = signing_key([2; 32]);
    let cert = IssuerCert::issue(
        &signing_key([1; 32]),
        [4; 16],
        1,
        500,
        5000,
        issuer.verifying_key().to_bytes(),
        None,
    )
    .unwrap();
    let mut cfg = DeviceConfig {
        network_id: [4; 16],
        device_id: [3; 16],
        issuer_serial: 1,
        config_version: 1,
        not_before: 900,
        not_after: 1200,
        noise_pubkey: [33; 32],
        identity_pubkey: signing_key([3; 32]).verifying_key().to_bytes(),
        mtu: 1400,
        tunnel_addrs: vec!["fd00::1".parse().unwrap()],
        network_prefixes: vec![Prefix {
            addr: "fd00::".parse().unwrap(),
            len: 64,
        }],
        peers: vec![],
        rules: vec![],
        advertised: vec![],
        dns: Default::default(),
    };
    for i in 2..=500_u16 {
        let mut id = [0; 16];
        id[14..].copy_from_slice(&i.to_be_bytes());
        let mut key = [1; 32];
        key[30..].copy_from_slice(&i.to_be_bytes());
        if i == 2 {
            id = [4; 16];
            key = [34; 32];
        }
        cfg.peers.push(Peer {
            device_id: id,
            noise_pubkey: key,
            addrs: vec![format!("fd00::{i:x}").parse().unwrap()],
            endpoints: (1..=4)
                .map(|j| format!("[2001:db8:{j}::{i:x}]:51820").parse().unwrap())
                .collect(),
            routes: (1..=8)
                .map(|j| Prefix {
                    addr: format!("fd01:{i:x}:{j}::").parse().unwrap(),
                    len: 64,
                })
                .collect(),
        });
    }
    cfg.canonicalize();
    let announcement = json!({"config":STANDARD.encode(issue_config(&issuer,&cert,&cfg).unwrap()),"candidates":[]});
    assert!(serde_json::to_vec(&announcement).unwrap().len() > 160 * 1024);
    assert_eq!(
        lab.request("POST", "/v1/announce", announcement, 3).await.0,
        StatusCode::OK
    );
    assert_eq!(lab.announce(4, &[3]).await.0, StatusCode::OK);
    assert_eq!(lab.announce(5, &[3]).await.0, StatusCode::OK);
    assert_eq!(
        lab.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
        StatusCode::OK
    );
    assert_eq!(
        lab.request("POST", "/v1/rendezvous", peer(5), 3).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn valid_config_replacement_expiry_and_sweeper() {
    let l = Lab::new(Config::default());
    let (status, result) = l.announce(3, &[4]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result, json!({"ttl_secs":60,"observed_ip":"192.0.2.10"}));
    l.advance(2);
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(3, &[4], 1, 4, 1030, "192.0.2.9:9"),
            3
        )
        .await
        .0,
        StatusCode::OK
    );
    l.announce(4, &[3]).await;
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(3), 4).await.1["candidates"],
        json!(["192.0.2.9:9"])
    );
    l.advance(58); // Configuración +30 y TTL expiran exactamente aquí.
    l.state.sweep();
    assert_eq!(
        l.raw("GET", "/healthz", vec![], None).await.1["presence"],
        1
    );
    l.advance(2);
    assert_eq!(
        l.raw("GET", "/healthz", vec![], None).await.1["presence"],
        0
    );
}

#[tokio::test]
async fn configurations_and_authentication_rejected_uniformly() {
    let l = Lab::new(Config::default());
    for data in [
        announcement(3, &[], 9, 4, 1200, "192.0.2.1:1"),
        announcement(3, &[], 1, 4, 950, "192.0.2.1:1"),
    ] {
        assert_eq!(
            l.request("POST", "/v1/announce", data, 3).await,
            (
                StatusCode::FORBIDDEN,
                json!({"error":{"code":"invalid_config","message":"invalid_config"}})
            )
        );
    }
    let mut corrupt = announcement(3, &[], 1, 4, 1200, "192.0.2.1:1");
    let mut file = STANDARD
        .decode(corrupt["config"].as_str().unwrap())
        .unwrap();
    *file.last_mut().unwrap() ^= 1;
    corrupt["config"] = json!(STANDARD.encode(file));
    assert_eq!(
        l.request("POST", "/v1/announce", corrupt, 3).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(3, &[], 1, 4, 1200, "192.0.2.1:1"),
            4
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let bytes = serde_json::to_vec(&announcement(3, &[], 1, 4, 1200, "192.0.2.1:1")).unwrap();
    let good = sign_request(
        &signing_key([3; 32]),
        [3; 16],
        "POST",
        "/v1/announce",
        &bytes,
        1000,
        [1; 16],
    );
    let invalid = sign_request(
        &signing_key([8; 32]),
        [3; 16],
        "POST",
        "/v1/announce",
        &bytes,
        1000,
        [2; 16],
    );
    let skew = sign_request(
        &signing_key([3; 32]),
        [3; 16],
        "POST",
        "/v1/announce",
        &bytes,
        939,
        [3; 16],
    );
    for h in [invalid, skew, "nonsense".into()] {
        assert_eq!(
            l.raw("POST", "/v1/announce", bytes.clone(), Some(h))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        l.raw("POST", "/v1/announce", bytes.clone(), Some(good.clone()))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        l.raw("POST", "/v1/announce", bytes, Some(good)).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn mutual_authorization_and_uniform_unavailability() {
    let l = Lab::new(Config::default());
    l.announce(3, &[4, 5, 6]).await;
    l.announce(4, &[]).await;
    l.announce(5, &[3]).await;
    l.request(
        "POST",
        "/v1/announce",
        announcement(6, &[3], 1, 9, 1200, "192.0.2.1:1"),
        6,
    )
    .await;
    let absent = l.request("POST", "/v1/rendezvous", peer(7), 3).await;
    assert_eq!(absent.0, StatusCode::NOT_FOUND);
    for id in [4, 6] {
        assert_eq!(
            l.request("POST", "/v1/rendezvous", peer(id), 3).await,
            absent
        );
    }
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(3), 4).await,
        absent
    );
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(5), 3).await.0,
        StatusCode::OK
    );
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(3), 8).await.0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn long_poll_delivery_bounded_queue_and_event_expiry() {
    let l = Arc::new(Lab::new(Config {
        presence_ttl_secs: 1000,
        rendezvous_per_minute: 100,
        ..Config::default()
    }));
    l.announce(3, &[4]).await;
    l.announce(4, &[3]).await;
    let poll = {
        let l = l.clone();
        tokio::spawn(async move { l.request("GET", "/v1/events?wait=30", Value::Null, 4).await })
    };
    tokio::task::yield_now().await;
    l.request("POST", "/v1/rendezvous", peer(4), 3).await;
    let (status, value) = tokio::time::timeout(std::time::Duration::from_secs(1), poll)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["events"][0]["kind"], "connect");
    for _ in 0..20 {
        l.advance(1);
        assert_eq!(
            l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
            StatusCode::OK
        );
    }
    let value = l
        .request("GET", "/v1/events?wait=0", Value::Null, 4)
        .await
        .1;
    assert_eq!(value["events"].as_array().unwrap().len(), 16);
    assert_eq!(value["events"][0]["seq"], 6);
    l.advance(1);
    l.request("POST", "/v1/rendezvous", peer(4), 3).await;
    l.advance(30);
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 4)
            .await
            .1,
        json!({"events":[]})
    );
}

#[tokio::test(start_paused = true)]
async fn long_poll_outlives_the_request_timeout() {
    let l = Lab::new(Config::default());
    l.announce(3, &[]).await;
    // `wait=30` supera el plazo general de petición (10 s): con tiempo virtual, si el long-poll
    // no tuviera el suyo (40 s) el plazo general lo cortaría con 408 antes de acabar su espera.
    let (status, value) = l.request("GET", "/v1/events?wait=30", Value::Null, 3).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value, json!({"events":[]}));
}

#[tokio::test]
async fn rate_presence_nonce_body_and_poll_limits() {
    let l = Lab::new(Config {
        max_presences: 1,
        ..Config::default()
    });
    assert_eq!(l.announce(3, &[]).await.0, StatusCode::OK);
    assert_eq!(l.announce(3, &[]).await.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(l.announce(4, &[]).await.0, StatusCode::TOO_MANY_REQUESTS);
    let l = Lab::new(Config::default());
    l.announce(3, &[4]).await;
    l.announce(4, &[3]).await;
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
        StatusCode::OK
    );
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    let l = Lab::new(Config {
        rendezvous_per_minute: 1,
        ..Config::default()
    });
    l.announce(3, &[4]).await;
    l.announce(4, &[3]).await;
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
        StatusCode::OK
    );
    l.advance(1);
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    let l = Lab::new(Config {
        max_nonces: 1,
        ..Config::default()
    });
    l.announce(3, &[]).await;
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    let l = Lab::new(Config {
        max_body_bytes: 1,
        ..Config::default()
    });
    assert_eq!(l.announce(3, &[]).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

/// Un anuncio sin firmar desde `peer`, con `X-Real-IP` opcional: estado y cuerpo de la respuesta.
async fn announce_from(
    l: &Lab,
    peer: &str,
    real_ip: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/v1/announce")
        .header("content-type", "application/json");
    if let Some(ip) = real_ip {
        req = req.header("x-real-ip", ip);
    }
    let mut req = req
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    let response = l.router.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn announce_is_limited_per_origin_before_reading_and_verifying_the_body() {
    let l = Lab::new(Config {
        announce_per_ip_per_minute: 2,
        ..Config::default()
    });
    // Sin firma ni configuración válida: hasta el cupo se rechaza al verificar, después ni se lee el cuerpo.
    let junk = json!({"config": "AAAA", "candidates": []});
    for _ in 0..2 {
        assert_eq!(
            announce_from(&l, "198.51.100.7:1", None, junk.clone())
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        announce_from(&l, "198.51.100.7:1", None, junk.clone())
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    // IPv6 por /64: otra dirección del mismo /64 comparte cupo; otro origen no.
    for _ in 0..2 {
        announce_from(&l, "[2001:db8:1:2::1]:1", None, junk.clone()).await;
    }
    assert_eq!(
        announce_from(&l, "[2001:db8:1:2::ffff]:1", None, junk.clone())
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        announce_from(&l, "198.51.100.8:1", None, junk.clone())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    // Sin proxy de confianza, X-Real-IP no cambia el origen: no sirve para saltarse el cupo.
    assert_eq!(
        announce_from(&l, "198.51.100.7:1", Some("203.0.113.1"), junk.clone())
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn behind_a_trusted_proxy_the_origin_is_its_x_real_ip() {
    let l = Lab::new(Config {
        announce_per_ip_per_minute: 1,
        trusted_proxies: vec!["172.30.84.2/32".parse().unwrap()],
        ..Config::default()
    });
    let junk = json!({"config": "AAAA", "candidates": []});
    // Todos llegan desde Caddy: cada cliente tiene su cupo, no uno compartido.
    for client in ["203.0.113.1", "203.0.113.2"] {
        assert_eq!(
            announce_from(&l, "172.30.84.2:5000", Some(client), junk.clone())
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        announce_from(&l, "172.30.84.2:5000", Some("203.0.113.1"), junk.clone())
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Y la IP observada que se devuelve es la del cliente.
    let body = announcement(3, &[], 1, 4, 1200, "192.0.2.1:443");
    let bytes = serde_json::to_vec(&body).unwrap();
    let auth = sign_request(
        &signing_key([3; 32]),
        [3; 16],
        "POST",
        "/v1/announce",
        &bytes,
        1000,
        [9; 16],
    );
    let mut req = Request::builder()
        .method("POST")
        .uri("/v1/announce")
        .header("content-type", "application/json")
        .header("authorization", auth)
        .header("x-real-ip", "203.0.113.50")
        .body(Body::from(bytes))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        "172.30.84.2:5000".parse::<SocketAddr>().unwrap(),
    ));
    let response = l.router.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["observed_ip"], "203.0.113.50");
}

#[tokio::test]
async fn device_nonce_quota_preserves_other_network() {
    let l = Lab::new(Config {
        max_nonces: 64,
        ..Config::default()
    });
    assert_eq!(l.announce(3, &[]).await.0, StatusCode::OK);
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(4, &[], 1, 5, 1200, "192.0.2.2:443"),
            4,
        )
        .await
        .0,
        StatusCode::OK
    );
    for _ in 0..100 {
        let status = l
            .request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .0;
        assert!(matches!(
            status,
            StatusCode::OK | StatusCode::TOO_MANY_REQUESTS
        ));
    }
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 4)
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn device_poll_quota_preserves_other_network_and_cancellation() {
    let l = Arc::new(Lab::new(Config::default()));
    assert_eq!(l.announce(3, &[]).await.0, StatusCode::OK);
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(4, &[], 1, 5, 1200, "192.0.2.2:443"),
            4,
        )
        .await
        .0,
        StatusCode::OK
    );
    let mut polls = Vec::new();
    for _ in 0..2 {
        let l = l.clone();
        polls.push(tokio::spawn(async move {
            l.request("GET", "/v1/events?wait=30", Value::Null, 3).await
        }));
        tokio::task::yield_now().await;
    }
    l.advance(2);
    assert_eq!(l.announce(3, &[]).await.0, StatusCode::OK);
    assert!(l.state.metrics_text().contains("atenea_one_long_polls 2\n"));
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 4)
            .await
            .0,
        StatusCode::OK
    );
    for poll in polls {
        poll.abort();
        let _ = poll.await;
    }
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .0,
        StatusCode::OK
    );
    assert!(l.state.metrics_text().contains("atenea_one_long_polls 0\n"));
}

#[tokio::test]
async fn network_nonce_quota_preserves_other_network() {
    let l = Lab::new(Config {
        max_nonces: 64,
        ..Config::default()
    });
    for id in 3..=6 {
        assert_eq!(l.announce(id, &[]).await.0, StatusCode::OK);
    }
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(7, &[], 1, 5, 1200, "192.0.2.2:443"),
            7
        )
        .await
        .0,
        StatusCode::OK
    );
    let mut accepted = 4;
    for id in 3..=6 {
        for _ in 0..15 {
            let status = l
                .request("GET", "/v1/events?wait=0", Value::Null, id)
                .await
                .0;
            if status == StatusCode::OK {
                accepted += 1;
            } else {
                assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
            }
        }
    }
    assert_eq!(accepted, 32);
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 7)
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn network_poll_quota_preserves_other_network() {
    let l = Arc::new(Lab::new(Config {
        max_long_polls: 16,
        ..Config::default()
    }));
    for id in 3..=5 {
        assert_eq!(l.announce(id, &[]).await.0, StatusCode::OK);
    }
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(6, &[], 1, 5, 1200, "192.0.2.2:443"),
            6
        )
        .await
        .0,
        StatusCode::OK
    );
    let mut polls = Vec::new();
    for id in [3, 3, 4, 4] {
        let l = l.clone();
        polls.push(tokio::spawn(async move {
            l.request("GET", "/v1/events?wait=30", Value::Null, id)
                .await
        }));
        tokio::task::yield_now().await;
    }
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 5)
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 6)
            .await
            .0,
        StatusCode::OK
    );
    for poll in polls {
        poll.abort();
        let _ = poll.await;
    }
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 5)
            .await
            .0,
        StatusCode::OK
    );
}
#[tokio::test]
async fn cancelled_poll_releases_capacity_and_sweeper_runs() {
    let l = Arc::new(Lab::new(Config {
        max_long_polls: 1,
        ..Config::default()
    }));
    l.announce(3, &[]).await;
    let poll = {
        let l = l.clone();
        tokio::spawn(async move { l.request("GET", "/v1/events?wait=30", Value::Null, 3).await })
    };
    tokio::task::yield_now().await;
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    poll.abort();
    let _ = poll.await;
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .0,
        StatusCode::OK
    );
    let (tx, rx) = tokio::sync::watch::channel(false);
    l.advance(60);
    let task = tokio::spawn(l.state.clone().run_sweeper(rx));
    tokio::task::yield_now().await;
    tx.send(true).unwrap();
    task.await.unwrap();
    assert_eq!(
        l.raw("GET", "/healthz", vec![], None).await.1["presence"],
        0
    );
}

struct RelayKey(std::path::PathBuf);
impl RelayKey {
    fn new() -> Self {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let path = std::env::temp_dir().join(format!(
            "atenea-one-relay-key-{}",
            hex::encode(generate_seed())
        ));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        writeln!(file, "{}", hex::encode([90; 32])).unwrap();
        Self(path)
    }
    fn config(&self) -> Config {
        self.config_with_relays(2)
    }
    fn config_with_relays(&self, count: u8) -> Config {
        Config {
            relay_signing_key_file: Some(self.0.clone()),
            relays: (1..=count)
                .map(|id| {
                    serde_json::from_value(json!({
                        "relay_id":hex::encode([id; 16]),
                        "name":format!("lab-{id}"),
                        "udp":"relay.example:443",
                        "tls":"[2001:db8::1]:443",
                        "tls_name":"relay.example"
                    }))
                    .unwrap()
                })
                .collect(),
            ..Config::default()
        }
    }
}
impl Drop for RelayKey {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}

fn checked_token(
    value: &Value,
    relay: u8,
    src: u8,
    dst: u8,
    now: u64,
) -> atenea_one_relay_core::RelayToken {
    assert_eq!(value["relay_id"], hex::encode([relay; 16]));
    let bytes = STANDARD.decode(value["token"].as_str().unwrap()).unwrap();
    assert_eq!(bytes.len(), 189);
    let token = atenea_one_relay_core::RelayToken::parse(&bytes).unwrap();
    token
        .verify(&[signing_key([90; 32]).verifying_key().to_bytes()], now)
        .unwrap();
    assert_eq!(token.relay_id, [relay; 16]);
    assert_eq!(token.network_id, [4; 16]);
    assert_eq!(token.src_device, [src; 16]);
    assert_eq!(token.dst_device, [dst; 16]);
    assert_eq!(
        token.src_identity_pub,
        signing_key([src; 32]).verifying_key().to_bytes()
    );
    assert_eq!(token.not_before, now);
    assert_eq!(token.not_after, now + 300);
    token
}

#[tokio::test]
async fn relay_two_and_four_audiences_inverse_events_and_grant_limits() {
    let key = RelayKey::new();
    for count in [2, 4] {
        let config = key.config_with_relays(count);
        let endpoints = serde_json::to_value(&config.relays).unwrap();
        let l = Lab::new(config);
        assert_eq!(l.announce(3, &[4]).await.0, StatusCode::OK);
        assert_eq!(l.announce(4, &[3]).await.0, StatusCode::OK);
        assert_eq!(
            l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
            StatusCode::OK
        );
        let (status, response) = l.request("POST", "/v1/relay", peer(4), 3).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["ttl_secs"], 300);
        assert!(response.get("token").is_none());
        assert_eq!(response.as_object().unwrap().len(), 2);
        assert_eq!(
            response["relays"].as_array().unwrap().len(),
            usize::from(count)
        );
        let events = l
            .request("GET", "/v1/events?wait=0", Value::Null, 4)
            .await
            .1;
        assert_eq!(events["events"][0]["kind"], "connect");
        let event = &events["events"][1];
        assert_eq!(event["kind"], "relay");
        assert_eq!(event["peer"], hex::encode([3; 16]));
        assert_eq!(event["seq"], 2);
        assert_eq!(event["ttl_secs"], 300);
        assert!(event.get("token").is_none());
        assert!(event.get("candidates").is_none());
        assert_eq!(
            event["relays"].as_array().unwrap().len(),
            usize::from(count)
        );
        let mut token_ids = std::collections::HashSet::new();
        for (index, relay) in (1..=count).enumerate() {
            let grant = &response["relays"][index];
            let inverse_grant = &event["relays"][index];
            for (name, value) in endpoints[index].as_object().unwrap() {
                assert_eq!(&grant[name], value);
                assert_eq!(&inverse_grant[name], value);
            }
            let token = checked_token(grant, relay, 3, 4, 1000);
            let inverse = checked_token(inverse_grant, relay, 4, 3, 1000);
            assert!(token_ids.insert(token.token_id));
            assert!(token_ids.insert(inverse.token_id));
        }
        assert_eq!(
            l.request("POST", "/v1/relay", peer(3), 4).await.0,
            StatusCode::TOO_MANY_REQUESTS
        );
        l.advance(5);
        let (status, second) = l.request("POST", "/v1/relay", peer(3), 4).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            second["relays"].as_array().unwrap().len(),
            usize::from(count)
        );
        let second_events = l
            .request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .1;
        assert_eq!(second_events["events"].as_array().unwrap().len(), 1);
        let inverse = &second_events["events"][0];
        assert_eq!(inverse["peer"], hex::encode([4; 16]));
        assert_eq!(
            inverse["relays"].as_array().unwrap().len(),
            usize::from(count)
        );
        for (index, relay) in (1..=count).enumerate() {
            let token = checked_token(&second["relays"][index], relay, 4, 3, 1005);
            let reverse = checked_token(&inverse["relays"][index], relay, 3, 4, 1005);
            assert!(token_ids.insert(token.token_id));
            assert!(token_ids.insert(reverse.token_id));
        }
        assert_eq!(token_ids.len(), 4 * usize::from(count));
        l.advance(5);
        assert_eq!(
            l.request("POST", "/v1/relay", peer(4), 3).await.0,
            StatusCode::TOO_MANY_REQUESTS
        );
        l.advance(50);
        assert_eq!(l.announce(3, &[4]).await.0, StatusCode::OK);
        assert_eq!(l.announce(4, &[3]).await.0, StatusCode::OK);
        assert_eq!(
            l.request("POST", "/v1/relay", peer(4), 3).await.0,
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn relay_authorization_matches_rendezvous_and_missing_configuration() {
    let key = RelayKey::new();
    let l = Lab::new(key.config());
    l.announce(3, &[4, 5, 6]).await;
    l.announce(4, &[]).await;
    l.announce(5, &[3]).await;
    l.request(
        "POST",
        "/v1/announce",
        announcement(6, &[3], 1, 9, 1200, "192.0.2.1:1"),
        6,
    )
    .await;
    for id in [4, 6, 7] {
        assert_eq!(
            l.request("POST", "/v1/relay", peer(id), 3).await,
            l.request("POST", "/v1/rendezvous", peer(id), 3).await
        );
    }
    assert_eq!(
        l.request("POST", "/v1/relay", peer(3), 4).await,
        l.request("POST", "/v1/rendezvous", peer(3), 4).await
    );
    assert_eq!(
        l.request("POST", "/v1/relay", peer(3), 8).await,
        l.request("POST", "/v1/rendezvous", peer(3), 8).await
    );
    assert_eq!(
        l.raw(
            "POST",
            "/v1/relay",
            serde_json::to_vec(&peer(5)).unwrap(),
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        l.request("POST", "/v1/relay", peer(5), 3).await.0,
        StatusCode::OK
    );
    for config in [
        Config::default(),
        Config {
            relays: key.config().relays,
            ..Config::default()
        },
        Config {
            relay_signing_key_file: Some(key.0.clone()),
            ..Config::default()
        },
    ] {
        let l = Lab::new(config);
        l.announce(3, &[4]).await;
        l.announce(4, &[3]).await;
        let response = l.request("POST", "/v1/relay", peer(4), 3).await;
        assert_eq!(
            response,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error":{"code":"relay_unavailable","message":"relay_unavailable"}})
            )
        );
        assert_eq!(
            l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn relay_device_limit_and_shared_bounded_expiring_queue() {
    let key = RelayKey::new();
    let mut config = key.config_with_relays(4);
    config.rendezvous_per_minute = 100;
    let l = Lab::new(config);
    let peers: Vec<u8> = (4..=14).collect();
    l.announce(3, &peers).await;
    for id in &peers {
        l.announce(*id, &[3]).await;
    }
    for id in 4..14 {
        assert_eq!(
            l.request("POST", "/v1/relay", peer(id), 3).await.0,
            StatusCode::OK
        );
    }
    assert_eq!(
        l.request("POST", "/v1/relay", peer(14), 3).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    let l = Lab::new(Config {
        rendezvous_per_minute: 100,
        ..key.config()
    });
    l.announce(3, &[4]).await;
    l.announce(4, &[3]).await;
    for _ in 0..16 {
        assert_eq!(
            l.request("POST", "/v1/rendezvous", peer(4), 3).await.0,
            StatusCode::OK
        );
        l.advance(1);
    }
    assert_eq!(
        l.request("POST", "/v1/relay", peer(4), 3).await.0,
        StatusCode::OK
    );
    let events = l
        .request("GET", "/v1/events?wait=0", Value::Null, 4)
        .await
        .1;
    assert_eq!(events["events"].as_array().unwrap().len(), 16);
    assert_eq!(events["events"][0]["seq"], 2);
    assert_eq!(events["events"][15]["kind"], "relay");
    l.advance(5);
    assert_eq!(
        l.request("POST", "/v1/relay", peer(3), 4).await.0,
        StatusCode::OK
    );
    l.advance(30);
    assert_eq!(
        l.request("GET", "/v1/events?wait=0", Value::Null, 3)
            .await
            .1,
        json!({"events":[]})
    );
}

#[test]
fn relay_config_validation_key_permissions_and_print_command() {
    use std::os::unix::fs::PermissionsExt;
    let key = RelayKey::new();
    let mut config = key.config();
    config.anchors = vec![hex::encode(signing_key([1; 32]).verifying_key().to_bytes())];
    assert!(config.validate().is_ok());
    for mut relays in [
        json!([{"name":"empty"}]),
        json!([{"name":"bad","udp":"host"}]),
        json!([{"name":"bad","udp":"host:0"}]),
        json!([{"name":"bad","udp":"host:65536"}]),
        json!([{"name":"bad","tls":"host:443"}]),
        json!([{"name":"bad","udp":":443"}]),
        json!([{"name":"","udp":"host:443"}]),
        json!([{"name":"  ","udp":"host:443"}]),
    ] {
        relays[0]["relay_id"] = json!(hex::encode([1; 16]));
        config.relays = serde_json::from_value(relays).unwrap();
        assert!(Coordinator::new(config.clone()).is_err());
    }
    let valid = json!({"relay_id":hex::encode([1; 16]),"name":"lab","udp":"host:443"});
    let mut missing_id = valid.clone();
    missing_id.as_object_mut().unwrap().remove("relay_id");
    assert!(serde_json::from_value::<atenea_one_coordinator::config::Relay>(missing_id).is_err());
    for id in [
        "",
        "1",
        "111111111111111111111111111111111",
        "11111111111111111111111111111111111",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "gggggggggggggggggggggggggggggggg",
        "00000000000000000000000000000000",
    ] {
        let mut relay = valid.clone();
        relay["relay_id"] = json!(id);
        assert!(
            serde_json::from_value::<Vec<atenea_one_coordinator::config::Relay>>(json!([relay]))
                .is_err()
        );
    }
    for duplicate_id in [true, false] {
        config = key.config();
        config.anchors = vec![hex::encode(signing_key([1; 32]).verifying_key().to_bytes())];
        if duplicate_id {
            config.relays[1].relay_id = config.relays[0].relay_id;
        } else {
            config.relays[1].name = config.relays[0].name.clone();
        }
        assert!(Coordinator::new(config.clone()).is_err());
    }
    config = key.config_with_relays(4);
    config.anchors = vec![hex::encode(signing_key([1; 32]).verifying_key().to_bytes())];
    assert!(Coordinator::new(config.clone()).is_ok());
    config.relays.push(
        serde_json::from_value(json!({
            "relay_id":hex::encode([5; 16]),"name":"fifth","udp":"host:443"
        }))
        .unwrap(),
    );
    assert!(Coordinator::new(config.clone()).is_err());
    config = key.config();
    config.relay_token_ttl_secs = 601;
    assert!(config.validate().is_err());
    config.relay_token_ttl_secs = 0;
    assert!(config.validate().is_err());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_atenea-one-coordinator"))
        .arg("--print-relay-key")
        .env_remove("ATENEA_ONE_COORD_CONFIG")
        .env("ATENEA_ONE_COORD_RELAY_SIGNING_KEY_FILE", &key.0)
        .env(
            "ATENEA_ONE_COORD_RELAYS",
            r#"[{"relay_id":"11111111111111111111111111111111","name":"lab","udp":"relay.example:443"}]"#,
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        hex::encode(signing_key([90; 32]).verifying_key().to_bytes())
    );
    for invalid in [
        r#"[{"relay_id":"11111111111111111111111111111111","name":"lab","udp":"host"}]"#,
        r#"[{"name":"lab","udp":"host:443"}]"#,
        r#"[{"relay_id":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","name":"lab","udp":"host:443"}]"#,
        "not json",
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_atenea-one-coordinator"))
            .env_remove("ATENEA_ONE_COORD_CONFIG")
            .env(
                "ATENEA_ONE_COORD_ANCHORS",
                format!(
                    "[\"{}\"]",
                    hex::encode(signing_key([1; 32]).verifying_key().to_bytes())
                ),
            )
            .env("ATENEA_ONE_COORD_RELAYS", invalid)
            .output()
            .unwrap();
        assert!(!output.status.success());
    }
    for mode in [0o400, 0o600] {
        std::fs::set_permissions(&key.0, std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(config.relay_signing_key().unwrap().is_some());
    }
    for mode in [0o440, 0o640, 0o644, 0o604, 0o700] {
        std::fs::set_permissions(&key.0, std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(config.relay_signing_key().is_err());
    }
    std::fs::set_permissions(&key.0, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&key.0, "abcd").unwrap();
    assert!(config.relay_signing_key().is_err());
}

/// Servidor HTTP: una respuesta por conexión; devuelve las peticiones recibidas.
fn serve_anchors(replies: Vec<(u16, String)>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in replies {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            seen.push(String::from_utf8_lossy(&buf[..n]).into_owned());
            write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        seen
    });
    (port, h)
}

fn anchors_lab(port: u16, secret: &str) -> (Lab, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir =
        std::env::temp_dir().join(format!("atenea-one-anchors-{port}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("secret");
    std::fs::write(&file, secret).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let config = Config {
        anchors_source: Some(atenea_one_coordinator::config::AnchorsSource {
            url: format!("http://127.0.0.1:{port}/internal/v1/root-anchors"),
            secret_file: file,
            interval_secs: 60,
        }),
        ..Config::default()
    };
    (Lab::new(config), dir)
}

fn root_hex(seed: u8) -> String {
    hex::encode(signing_key([seed; 32]).verifying_key().to_bytes())
}

/// Respuesta del control plane: cada raíz con su red (las de estas pruebas, en la red 9).
fn anchors(roots: &[&str]) -> String {
    let list: Vec<Value> = roots
        .iter()
        .map(|root| json!({"network_id":hex::encode([9u8; 16]),"root_anchor":root}))
        .collect();
    json!({ "anchors": list }).to_string()
}

async fn announce_with_root(l: &Lab, root: u8) -> StatusCode {
    // El anuncio tiene límite de tasa por dispositivo: se avanza el reloj entre llamadas.
    l.now.fetch_add(5, Ordering::SeqCst);
    l.request(
        "POST",
        "/v1/announce",
        announcement(6, &[], root, 9, 1200, "192.0.2.1:1"),
        6,
    )
    .await
    .0
}

#[tokio::test]
async fn anchors_source_accepts_new_network_without_restart_and_sends_secret() {
    let secret = "s3creto-de-prueba-0123456789";
    let (port, server) = serve_anchors(vec![(200, anchors(&[&root_hex(5)]))]);
    let (l, dir) = anchors_lab(port, secret);
    assert_eq!(announce_with_root(&l, 5).await, StatusCode::FORBIDDEN);
    assert_eq!(l.state.refresh_anchors(), Ok(1));
    assert_eq!(announce_with_root(&l, 5).await, StatusCode::OK);
    // La estática sigue valiendo y una raíz no listada sigue rechazada.
    assert_eq!(announce_with_root(&l, 1).await, StatusCode::OK);
    assert_eq!(announce_with_root(&l, 7).await, StatusCode::FORBIDDEN);
    let req = server.join().unwrap().remove(0);
    assert!(req.starts_with("GET /internal/v1/root-anchors "), "{req}");
    assert!(
        req.to_lowercase()
            .contains(&format!("authorization: bearer {secret}")),
        "{req}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn anchors_source_failures_keep_last_good_list() {
    let (port, server) = serve_anchors(vec![
        (200, anchors(&[&root_hex(5)])),
        (500, String::new()),
        (401, "{}".into()),
        (200, "no es json".into()),
        // Una sola ancla inválida invalida la respuesta entera, aunque la otra sea buena.
        (200, anchors(&[&root_hex(8), "zz"])),
        (200, anchors(&[&hex::encode([0u8; 32])])),
        (200, json!({"anchors":[], "extra":1}).to_string()),
        // El formato anterior (raíces sin red) y una red ilegible tampoco se aceptan.
        (200, json!({"anchors":[root_hex(8)]}).to_string()),
        (
            200,
            json!({"anchors":[{"network_id":"zz","root_anchor":root_hex(8)}]}).to_string(),
        ),
    ]);
    let (l, dir) = anchors_lab(port, "s3creto-de-prueba-0123456789");
    assert_eq!(l.state.refresh_anchors(), Ok(1));
    for _ in 0..8 {
        assert!(l.state.refresh_anchors().is_err());
        assert_eq!(announce_with_root(&l, 5).await, StatusCode::OK);
        assert_eq!(announce_with_root(&l, 8).await, StatusCode::FORBIDDEN);
    }
    server.join().unwrap();
    // Con el servidor caído tampoco se pierde nada.
    assert!(l.state.refresh_anchors().is_err());
    assert_eq!(announce_with_root(&l, 5).await, StatusCode::OK);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn anchors_source_drops_networks_no_longer_listed_but_never_static() {
    let (port, server) = serve_anchors(vec![(200, anchors(&[&root_hex(5)])), (200, anchors(&[]))]);
    let (l, dir) = anchors_lab(port, "s3creto-de-prueba-0123456789");
    l.state.refresh_anchors().unwrap();
    l.state.refresh_anchors().unwrap();
    server.join().unwrap();
    assert_eq!(announce_with_root(&l, 5).await, StatusCode::FORBIDDEN);
    assert_eq!(announce_with_root(&l, 1).await, StatusCode::OK);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_remote_root_is_only_valid_for_its_own_network() {
    let (port, server) = serve_anchors(vec![(200, anchors(&[&root_hex(5)]))]);
    let (l, dir) = anchors_lab(port, "s3creto-de-prueba-0123456789");
    l.state.refresh_anchors().unwrap();
    server.join().unwrap();
    assert_eq!(announce_with_root(&l, 5).await, StatusCode::OK);
    // La misma raíz, registrada para la red 9, firma una configuración de la red 4: rechazada.
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(7, &[], 5, 4, 1200, "192.0.2.1:1"),
            7,
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn another_network_cannot_replace_a_live_presence() {
    let (port, server) = serve_anchors(vec![(200, anchors(&[&root_hex(5)]))]);
    let (l, dir) = anchors_lab(port, "s3creto-de-prueba-0123456789");
    l.state.refresh_anchors().unwrap();
    server.join().unwrap();
    assert_eq!(l.announce(3, &[4]).await.0, StatusCode::OK);
    assert_eq!(l.announce(4, &[3]).await.0, StatusCode::OK);
    // Con su propia raíz y su propia red, otro inquilino anuncia el `device_id` 3.
    l.advance(30);
    assert_eq!(
        l.request(
            "POST",
            "/v1/announce",
            announcement(3, &[], 5, 9, 1200, "198.51.100.66:6"),
            3,
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    // La presencia y la cuota de anuncio del dispositivo real siguen intactas.
    assert_eq!(
        l.request("POST", "/v1/rendezvous", peer(3), 4).await.1["candidates"],
        json!(["192.0.2.1:443"])
    );
    assert_eq!(l.announce(3, &[4]).await.0, StatusCode::OK);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn anchors_source_config_is_validated_and_off_by_default() {
    use std::os::unix::fs::PermissionsExt;
    assert!(Config::default().anchors_source.is_none());
    let (l, dir) = anchors_lab(1, "s3creto-de-prueba-0123456789");
    drop(l);
    let file = dir.join("secret");
    let check = |url: &str, interval: u64, file: &std::path::Path| {
        Config {
            anchors: vec![root_hex(1)],
            anchors_source: Some(atenea_one_coordinator::config::AnchorsSource {
                url: url.into(),
                secret_file: file.to_path_buf(),
                interval_secs: interval,
            }),
            ..Config::default()
        }
        .validate()
        .map(|_| ())
    };
    let ok = "http://127.0.0.1:9/internal/v1/root-anchors";
    assert!(check(ok, 60, &file).is_ok());
    assert!(check("https://x/y", 60, &file).is_err());
    assert!(check("ftp://x", 60, &file).is_err());
    assert!(check(ok, 4, &file).is_err());
    assert!(check(ok, 3601, &file).is_err());
    assert!(check(ok, 60, &dir.join("no-existe")).is_err());
    for mode in [0o644, 0o640, 0o700] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        assert!(check(ok, 60, &file).is_err(), "{mode:o}");
    }
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&file, "corto").unwrap();
    assert!(check(ok, 60, &file).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
