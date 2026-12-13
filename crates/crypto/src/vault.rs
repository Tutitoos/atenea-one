// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Cifrado en reposo de los ficheros privados de los móviles (ADR-035 §5, ADR-037).
//!
//! La clave de 32 bytes no vive en el núcleo: la custodia el Android Keystore o el Keychain de iOS y la
//! capa nativa la entrega una vez por proceso con [`install`]. Sin clave instalada (escritorio) nada
//! cambia: los ficheros siguen siendo los de siempre con permisos 0600.
//!
//! Formato: `ATV1` ‖ nonce (24) ‖ texto cifrado ‖ etiqueta (16), XChaCha20-Poly1305. El nombre del
//! fichero va como dato asociado, de modo que no se puede copiar `identity.key` sobre `noise.key`.
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{AeadInOut, KeyInit},
};
use std::sync::OnceLock;
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"ATV1";
const NONCE: usize = 24;
const TAG: usize = 16;

static KEY: OnceLock<Zeroizing<[u8; 32]>> = OnceLock::new();

#[derive(Debug, PartialEq, Eq)]
pub enum VaultError {
    /// Clave que no mide 32 bytes.
    BadKey,
    /// Ya hay otra clave instalada en este proceso.
    Conflict,
    /// El fichero está cifrado y no hay clave instalada.
    Locked,
    /// Fichero cifrado manipulado, truncado o con otra clave.
    Corrupt,
    /// Hay clave instalada y el fichero no lleva la marca: o lo escribió otro, o la migración no lo cifró.
    Plaintext,
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::BadKey => "la clave de almacenamiento debe medir 32 bytes",
            Self::Conflict => "ya hay otra clave de almacenamiento instalada",
            Self::Locked => "fichero cifrado y sin clave de almacenamiento",
            Self::Corrupt => "fichero cifrado ilegible: manipulado o de otra instalación",
            Self::Plaintext => {
                "fichero sin cifrar con la clave de almacenamiento instalada: no se acepta"
            }
        })
    }
}

impl std::error::Error for VaultError {}

/// Instala la clave de este proceso. Repetirla con la misma clave es inocuo; con otra, error.
pub fn install(key: &[u8]) -> Result<(), VaultError> {
    let key: Zeroizing<[u8; 32]> = Zeroizing::new(key.try_into().map_err(|_| VaultError::BadKey)?);
    let stored = KEY.get_or_init(|| key.clone());
    if **stored == *key {
        Ok(())
    } else {
        Err(VaultError::Conflict)
    }
}

/// ¿Abre `key` el fichero cifrado `blob` llamado `aad`? Para comprobar una clave antes de instalarla: instalada, ya no
/// se puede cambiar en este proceso.
pub fn opens_with(key: &[u8], aad: &str, blob: &[u8]) -> Result<bool, VaultError> {
    let key: Zeroizing<[u8; 32]> = Zeroizing::new(key.try_into().map_err(|_| VaultError::BadKey)?);
    Ok(is_sealed(blob) && open_with(&key, aad, blob).is_ok())
}

/// ¿Hay clave instalada? Los móviles lo exigen antes de tocar claves privadas.
pub fn installed() -> bool {
    KEY.get().is_some()
}

/// ¿Empieza por la marca de un fichero cifrado?
pub fn is_sealed(blob: &[u8]) -> bool {
    blob.starts_with(MAGIC)
}

/// Cifra `plain` con la clave instalada; sin clave devuelve `plain` tal cual (escritorio).
pub fn seal(aad: &str, plain: &[u8]) -> Vec<u8> {
    let Some(key) = KEY.get() else {
        return plain.to_vec();
    };
    seal_with(key, aad, plain)
}

fn seal_with(key: &[u8; 32], aad: &str, plain: &[u8]) -> Vec<u8> {
    let nonce = crate::random_bytes::<NONCE>();
    let mut body = Zeroizing::new(plain.to_vec());
    let tag = XChaCha20Poly1305::new(key.into())
        .encrypt_inout_detached(
            &XNonce::from(nonce),
            aad.as_bytes(),
            body.as_mut_slice().into(),
        )
        .expect("el cifrado en memoria no falla");
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE + body.len() + TAG);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    out.extend_from_slice(&tag);
    out
}

/// Abre un fichero leído de disco. Sin clave instalada (escritorio) un fichero sin marca se devuelve igual.
/// Con clave instalada la marca es obligatoria: [`install`] ya cifró los ficheros de antes (ADR-037), así que
/// uno en claro es una sustitución y aceptarlo dejaría que quien escriba en la carpeta cambie las claves.
pub fn open(aad: &str, blob: Vec<u8>) -> Result<Vec<u8>, VaultError> {
    open_in(KEY.get().map(|k| &**k), aad, blob)
}

fn open_in(key: Option<&[u8; 32]>, aad: &str, blob: Vec<u8>) -> Result<Vec<u8>, VaultError> {
    match (is_sealed(&blob), key) {
        (false, None) => Ok(blob),
        (false, Some(_)) => Err(VaultError::Plaintext),
        (true, None) => Err(VaultError::Locked),
        (true, Some(key)) => {
            open_with(key, aad, &blob).map(|mut plain| std::mem::take(&mut *plain))
        }
    }
}

fn open_with(key: &[u8; 32], aad: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let rest = &blob[MAGIC.len()..];
    if rest.len() < NONCE + TAG {
        return Err(VaultError::Corrupt);
    }
    let (nonce, rest) = rest.split_at(NONCE);
    let (text, tag) = rest.split_at(rest.len() - TAG);
    let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| VaultError::Corrupt)?;
    let tag = chacha20poly1305::Tag::try_from(tag).map_err(|_| VaultError::Corrupt)?;
    let mut plain = Zeroizing::new(text.to_vec());
    XChaCha20Poly1305::new(key.into())
        .decrypt_inout_detached(
            &XNonce::from(nonce),
            aad.as_bytes(),
            plain.as_mut_slice().into(),
            &tag,
        )
        .map_err(|_| VaultError::Corrupt)?;
    Ok(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_A: [u8; 32] = [7; 32];

    #[test]
    fn una_clave_se_comprueba_sin_instalarla() {
        let blob = seal_with(&KEY_A, "identity.key", b"semilla");
        assert_eq!(opens_with(&KEY_A, "identity.key", &blob), Ok(true));
        assert_eq!(opens_with(&[8; 32], "identity.key", &blob), Ok(false));
        assert_eq!(opens_with(&KEY_A, "noise.key", &blob), Ok(false));
        assert_eq!(opens_with(&KEY_A, "identity.key", b"en claro"), Ok(false));
        assert_eq!(
            opens_with(&[1; 31], "identity.key", &blob),
            Err(VaultError::BadKey)
        );
        assert!(!installed());
    }

    #[test]
    fn un_fichero_cifrado_se_abre_solo_con_su_clave_y_su_nombre() {
        let blob = seal_with(&KEY_A, "identity.key", b"semilla secreta");
        assert!(is_sealed(&blob));
        assert!(!blob.windows(7).any(|w| w == b"semilla"));
        assert_eq!(
            &**open_with(&KEY_A, "identity.key", &blob).unwrap(),
            b"semilla secreta"
        );
        // Otra clave, otro nombre o un bit cambiado: se rechaza, no se devuelve basura.
        let corrupt = |key: &[u8; 32], name: &str, blob: &[u8]| open_with(key, name, blob).err();
        assert_eq!(
            corrupt(&[8; 32], "identity.key", &blob),
            Some(VaultError::Corrupt)
        );
        assert_eq!(
            corrupt(&KEY_A, "noise.key", &blob),
            Some(VaultError::Corrupt)
        );
        let mut tampered = blob.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(
            corrupt(&KEY_A, "identity.key", &tampered),
            Some(VaultError::Corrupt)
        );
        // Truncado: también.
        assert_eq!(
            corrupt(&KEY_A, "identity.key", &blob[..20]),
            Some(VaultError::Corrupt)
        );
        assert_eq!(
            corrupt(&KEY_A, "identity.key", MAGIC),
            Some(VaultError::Corrupt)
        );
    }

    #[test]
    fn dos_cifrados_del_mismo_texto_no_coinciden() {
        assert_ne!(seal_with(&KEY_A, "a", b"x"), seal_with(&KEY_A, "a", b"x"));
    }

    #[test]
    fn sin_clave_el_fichero_sin_marca_se_devuelve_igual() {
        assert_eq!(
            open_in(None, "noise.key", b"00ff".to_vec()).unwrap(),
            b"00ff"
        );
        assert!(!is_sealed(b""));
    }

    #[test]
    fn con_clave_un_fichero_sin_marca_se_rechaza_aunque_sea_vacio_o_se_parezca_a_uno_valido() {
        for blob in [&b"00ff"[..], b"", b"ATV", b"atv1 con otra capitalizacion"] {
            assert_eq!(
                open_in(Some(&KEY_A), "noise.key", blob.to_vec()),
                Err(VaultError::Plaintext)
            );
        }
    }

    #[test]
    fn con_clave_se_abre_lo_cifrado_y_sin_ella_queda_bloqueado() {
        let blob = seal_with(&KEY_A, "noise.key", b"00ff");
        assert_eq!(
            open_in(Some(&KEY_A), "noise.key", blob.clone()).unwrap(),
            b"00ff"
        );
        assert_eq!(open_in(None, "noise.key", blob), Err(VaultError::Locked));
    }

    #[test]
    fn la_clave_debe_medir_32_bytes() {
        assert_eq!(install(&[1; 31]), Err(VaultError::BadKey));
        assert_eq!(install(&[]), Err(VaultError::BadKey));
    }
}
