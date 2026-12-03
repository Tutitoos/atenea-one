// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Ficheros privados del dispositivo: claves y bundle.
use atenea_crypto::{StaticKeypair, hex};
use atenea_identity::{DeviceBundle, SigningKey, generate_seed, signing_key};
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Escribe un fichero nuevo con permisos 0600; no sobrescribe.
#[cfg(unix)]
pub fn write_secret(path: &Path, content: &str) -> Result<(), String> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(f, "{content}").map_err(|e| e.to_string())
}

#[cfg(windows)]
pub fn write_secret(path: &Path, content: &str) -> Result<(), String> {
    let mut file =
        atenea_windows::create_private(path).map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(file, "{content}")
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())
}

#[cfg(not(any(unix, windows)))]
pub fn write_secret(_path: &Path, _content: &str) -> Result<(), String> {
    Err("custodia de claves no soportada: backend de permisos privados pendiente".into())
}

/// Fichero nuevo con los permisos por defecto; no sobrescribe.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

#[cfg(unix)]
pub fn read_seed(path: &Path) -> Result<SigningKey, String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{}: permisos demasiado abiertos (se exige 0600)",
            path.display()
        ));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(signing_key(hex::decode::<32>(&text).ok_or_else(|| {
        format!("{}: se esperan 64 dígitos hex", path.display())
    })?))
}

#[cfg(windows)]
pub fn read_seed(path: &Path) -> Result<SigningKey, String> {
    let text =
        atenea_windows::read_private(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = std::str::from_utf8(&text).map_err(|e| e.to_string())?;
    Ok(signing_key(hex::decode::<32>(text).ok_or_else(|| {
        format!("{}: se esperan 64 dígitos hex", path.display())
    })?))
}

#[cfg(not(any(unix, windows)))]
pub fn read_seed(_path: &Path) -> Result<SigningKey, String> {
    Err("lectura de claves no soportada: backend de permisos privados pendiente".into())
}

/// Claves nuevas del dispositivo en `dir`; devuelve (device_id, clave pública Noise, huella).
pub fn device_create(dir: &Path) -> Result<([u8; 16], [u8; 32], String), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let noise = StaticKeypair::generate();
    let seed = zeroize::Zeroizing::new(generate_seed());
    let identity = signing_key(*seed);
    let mut device_id = [0u8; 16];
    device_id.copy_from_slice(&generate_seed()[..16]);
    let bundle = DeviceBundle::create(device_id, noise.public, &identity);
    write_secret(
        &dir.join("noise.key"),
        &zeroize::Zeroizing::new(hex::encode(noise.private_bytes())),
    )?;
    write_secret(
        &dir.join("identity.key"),
        &zeroize::Zeroizing::new(hex::encode(&*seed)),
    )?;
    write_new(&dir.join("bundle.bin"), &bundle.encode())?;
    Ok((device_id, noise.public, bundle.fingerprint()))
}
