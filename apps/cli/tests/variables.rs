// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! ADR-042, versión de retirada: la CLI lee solo `ATENEA_ONE_NETWORKS_DIR`. Una `ATENEA_NETWORKS_DIR` sin ella se
//! ignora con aviso. Windows no usa la variable (sus redes viven en `%ProgramData%`).
#![cfg(unix)]
use std::path::Path;
use std::process::{Command, Output};

fn list(vars: &[(&str, &Path)]) -> std::io::Result<Output> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atenea-one"));
    cmd.args(["network", "list", "--json"])
        .env_remove("ATENEA_ONE_NETWORKS_DIR")
        .env_remove("ATENEA_NETWORKS_DIR");
    for (name, value) in vars {
        cmd.env(name, value);
    }
    cmd.output()
}

#[test]
fn directorio_de_redes_solo_por_variable_nueva() {
    let dir = std::env::temp_dir().join(format!("atenea-one-cli-variables-{}", std::process::id()));
    let empty = dir.join("vacio");
    std::fs::create_dir_all(&empty).unwrap();
    // Un fichero como raíz hace fallar la lista: delata si la variable antigua se usó.
    let file = dir.join("fichero");
    std::fs::write(&file, "").unwrap();

    let sin_nada = list(&[]).unwrap();
    let old = list(&[("ATENEA_NETWORKS_DIR", &file)]).unwrap();
    assert_eq!(old.status.success(), sin_nada.status.success());
    assert_eq!(old.stdout, sin_nada.stdout);
    assert!(String::from_utf8_lossy(&old.stderr).contains(
        "ATENEA_NETWORKS_DIR se ignora desde la versión de retirada: usa ATENEA_ONE_NETWORKS_DIR"
    ));
    assert!(!String::from_utf8_lossy(&sin_nada.stderr).contains("se ignora"));

    let both = list(&[
        ("ATENEA_ONE_NETWORKS_DIR", &empty),
        ("ATENEA_NETWORKS_DIR", &file),
    ])
    .unwrap();
    assert!(
        both.status.success(),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&both.stdout).trim(), "[]");
    assert!(!String::from_utf8_lossy(&both.stderr).contains("se ignora"));

    std::fs::remove_dir_all(&dir).unwrap();
}
