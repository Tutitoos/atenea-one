// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Ciclo de vida de la sesión con el motor real y un TUN por canales. Solo Unix: el IPC es un socket local.
#![cfg(unix)]
#![allow(clippy::unwrap_used)] // prueba de integración: un fallo de preparación debe abortar la prueba

use atenea_one_mobile::{MobileConfig, MobileError, StatusSnapshot, TunChannels, start};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// El motor es único por proceso: las pruebas no pueden solaparse.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Directorio de estado temporal que se borra al terminar la prueba.
struct Dir(PathBuf);

impl std::ops::Deref for Dir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn state_dir(tag: &str) -> Dir {
    let dir = std::env::temp_dir().join(format!("am-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("crear el directorio de estado");
    for (name, seed) in [("noise.key", "11"), ("identity.key", "22")] {
        let path = dir.join(name);
        std::fs::write(&path, seed.repeat(32)).expect("escribir la clave de prueba");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .expect("fijar permisos 0600");
    }
    Dir(dir)
}

#[test]
fn advertise_routes_is_rejected_on_the_mobile_backend() {
    let _s = serial();
    let dir = state_dir("routes");
    let mut cfg = config(&dir);
    cfg.config_toml
        .push_str("advertise_routes = [\"192.168.50.0/24\"]\n");
    let session = start(cfg, TunChannels::new()).unwrap();
    wait_for("Failed", || {
        matches!(session.status(), StatusSnapshot::Failed { .. })
    });
    let StatusSnapshot::Failed { reason } = session.status() else {
        unreachable!()
    };
    assert!(reason.contains("móvil"), "{reason}");
}

fn config(dir: &Path) -> MobileConfig {
    MobileConfig {
        state_dir: dir.to_string_lossy().into_owned(),
        config_toml: r#"
listen = "127.0.0.1:0"
network_id = "00112233445566778899aabbccddeeff"
device_id = "ffeeddccbbaa99887766554433221100"
# Punto base de Ed25519: una clave pública válida cualquiera (el estado persistido la valida al recargar).
trust_anchor = "5866666666666666666666666666666666666666666666666666666666666666"
"#
        .into(),
    }
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok() {
        assert!(
            Instant::now() < deadline,
            "tiempo agotado esperando: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn stop_without_start_is_a_noop_error() {
    let _s = serial();
    let dir = state_dir("stop");
    let session = start(config(&dir), TunChannels::new()).unwrap();
    wait_for("Running", || session.status() == StatusSnapshot::Running);
    session.stop().unwrap();
    // Una segunda parada no debe colgarse ni repetir efectos.
    assert!(matches!(session.stop(), Err(MobileError::NotRunning)));
}

#[test]
fn second_start_is_rejected_and_a_new_one_works_after_stop() {
    let _s = serial();
    let dir = state_dir("twice");
    let first = start(config(&dir), TunChannels::new()).unwrap();
    wait_for("Running", || first.status() == StatusSnapshot::Running);
    assert!(matches!(
        start(config(&dir), TunChannels::new()),
        Err(MobileError::AlreadyRunning)
    ));
    first.stop().unwrap();
    assert_eq!(first.status(), StatusSnapshot::Stopped);
    let second = start(config(&dir), TunChannels::new()).unwrap();
    wait_for("Running", || second.status() == StatusSnapshot::Running);
    second.stop().unwrap();
}

#[test]
fn state_dir_too_long_for_unix_socket_is_reported() {
    let _s = serial();
    let long = format!("/tmp/{}", "d".repeat(120));
    let cfg = MobileConfig {
        state_dir: long.clone(),
        config_toml: String::new(),
    };
    assert!(matches!(
        start(cfg, TunChannels::new()),
        Err(MobileError::StateDirTooLong)
    ));
    assert!(!std::path::Path::new(&long).exists());
}

/// El límite real: con 91 bytes cabe el socket temporal `/.<8 hex>/s` y arranca; con 92 se rechaza.
#[test]
fn state_dir_at_the_socket_path_limit_starts() {
    let _s = serial();
    let base = std::env::temp_dir().join(format!("am-{}-", std::process::id()));
    let pad = 91 - base.as_os_str().len();
    let dir = state_dir(&"x".repeat(pad));
    assert_eq!(dir.as_os_str().len(), 91);
    let session = start(config(&dir), TunChannels::new()).unwrap();
    wait_for("Running", || session.status() == StatusSnapshot::Running);
    session.stop().unwrap();

    let over = state_dir(&"y".repeat(pad + 1));
    assert!(matches!(
        start(config(&over), TunChannels::new()),
        Err(MobileError::StateDirTooLong)
    ));
}

#[test]
fn status_goes_failed_when_tun_closes() {
    let _s = serial();
    let dir = state_dir("closed");
    let tun = TunChannels::new();
    let session = start(config(&dir), tun.clone()).unwrap();
    wait_for("Running", || session.status() == StatusSnapshot::Running);
    tun.end_input();
    wait_for("Failed", || {
        matches!(session.status(), StatusSnapshot::Failed { .. })
    });
    // Tras un fallo, el derecho a arrancar queda libre.
    let again = start(config(&dir), TunChannels::new()).unwrap();
    wait_for("Running", || again.status() == StatusSnapshot::Running);
    again.stop().unwrap();
}

#[test]
fn invalid_config_is_reported_at_once() {
    let _s = serial();
    let dir = state_dir("bad");
    let cfg = MobileConfig {
        state_dir: dir.to_string_lossy().into_owned(),
        config_toml: "listen = \"no-es-una-direccion\"\n".into(),
    };
    assert!(matches!(
        start(cfg, TunChannels::new()),
        Err(MobileError::InvalidConfig { .. })
    ));
    // El error no deja la sesión ocupada.
    let ok = start(config(&dir), TunChannels::new()).unwrap();
    wait_for("Running", || ok.status() == StatusSnapshot::Running);
    ok.stop().unwrap();
}

#[test]
fn a_used_tun_channels_cannot_start_another_session() {
    let _s = serial();
    let dir = state_dir("reuse");
    let tun = TunChannels::new();
    let first = start(config(&dir), tun.clone()).unwrap();
    wait_for("Running", || first.status() == StatusSnapshot::Running);
    first.stop().unwrap();
    assert!(matches!(
        start(config(&dir), tun),
        Err(MobileError::InvalidConfig { .. })
    ));
}

#[test]
fn next_outbound_ends_when_the_session_stops() {
    let _s = serial();
    let dir = state_dir("outbound");
    let tun = TunChannels::new();
    let session = start(config(&dir), tun.clone()).unwrap();
    wait_for("Running", || session.status() == StatusSnapshot::Running);
    let reader = std::thread::spawn(move || tun.next_outbound());
    std::thread::sleep(Duration::from_millis(100));
    session.stop().unwrap();
    assert_eq!(reader.join().unwrap(), None);
}
