// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Proceso propio: el motor es único por proceso y aquí arranca con una configuración firmada en claro.
#![cfg(unix)]

use atenea_one_crypto::{StaticKeypair, hex};
use atenea_one_identity::{IssuerCert, inspect_config, issue_config, signing_key};
use atenea_one_mobile::{MobileConfig, StatusSnapshot, TunChannels, start};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn wait(what: &str, mut ok: impl FnMut() -> bool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok() {
        if Instant::now() >= deadline {
            return Err(format!("tiempo agotado esperando: {what}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Lo que la app pregunta tras ver `Failed`: si la red estaba conectada, un único aviso de pérdida.
#[test]
fn a_failed_engine_reports_the_lost_connection_once() -> Result<(), Box<dyn std::error::Error>> {
    let root = signing_key([1; 32]);
    let anchor = root.verifying_key().to_bytes();
    let issuer = signing_key([2; 32]);
    let (_, mut cfg) = inspect_config(
        include_bytes!("../../../tests/fixtures/identity/valid_config.bin"),
        &[anchor],
        1000,
    )?;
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
    let dir = std::env::temp_dir().join(format!("am-notices-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    for (name, bytes) in [
        ("noise.key", "06".repeat(32).into_bytes()),
        ("identity.key", "03".repeat(32).into_bytes()),
        ("config.bin", issue_config(&issuer, &cert, &cfg)?),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, bytes)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let tun = TunChannels::new();
    let session = start(
        MobileConfig {
            state_dir: dir.to_string_lossy().into_owned(),
            config_toml: format!(
                "listen = '127.0.0.1:0'\nnetwork_id = '{}'\ndevice_id = '{}'\ntrust_anchor = '{}'\n",
                hex::encode(&cfg.network_id),
                hex::encode(&cfg.device_id),
                hex::encode(&anchor),
            ),
        },
        tun.clone(),
    )?;
    let result = (|| {
        wait("configuración aplicada", || {
            !session.network_state().addrs.is_empty()
        })?;
        // Primera muestra: toma la referencia (conectada) sin avisar.
        if !session.notices().is_empty() {
            return Err("la primera muestra no debe avisar".to_string());
        }
        tun.end_input();
        wait("Failed", || {
            matches!(session.status(), StatusSnapshot::Failed { .. })
        })?;
        let lost = session.notices();
        if lost != ["La red ha perdido la conexión"] {
            return Err(format!("aviso tras la caída: {lost:?}"));
        }
        let again = session.notices();
        if !again.is_empty() {
            return Err(format!("aviso repetido: {again:?}"));
        }
        Ok(())
    })();
    let _ = session.stop();
    std::fs::remove_dir_all(dir)?;
    Ok(result?)
}
