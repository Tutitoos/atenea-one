// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Proceso propio: la clave de almacenamiento se instala una vez para todo el motor.
#![cfg(unix)]

use atenea_crypto::{StaticKeypair, hex, vault};
use atenea_identity::{IssuerCert, inspect_config, issue_config, signing_key};
use atenea_mobile::{MobileConfig, StatusSnapshot, TunChannels, start};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[test]
fn startup_applies_a_sealed_signed_config() -> Result<(), Box<dyn std::error::Error>> {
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
        ("noise.key", "06".repeat(32).into_bytes()),
        ("identity.key", "03".repeat(32).into_bytes()),
        ("config.bin", signed),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, vault::seal(name, &bytes))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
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
        TunChannels::new(),
    )?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.status() == StatusSnapshot::Starting && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(session.status(), StatusSnapshot::Running);
    let state = session.network_state();
    session.stop()?;
    std::fs::remove_dir_all(dir)?;
    assert_eq!(state.addrs, ["10.0.0.1/24"]);
    Ok(())
}
