// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Ficheros privados del dispositivo: claves y bundle.
use atenea_one_crypto::{StaticKeypair, hex};
use atenea_one_identity::{DeviceBundle, SigningKey, generate_seed, signing_key};
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Escribe un fichero nuevo con permisos 0600; no sobrescribe.
#[cfg(unix)]
pub fn write_secret(path: &Path, content: &str) -> Result<(), String> {
    write_private(path, format!("{content}\n").as_bytes())
}

/// Como `write_secret`, pero con clave de almacenamiento instalada (móviles, `atenea_one_crypto::vault`) el
/// contenido queda cifrado. Solo para lo que lee `read_seed` o el motor (`noise.key`, `identity.key`): el
/// resto (`config.toml`, la CA del relay) lo leen otros como texto plano.
#[cfg(unix)]
pub fn write_sealed(path: &Path, content: &str) -> Result<(), String> {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let body = atenea_one_crypto::vault::seal(
        &name,
        zeroize::Zeroizing::new(format!("{content}\n")).as_bytes(),
    );
    write_private(path, &body)
}

#[cfg(unix)]
fn write_private(path: &Path, body: &[u8]) -> Result<(), String> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(body).map_err(|e| e.to_string())
}

/// Sin el almacén de claves de los móviles (Windows y el resto): igual que `write_secret`.
#[cfg(not(unix))]
pub fn write_sealed(path: &Path, content: &str) -> Result<(), String> {
    write_secret(path, content)
}

/// Cifra un fichero privado escrito antes de que hubiera clave de almacenamiento. No hace nada sin clave,
/// sin fichero o si ya está cifrado; el reemplazo es atómico y 0600.
#[cfg(unix)]
#[expect(
    clippy::disallowed_methods,
    reason = "reimplementa el reemplazo duradero (create_new, sync_all, rename) porque PrivateFiles es pub(crate) (ADR-008)"
)]
pub fn seal_existing(path: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if !atenea_one_crypto::vault::installed() {
        return Ok(());
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => zeroize::Zeroizing::new(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(fail(e)),
    };
    if atenea_one_crypto::vault::is_sealed(&bytes) {
        return Ok(());
    }
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!(".{name}.seal"));
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(fail)?;
    let result = f
        .write_all(&atenea_one_crypto::vault::seal(&name, &bytes))
        .and_then(|()| f.sync_all())
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(fail)
}

#[cfg(not(unix))]
pub fn seal_existing(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn write_secret(path: &Path, content: &str) -> Result<(), String> {
    let mut file =
        atenea_one_windows::create_private(path).map_err(|e| format!("{}: {e}", path.display()))?;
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
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    // Se comprueba el descriptor abierto y se lee de él: así no se puede cambiar el fichero entre ambos pasos.
    let mut file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mode = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{}: permisos demasiado abiertos (se exige 0600)",
            path.display()
        ));
    }
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let bytes = atenea_one_crypto::vault::open(&name, bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let text = zeroize::Zeroizing::new(
        String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?,
    );
    Ok(signing_key(hex::decode::<32>(&text).ok_or_else(|| {
        format!("{}: se esperan 64 dígitos hex", path.display())
    })?))
}

#[cfg(windows)]
pub fn read_seed(path: &Path) -> Result<SigningKey, String> {
    let text =
        atenea_one_windows::read_private(path).map_err(|e| format!("{}: {e}", path.display()))?;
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
    write_sealed(
        &dir.join("noise.key"),
        &zeroize::Zeroizing::new(hex::encode(noise.private_bytes())),
    )?;
    write_sealed(
        &dir.join("identity.key"),
        &zeroize::Zeroizing::new(hex::encode(&*seed)),
    )?;
    write_new(&dir.join("bundle.bin"), &bundle.encode())?;
    Ok((device_id, noise.public, bundle.fingerprint()))
}
