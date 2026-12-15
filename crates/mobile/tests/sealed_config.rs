// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Proceso propio: la clave de almacenamiento se instala una vez para todo el motor.
#![cfg(unix)]

use atenea_one_crypto::{StaticKeypair, hex, vault};
use atenea_one_identity::{IssuerCert, inspect_config, issue_config, signing_key};
use atenea_one_mobile::{MobileConfig, StatusSnapshot, TunChannels, start};
use axum::{Json, Router, routing::post};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[tokio::test]
async fn startup_applies_and_announces_a_sealed_signed_config()
-> Result<(), Box<dyn std::error::Error>> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (tx, mut announcements) = tokio::sync::mpsc::unbounded_channel();
    let app = Router::new().route(
        "/v1/announce",
        post(move |Json(body): Json<serde_json::Value>| async move {
            let _ = tx.send(body["config"].clone());
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await });

    let root = signing_key([1; 32]);
    let anchor = root.verifying_key().to_bytes();
    let issuer = signing_key([2; 32]);
    let (_, mut cfg) = inspect_config(
        include_bytes!("../../../tests/fixtures/identity/valid_config.bin"),
        &[anchor],
        1000,
    )?;
    // Renovar el vector firmado para el reloj del motor y la clave local de Noise.
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    cfg.not_before = now - 60;
    cfg.not_after = now + 600;
    cfg.noise_pubkey = StaticKeypair::from_private(&[6; 32]).public;
    let cert = IssuerCert::issue(
        &root,
        cfg.network_id,
        cfg.issuer_serial,
        now - 120,
        now + 1200,
        issuer.verifying_key().to_bytes(),
        None,
    )?;
    let signed = issue_config(&issuer, &cert, &cfg)?;
    let dir = std::env::temp_dir().join(format!("am-sealed-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    vault::install(&[9; 32])?;
    for (name, bytes) in [
        ("noise.key", "06".repeat(32).as_bytes()),
        ("identity.key", "03".repeat(32).as_bytes()),
        ("config.bin", signed.as_slice()),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, vault::seal(name, bytes))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let session = start(
        MobileConfig {
            state_dir: dir.to_string_lossy().into_owned(),
            config_toml: format!(
                "listen = '127.0.0.1:0'\nnetwork_id = '{}'\ndevice_id = '{}'\ntrust_anchor = '{}'\n\
                 [coordinator]\nurl = 'http://{addr}'\nrelay = 'off'\n\
                 stun = ['127.0.0.1:3478', '127.0.0.1:3479']\n",
                hex::encode(&cfg.network_id),
                hex::encode(&cfg.device_id),
                hex::encode(&anchor),
            ),
        },
        TunChannels::new(),
    )?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.status() == StatusSnapshot::Starting && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(session.status(), StatusSnapshot::Running);
    assert_eq!(session.network_state().addrs, ["10.0.0.1/24"]);
    let wait = Duration::from_secs(8);
    let first = tokio::time::timeout(wait, announcements.recv()).await?;
    assert_eq!(first, Some(STANDARD.encode(&signed).into()));

    // El lease anterior sigue activo: un fichero manipulado no debe llegar al coordinador.
    let path = dir.join("config.bin");
    let mut damaged = vault::seal("config.bin", &signed);
    damaged.pop();
    std::fs::write(&path, damaged)?;
    assert!(
        tokio::time::timeout(Duration::from_secs(4), announcements.recv())
            .await
            .is_err()
    );

    cfg.config_version += 1;
    let renewed = issue_config(&issuer, &cert, &cfg)?;
    std::fs::write(path, vault::seal("config.bin", &renewed))?;
    let next = tokio::time::timeout(wait, announcements.recv()).await?;
    assert_eq!(next, Some(STANDARD.encode(renewed).into()));
    session.stop()?;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
