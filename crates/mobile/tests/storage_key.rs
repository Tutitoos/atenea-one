// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! La capa nativa entrega la clave de almacenamiento (ADR-037): las claves y el estado de las redes ya
//! unidas se cifran in situ y lo demás de la carpeta no se toca. Proceso propio: la clave es una por proceso.
#![cfg(unix)]
#![allow(clippy::unwrap_used)] // prueba de integración: un fallo de preparación debe abortar la prueba

use atenea_one_crypto::vault;
use atenea_one_mobile::{MobileError, install_storage_key};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const ID: &str = "07070707-0707-0707-0707-070707070707";

#[test]
fn las_claves_de_las_redes_ya_unidas_se_cifran_una_sola_vez() {
    // Raíz corta: la carpeta de la red usa los 32 dígitos del identificador (`dir_name_len`).
    let root = PathBuf::from(format!("/tmp/atenea-one-sk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let net = root.join(ID.replace('-', ""));
    std::fs::create_dir_all(&net).unwrap();
    let meta = format!(
        r#"{{"network_id":"{ID}","name":"casa","server":"s.example.test","url":"https://s.example.test","root_anchor_fingerprint":"aa","device_id":"bb","device_fingerprint":"cc","interface":"atenea0","listen_port":51821,"created":1,"join_status":"aprobada"}}"#
    );
    std::fs::write(net.join("network.json"), &meta).unwrap();
    std::fs::write(net.join("config.toml"), b"interface = \"atenea0\"\n").unwrap();
    let secrets = ["noise.key", "identity.key", "state.bin", "config.bin"];
    for name in secrets {
        std::fs::write(net.join(name), format!("contenido de {name}\n")).unwrap();
        std::fs::set_permissions(net.join(name), std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    assert!(matches!(
        install_storage_key(root.to_string_lossy().into_owned(), vec![1; 31]),
        Err(MobileError::Operation { .. })
    ));
    assert!(!vault::installed());

    install_storage_key(root.to_string_lossy().into_owned(), vec![3; 32]).unwrap();
    let mut sealed = Vec::new();
    for name in secrets {
        let raw = std::fs::read(net.join(name)).unwrap();
        assert!(vault::is_sealed(&raw), "{name} debería estar cifrado");
        assert_eq!(
            vault::open(name, raw.clone()).unwrap(),
            format!("contenido de {name}\n").as_bytes()
        );
        assert_eq!(
            std::fs::metadata(net.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        sealed.push(raw);
    }
    // Lo que no es secreto ni se toca ni se cifra.
    assert_eq!(
        std::fs::read(net.join("network.json")).unwrap(),
        meta.as_bytes()
    );
    assert_eq!(
        std::fs::read(net.join("config.toml")).unwrap(),
        b"interface = \"atenea0\"\n"
    );

    // Repetirlo (cada arranque de la app) no vuelve a cifrar nada ni deja temporales.
    install_storage_key(root.to_string_lossy().into_owned(), vec![3; 32]).unwrap();
    for (name, before) in secrets.iter().zip(&sealed) {
        assert_eq!(&std::fs::read(net.join(name)).unwrap(), before);
    }
    // Los cuatro ficheros, network.json, config.toml y la marca de migración.
    assert_eq!(std::fs::read_dir(&net).unwrap().count(), 7);
    // Otra clave en el mismo proceso se rechaza y no toca nada.
    assert!(matches!(
        install_storage_key(root.to_string_lossy().into_owned(), vec![4; 32]),
        Err(MobileError::Operation { .. })
    ));
    // Con la marca puesta, un fichero en claro no se cifra «por si acaso»: se rechaza, y el motor tampoco lo lee.
    std::fs::write(net.join("identity.key"), b"plantada\n").unwrap();
    let error = install_storage_key(root.to_string_lossy().into_owned(), vec![3; 32]).unwrap_err();
    assert!(format!("{error:?}").contains("sin cifrar"), "{error:?}");
    assert_eq!(
        std::fs::read(net.join("identity.key")).unwrap(),
        b"plantada\n"
    );
    assert!(vault::open("identity.key", b"plantada\n".to_vec()).is_err());
    std::fs::remove_dir_all(root).unwrap();
}
