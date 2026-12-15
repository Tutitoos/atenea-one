// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Proceso propio: el motor es único por proceso y aquí arranca con una configuración firmada en claro.
#![cfg(unix)]

use atenea_one_crypto::{StaticKeypair, hex};
use atenea_one_identity::{IssuerCert, Prefix, inspect_config, issue_config, signing_key};
use atenea_one_mobile::{MobileConfig, Session, StatusSnapshot, TunChannels, start};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ROUTE: &str = "192.168.50.0/24";

fn wait_routes(
    session: &Session,
    what: &str,
    ok: impl Fn(&[String]) -> bool,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let routes = session.network_state().routes;
        if ok(&routes) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!("{what}: rutas {routes:?}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_local_lan_change_reevaluates_routes_without_a_new_config()
-> Result<(), Box<dyn std::error::Error>> {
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
    let peer = cfg.peers.first_mut().ok_or("el vector no tiene pares")?;
    peer.routes = vec![Prefix {
        addr: "192.168.50.0".parse()?,
        len: 24,
    }];
    let cert = IssuerCert::issue(
        &root,
        cfg.network_id,
        cfg.issuer_serial,
        now - 120,
        now + 1200,
        issuer.verifying_key().to_bytes(),
        None,
    )?;
    let dir = std::env::temp_dir().join(format!("am-lan-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let signed = issue_config(&issuer, &cert, &cfg)?;
    for (name, bytes) in [
        ("noise.key", "06".repeat(32).into_bytes()),
        ("identity.key", "03".repeat(32).into_bytes()),
        ("config.bin", signed),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, bytes)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let session: Arc<Session> = start(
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
    let result = (|| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while session.status() == StatusSnapshot::Starting && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if session.status() != StatusSnapshot::Running {
            return Err(format!("estado {:?}", session.status()));
        }
        let present = |r: &[String]| r.iter().any(|r| r == ROUTE);
        wait_routes(&session, "ruta instalada", present)?;
        // Mismo fichero firmado: solo cambia la LAN del teléfono.
        session
            .set_local_prefixes(vec![ROUTE.into()])
            .map_err(|e| e.to_string())?;
        wait_routes(&session, "la LAN solapada retira la ruta", |r| !present(r))?;
        session
            .set_local_prefixes(Vec::new())
            .map_err(|e| e.to_string())?;
        wait_routes(&session, "sin la LAN vuelve la ruta", present)
    })();
    session.stop()?;
    std::fs::remove_dir_all(dir)?;
    Ok(result?)
}
