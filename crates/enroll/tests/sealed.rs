// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::print_stderr)] // soporte de pruebas
//! Cifrado en reposo de las claves del dispositivo (ADR-037). Proceso propio: la clave de almacenamiento
//! es una por proceso y no debe afectar a los demás tests de la librería.
#![cfg(unix)]

use atenea_crypto::vault;
use atenea_enroll::{device_create, read_seed, seal_existing, write_secret};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("atenea-sealed-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn claves_cifradas_con_la_clave_del_sistema_y_migracion_de_las_que_estaban_en_claro() {
    // Antes de instalar la clave: como en escritorio, texto hex con 0600.
    let old = scratch("antes");
    device_create(&old).unwrap();
    let plain = std::fs::read(old.join("identity.key")).unwrap();
    assert!(!vault::is_sealed(&plain));
    let before = read_seed(&old.join("identity.key"))
        .unwrap()
        .verifying_key();
    assert!(
        seal_existing(&old.join("identity.key")).is_ok(),
        "sin clave no hace nada"
    );
    assert_eq!(std::fs::read(old.join("identity.key")).unwrap(), plain);

    vault::install(&[5; 32]).unwrap();
    // Las claves nuevas nacen cifradas, con 0600, y siguen siendo legibles por la API normal.
    let new = scratch("despues");
    device_create(&new).unwrap();
    for name in ["noise.key", "identity.key"] {
        let raw = std::fs::read(new.join(name)).unwrap();
        assert!(vault::is_sealed(&raw), "{name} debería estar cifrado");
        assert_eq!(
            std::fs::metadata(new.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    // Lo que leen otros como texto (la configuración que mezcla `start`, la CA del relay) NO se cifra:
    // solo las claves, que lee el propio núcleo.
    write_secret(&new.join("config.toml"), "interface = \"atenea0\"").unwrap();
    assert_eq!(
        std::fs::read_to_string(new.join("config.toml")).unwrap(),
        "interface = \"atenea0\"\n"
    );
    read_seed(&new.join("identity.key")).unwrap();
    // La clave de identidad no se confunde con la de Noise aunque se copie encima.
    std::fs::copy(new.join("noise.key"), new.join("copia.key")).unwrap();
    assert!(read_seed(&new.join("copia.key")).is_err());

    // Las de antes se leen igual y se cifran in situ, una sola vez, sin cambiar de identidad.
    assert_eq!(
        read_seed(&old.join("identity.key"))
            .unwrap()
            .verifying_key(),
        before
    );
    for name in ["noise.key", "identity.key"] {
        seal_existing(&old.join(name)).unwrap();
        let raw = std::fs::read(old.join(name)).unwrap();
        assert!(vault::is_sealed(&raw));
        seal_existing(&old.join(name)).unwrap();
        assert_eq!(
            std::fs::read(old.join(name)).unwrap(),
            raw,
            "no se vuelve a cifrar lo cifrado"
        );
        assert_eq!(
            std::fs::metadata(old.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    assert_eq!(
        read_seed(&old.join("identity.key"))
            .unwrap()
            .verifying_key(),
        before
    );
    assert!(seal_existing(&old.join("no-existe.key")).is_ok());
    // No queda ningún temporal de la migración.
    assert!(
        std::fs::read_dir(&old).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".seal"))
    );

    // Una clave distinta en el mismo proceso se rechaza.
    assert_eq!(vault::install(&[6; 32]), Err(vault::VaultError::Conflict));
    assert!(vault::install(&[5; 32]).is_ok());
    // Un fichero cifrado manipulado no se lee como si fuera otra cosa.
    let mut raw = std::fs::read(new.join("identity.key")).unwrap();
    *raw.last_mut().unwrap() ^= 1;
    let bad = new.join("identity.key.mala");
    write_secret(&bad, "x").unwrap();
    std::fs::write(&bad, raw).unwrap();
    assert!(read_seed(&bad).is_err());

    std::fs::remove_dir_all(old).unwrap();
    std::fs::remove_dir_all(new).unwrap();
}
