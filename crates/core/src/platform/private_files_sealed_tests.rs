// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Ficheros privados con clave de almacenamiento (ADR-037). La clave es una por proceso: instalarla aquí
//! no rompe a los demás tests de este binario, que escriben y leen por `PrivateFiles` y siguen leyendo lo
//! que ya estaba en claro.
use super::private_files::PrivateFiles;

#[test]
fn with_a_storage_key_files_are_sealed_and_legacy_plaintext_is_still_read() {
    atenea_crypto::vault::install(&[9; 32]).unwrap();
    let suffix = atenea_crypto::hex::encode(&atenea_identity::generate_seed()[..16]);
    let dir = std::env::temp_dir().join(format!("atenea-sealed-{suffix}"));
    std::fs::create_dir(&dir).unwrap();

    PrivateFiles::replace_state(&dir, b"estado secreto").unwrap();
    let raw = std::fs::read(dir.join("state.bin")).unwrap();
    assert!(atenea_crypto::vault::is_sealed(&raw));
    assert!(!raw.windows(6).any(|w| w == b"estado"));
    assert_eq!(
        PrivateFiles::read(&dir.join("state.bin")).unwrap(),
        b"estado secreto"
    );
    // La configuración firmada se reemplaza por la misma vía.
    PrivateFiles::replace(&dir.join("config.bin"), b"AOCFtest").unwrap();
    assert!(atenea_crypto::vault::is_sealed(
        &std::fs::read(dir.join("config.bin")).unwrap()
    ));
    assert_eq!(
        PrivateFiles::read(&dir.join("config.bin")).unwrap(),
        b"AOCFtest"
    );
    // El mismo texto copiado a otro nombre no se abre: el nombre va en el cifrado.
    std::fs::copy(dir.join("state.bin"), dir.join("noise.key")).unwrap();
    assert!(PrivateFiles::read_secret(&dir.join("noise.key")).is_err());
    // Un fichero de antes de instalar la clave sigue leyéndose.
    let old = dir.join("old.key");
    PrivateFiles::create_new(&old).unwrap();
    std::fs::write(&old, b"00ff").unwrap();
    assert_eq!(PrivateFiles::read_secret(&old).unwrap().as_str(), "00ff");
    std::fs::remove_dir_all(dir).unwrap();
}
