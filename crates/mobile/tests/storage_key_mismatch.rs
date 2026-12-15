// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Una red ya cifrada recibe otra clave de almacenamiento (el elemento del Keychain o el envoltorio del Keystore se
//! perdió y la capa nativa creó uno nuevo). Proceso propio: la clave es una por proceso.
#![cfg(unix)]
#![allow(clippy::unwrap_used)] // prueba de integración: un fallo de preparación debe abortar la prueba

use atenea_one_crypto::vault;
use atenea_one_mobile::{MobileError, install_storage_key};
use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::path::PathBuf;

const ID: &str = "08080808-0808-0808-0808-080808080808";
const OLD: [u8; 32] = [5; 32];

/// El formato de `vault::seal` (`ATV1` ‖ nonce ‖ texto ‖ etiqueta) con una clave que no está instalada.
fn sealed_with(key: &[u8; 32], name: &str, plain: &[u8]) -> Vec<u8> {
    let nonce = [9u8; 24];
    let mut body = plain.to_vec();
    let tag = XChaCha20Poly1305::new(key.into())
        .encrypt_inout_detached(
            &XNonce::from(nonce),
            name.as_bytes(),
            body.as_mut_slice().into(),
        )
        .unwrap();
    [b"ATV1".as_slice(), &nonce, &body, tag.as_slice()].concat()
}

#[test]
fn otra_clave_no_se_instala_sobre_redes_ya_cifradas() {
    let root = PathBuf::from(format!("/tmp/atenea-one-skm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let net = root.join(ID.replace('-', ""));
    std::fs::create_dir_all(&net).unwrap();
    std::fs::write(
        net.join("network.json"),
        format!(
            r#"{{"network_id":"{ID}","name":"casa","server":"s.example.test","url":"https://s.example.test","root_anchor_fingerprint":"aa","device_id":"bb","device_fingerprint":"cc","interface":"atenea0","listen_port":51821,"created":1,"join_status":"aprobada"}}"#
        ),
    )
    .unwrap();
    for name in ["noise.key", "identity.key", "state.bin", "config.bin"] {
        std::fs::write(net.join(name), sealed_with(&OLD, name, name.as_bytes())).unwrap();
    }
    std::fs::write(net.join(".sealed"), b"").unwrap();
    let root_text = root.to_string_lossy().into_owned();

    let error = install_storage_key(root_text.clone(), vec![6; 32]).unwrap_err();
    let MobileError::Operation { reason } = error else {
        panic!("{error:?}")
    };
    assert!(reason.contains("no abre"), "{reason}");
    assert!(
        !vault::installed(),
        "la clave equivocada no debe quedar instalada"
    );

    // Un fichero dañado no convierte en «equivocada» la clave que abre los demás.
    std::fs::write(net.join("state.bin"), b"ATV1 roto").unwrap();
    install_storage_key(root_text, OLD.to_vec()).unwrap();
    assert_eq!(
        vault::open(
            "identity.key",
            std::fs::read(net.join("identity.key")).unwrap()
        )
        .unwrap(),
        b"identity.key"
    );
    std::fs::remove_dir_all(root).unwrap();
}
