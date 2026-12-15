// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::print_stderr, clippy::expect_used)] // soporte de pruebas
//! Solo para `tests/root_signer.rs`: firmante externo de la raíz (ADR-043) con la semilla en un fichero.
//! Uso: `test_signer <semilla> <modo>`. Lee de stdin los bytes a firmar y escribe la firma en bruto en stdout.
//! Modos: `ok` firma bien; `other` firma con otra clave; `short` devuelve 63 bytes; `long` devuelve 65;
//! `fail` sale con error; `hang` no responde.
use atenea_one_enroll::read_seed;
use ed25519_dalek::{Signer, SigningKey};
use std::io::{Read, Write};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [seed, mode] = args.as_slice() else {
        eprintln!("uso: test_signer <semilla> <modo>");
        std::process::exit(2);
    };
    let mut input = Vec::new();
    std::io::stdin()
        .read_to_end(&mut input)
        .expect("stdin legible");
    let key = match mode.as_str() {
        "other" => SigningKey::from_bytes(&[7; 32]),
        _ => read_seed(Path::new(seed)).expect("semilla legible"),
    };
    let signature = key.sign(&input).to_bytes();
    let out: &[u8] = match mode.as_str() {
        "short" => &signature[..63],
        "long" => &[&signature[..], &[0]].concat(),
        "fail" => {
            eprintln!("el token no responde");
            std::process::exit(3);
        }
        "hang" => loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        },
        _ => &signature,
    };
    std::io::stdout().write_all(out).expect("stdout escribible");
}
