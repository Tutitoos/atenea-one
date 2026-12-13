// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! ADR-042: en la versión de transición el comando `atenea` es la misma CLI que `atenea-one`: misma salida estándar y
//! mismo código de salida; solo el alias avisa por la salida de error.
use std::process::Command;

#[test]
fn el_alias_atenea_se_comporta_igual_y_avisa() {
    let dir = std::env::temp_dir().join(format!("atenea-one-cli-alias-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = std::env::consts::EXE_SUFFIX;
    let alias = dir.join(format!("atenea{exe}"));
    // Una copia, como la que instala Windows; en Linux y macOS es un enlace con el mismo nombre de proceso.
    std::fs::copy(env!("CARGO_BIN_EXE_atenea-one"), &alias).unwrap();
    let run = |program: &std::path::Path, args: &[&str]| {
        Command::new(program).args(args).output().unwrap()
    };
    let new = std::path::Path::new(env!("CARGO_BIN_EXE_atenea-one"));
    let missing = dir.join("no-existe.sock");
    let missing = missing.to_str().unwrap();
    for args in [&["--version"][..], &["status", "--socket", missing][..]] {
        let (a, b) = (run(new, args), run(&alias, args));
        assert_eq!(a.stdout, b.stdout, "{args:?}");
        assert_eq!(a.status.code(), b.status.code(), "{args:?}");
        assert!(
            !String::from_utf8_lossy(&a.stderr).contains("obsoleto"),
            "{args:?}"
        );
        assert!(
            String::from_utf8_lossy(&b.stderr).contains("`atenea` está obsoleto"),
            "{args:?}"
        );
    }
    assert!(
        String::from_utf8_lossy(&run(&alias, &["--version"]).stdout).starts_with("atenea-one ")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
