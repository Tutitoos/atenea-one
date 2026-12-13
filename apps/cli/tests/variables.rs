// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! ADR-042: la CLI lee `ATENEA_ONE_NETWORKS_DIR` y, si falta, `ATENEA_NETWORKS_DIR` con aviso. Windows no usa la
//! variable (sus redes viven en `%ProgramData%`).
#![cfg(unix)]
use std::path::Path;
use std::process::Command;

#[test]
fn directorio_de_redes_por_variable_nueva_o_antigua() {
    let list = |vars: &[(&str, &Path)]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_atenea-one"));
        cmd.args(["network", "list", "--json"])
            .env_remove("ATENEA_ONE_NETWORKS_DIR")
            .env_remove("ATENEA_NETWORKS_DIR");
        for (name, value) in vars {
            cmd.env(name, value);
        }
        cmd.output().unwrap()
    };
    let dir = std::env::temp_dir().join(format!("atenea-one-cli-variables-{}", std::process::id()));
    let empty = dir.join("vacio");
    std::fs::create_dir_all(&empty).unwrap();
    // Un fichero como raíz hace fallar la lista: delata qué variable se usó.
    let file = dir.join("fichero");
    std::fs::write(&file, "").unwrap();

    let old = list(&[("ATENEA_NETWORKS_DIR", &file)]);
    assert!(!old.status.success(), "la antigua sola no se usó");
    assert!(String::from_utf8_lossy(&old.stderr).contains("ATENEA_NETWORKS_DIR está obsoleta"));

    let both = list(&[
        ("ATENEA_ONE_NETWORKS_DIR", &empty),
        ("ATENEA_NETWORKS_DIR", &file),
    ]);
    assert!(
        both.status.success(),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&both.stdout).trim(), "[]");
    assert!(!String::from_utf8_lossy(&both.stderr).contains("obsoleta"));

    std::fs::remove_dir_all(&dir).unwrap();
}
