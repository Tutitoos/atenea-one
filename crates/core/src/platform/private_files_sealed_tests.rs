// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Ficheros privados con clave de almacenamiento (ADR-037). La clave es una por proceso y, una vez instalada,
//! los ficheros sin cifrar dejan de aceptarse: el cuerpo corre en un proceso hijo (este mismo binario, solo este
//! test) para no romper a los demás tests, que escriben y leen en claro.
use super::private_files::PrivateFiles;

const CHILD: &str = "ATENEA_ONE_SEALED_TEST_CHILD";

#[test]
fn with_a_storage_key_files_are_sealed_and_plaintext_is_rejected() {
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "platform::private_files_sealed_tests::with_a_storage_key_files_are_sealed_and_plaintext_is_rejected",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        // Si el filtro no encontrara el test, el hijo saldría bien sin ejecutarlo.
        assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
        return;
    }

    // Proceso hijo: aquí sí se instala la clave.
    atenea_one_crypto::vault::install(&[9; 32]).unwrap();
    let suffix = atenea_one_crypto::hex::encode(&atenea_one_identity::generate_seed()[..16]);
    let dir = std::env::temp_dir().join(format!("atenea-one-sealed-{suffix}"));
    std::fs::create_dir(&dir).unwrap();

    PrivateFiles::replace_state(&dir, b"estado secreto").unwrap();
    let raw = std::fs::read(dir.join("state.bin")).unwrap();
    assert!(atenea_one_crypto::vault::is_sealed(&raw));
    assert!(!raw.windows(6).any(|w| w == b"estado"));
    assert_eq!(
        PrivateFiles::read(&dir.join("state.bin")).unwrap(),
        b"estado secreto"
    );
    // La configuración firmada se reemplaza por la misma vía.
    PrivateFiles::replace(&dir.join("config.bin"), b"AOCFtest").unwrap();
    assert!(atenea_one_crypto::vault::is_sealed(
        &std::fs::read(dir.join("config.bin")).unwrap()
    ));
    assert_eq!(
        PrivateFiles::read(&dir.join("config.bin")).unwrap(),
        b"AOCFtest"
    );
    // El mismo texto copiado a otro nombre no se abre: el nombre va en el cifrado.
    std::fs::copy(dir.join("state.bin"), dir.join("noise.key")).unwrap();
    assert!(PrivateFiles::read_secret(&dir.join("noise.key")).is_err());
    // Un fichero en claro (sustituido a mano, o que la migración no cifró) no se lee como si fuera bueno.
    let plain = dir.join("config.bin");
    std::fs::remove_file(&plain).unwrap();
    PrivateFiles::create_new(&plain).unwrap();
    std::fs::write(&plain, b"AOCFmanipulado").unwrap();
    let error = PrivateFiles::read(&plain).unwrap_err();
    assert!(error.to_string().contains("sin cifrar"), "{error}");
    std::fs::remove_dir_all(dir).unwrap();
}
