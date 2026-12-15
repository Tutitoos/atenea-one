// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! ADR-043: `root-public` escribe la clave pública raíz desde la semilla o desde hex.
#![cfg(unix)]
use std::io::Result;
use std::path::Path;
use std::process::{Command, Output};

fn cli(args: &[&str]) -> Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_atenea-one"))
        .args(args)
        .output()
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[test]
fn semilla_y_hex_dan_la_misma_clave() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("atenea-one-root-public-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let seed = dir.join("root.key");
    let init = cli(&["root-init", "--out", &s(&seed)])?;
    assert!(init.status.success());
    let public = String::from_utf8_lossy(&init.stdout).trim().to_string();

    let from_seed = dir.join("desde-semilla.pub");
    let a = cli(&["root-public", "--seed", &s(&seed), "--out", &s(&from_seed)])?;
    let from_hex = dir.join("desde-hex.pub");
    let b = cli(&["root-public", "--hex", &public, "--out", &s(&from_hex)])?;
    assert!(a.status.success() && b.status.success());

    assert_eq!(std::fs::read_to_string(&from_seed)?.trim(), public);
    assert_eq!(std::fs::read(&from_seed)?, std::fs::read(&from_hex)?);
    Ok(())
}

#[test]
fn hex_de_otra_longitud_se_rechaza_sin_fichero() -> Result<()> {
    let dir =
        std::env::temp_dir().join(format!("atenea-one-root-public-len-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    for bad in ["ab".to_string(), "ab".repeat(33)] {
        let out = dir.join(format!("{}.pub", bad.len()));
        assert!(
            !cli(&["root-public", "--hex", &bad, "--out", &s(&out)])?
                .status
                .success()
        );
        assert!(!out.exists());
    }
    Ok(())
}
