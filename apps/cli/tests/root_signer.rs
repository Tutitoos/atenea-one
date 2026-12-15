// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! ADR-043: emisión de certificados de emisor con la raíz en un firmante externo.
//! Necesita el ejemplo `test_signer`: `cargo test -p atenea-one-cli` lo construye (con `--test` suelto, no).
#![cfg(unix)]
use atenea_one_identity::IssuerCert;
use std::io::Result;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Lab {
    dir: PathBuf,
    root_public: String,
    root_seed: PathBuf,
    issuer_pub: String,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn cli(args: &[&str]) -> Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_atenea-one"))
        .args(args)
        .output()
}

/// Un directorio con la raíz (semilla y clave pública) y un envoltorio por modo del firmante de prueba.
fn lab(name: &str) -> Result<Lab> {
    let dir = std::env::temp_dir().join(format!(
        "atenea-one-root-signer-{name}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    let root_seed = dir.join("root.key");
    let init = cli(&["root-init", "--out", &s(&root_seed)])?;
    assert!(init.status.success());
    let root_public = String::from_utf8_lossy(&init.stdout).trim().to_string();
    let pub_file = dir.join("root.pub");
    assert!(
        cli(&["root-public", "--hex", &root_public, "--out", &s(&pub_file)])?
            .status
            .success()
    );
    let exe = std::env::current_exe()?;
    let example = exe
        .parent()
        .and_then(Path::parent)
        .map(|d| d.join("examples").join("test_signer"))
        .filter(|p| p.exists())
        .ok_or_else(|| {
            std::io::Error::other("falta el ejemplo test_signer: cargo test -p atenea-one-cli")
        })?;
    for mode in ["ok", "other", "short", "long", "fail", "hang"] {
        let wrapper = dir.join(format!("firmante-{mode}"));
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nexec '{}' '{}' {mode}\n",
                example.display(),
                root_seed.display()
            ),
        )?;
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))?;
    }
    // Una clave pública de emisor válida: con una inválida la CLI fallaría antes de llamar al firmante.
    let issuer_pub =
        String::from_utf8_lossy(&cli(&["root-init", "--out", &s(&dir.join("emisor.key"))])?.stdout)
            .trim()
            .to_string();
    Ok(Lab {
        dir,
        root_public,
        root_seed,
        issuer_pub,
    })
}

const NETWORK: &str = "000102030405060708090a0b0c0d0e0f";

fn issuer_cert(lab: &Lab, mode: &str, out: &Path, extra: &[&str]) -> Result<Output> {
    let signer = lab.dir.join(format!("firmante-{mode}"));
    let public = lab.dir.join("root.pub");
    let (public, signer, out) = (s(&public), s(&signer), s(out));
    let mut args = vec![
        "issuer-cert",
        "--root-public",
        &public,
        "--root-signer",
        &signer,
        "--issuer-pub",
        &lab.issuer_pub,
        "--network-id",
        NETWORK,
        "--serial",
        "1",
        "--valid-days",
        "30",
        "--out",
        &out,
    ];
    args.extend_from_slice(extra);
    cli(&args)
}

#[test]
fn firmante_correcto_emite_un_certificado_que_verifica_con_la_raiz() -> Result<()> {
    let lab = lab("ok")?;
    let out = lab.dir.join("issuer.cert");
    let signer = lab.dir.join("firmante-ok");
    let r = cli(&[
        "issuer-cert",
        "--root-public",
        &s(&lab.dir.join("root.pub")),
        "--root-signer",
        &s(&signer),
        "--issuer-pub",
        &lab.issuer_pub,
        "--network-id",
        NETWORK,
        "--serial",
        "1",
        "--valid-days",
        "30",
        "--out",
        &s(&out),
    ])?;
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let cert = IssuerCert::parse(&std::fs::read(&out)?)
        .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
    let root: [u8; 32] = atenea_one_crypto::hex::decode::<32>(&lab.root_public)
        .ok_or_else(|| std::io::Error::other("hex"))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    assert!(cert.verify(&root, cert.network_id, now).is_ok());

    // issuer-init con el mismo firmante escribe clave y certificado.
    let dir = lab.dir.join("emisor");
    let r = cli(&[
        "issuer-init",
        "--root-public",
        &s(&lab.dir.join("root.pub")),
        "--root-signer",
        &s(&signer),
        "--network-id",
        NETWORK,
        "--serial",
        "1",
        "--out-dir",
        &s(&dir),
    ])?;
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(dir.join("issuer.key").exists() && dir.join("issuer.cert").exists());
    Ok(())
}

#[test]
fn un_firmante_defectuoso_no_deja_ningun_fichero() -> Result<()> {
    let lab = lab("mal")?;
    for (mode, extra) in [
        ("other", vec![]),
        ("short", vec![]),
        ("long", vec![]),
        ("fail", vec![]),
        ("hang", vec!["--root-signer-timeout", "1"]),
    ] {
        let out = lab.dir.join(format!("{mode}.cert"));
        let r = issuer_cert(&lab, mode, &out, &extra)?;
        assert!(!r.status.success(), "{mode} debería fallar");
        assert!(!out.exists(), "{mode} dejó un certificado");
        let dir = lab.dir.join(format!("emisor-{mode}"));
        let init = cli(&[
            "issuer-init",
            "--root-public",
            &s(&lab.dir.join("root.pub")),
            "--root-signer",
            &s(&lab.dir.join(format!("firmante-{mode}"))),
            "--network-id",
            NETWORK,
            "--serial",
            "1",
            "--out-dir",
            &s(&dir),
            "--root-signer-timeout",
            "1",
        ])?;
        assert!(
            !init.status.success(),
            "issuer-init con {mode} debería fallar"
        );
        assert!(!dir.exists(), "issuer-init con {mode} dejó ficheros");
    }
    Ok(())
}

#[test]
fn semilla_y_firmante_a_la_vez_se_rechazan() -> Result<()> {
    let lab = lab("excluyentes")?;
    let out = lab.dir.join("x.cert");
    let r = issuer_cert(&lab, "ok", &out, &["--root", &s(&lab.root_seed)])?;
    assert!(!r.status.success());
    assert!(!out.exists());
    Ok(())
}
