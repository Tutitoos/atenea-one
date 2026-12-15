// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Configuración firmada v1/v2/v3: codificación única y verificación sin E/S ni reloj propio.
pub mod api_auth;
mod codec;
mod config;
pub mod join_code;
mod verify;
use blake2::{Blake2s256, Digest};
use codec::Reader;
use ed25519_dalek::{Signature, Signer};
pub use ed25519_dalek::{SigningKey, VerifyingKey};
use std::{
    fmt,
    net::{IpAddr, SocketAddr},
};
pub use verify::{claimed_network, inspect_config, verify_config};

/// Dominio de enrutamiento DNS canónico (ASCII LDH, sin punto final).
pub fn valid_domain(domain: &str) -> bool {
    (1..=253).contains(&domain.len())
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && label
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && label
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

#[cfg(test)]
mod inspect_tests;

pub type NetworkId = [u8; 16];
pub type DeviceId = [u8; 16];
pub type PublicKey = [u8; 32];
/// Límite del cuerpo v1/v2; no cambia con v3.
pub const MAX_BODY_LEN: usize = 131072;
pub const MAX_PEERS: usize = 256;
pub const MAX_RULES: usize = 256;
/// Cuerpo v3 (ADR-031): mismo layout que v2, solo cuando v1/v2 no bastan. 499 vecinos = red de 500 dispositivos.
pub const MAX_V3_PEERS: usize = 499;
pub const MAX_V3_RULES: usize = 1536;
/// Tamaño exacto de un cuerpo v3 con todos los contadores y campos al máximo.
pub const MAX_V3_BODY_LEN: usize = 238_225;
/// Límite de bytes del cuerpo según su primer octeto (la versión).
fn body_limit(version: Option<&u8>) -> usize {
    if version == Some(&3) {
        MAX_V3_BODY_LEN
    } else {
        MAX_BODY_LEN
    }
}
pub const MAX_CONFIG_VALIDITY_SECS: u64 = 3600;
pub const MAX_CERT_VALIDITY_SECS: u64 = 90 * 86400;
pub const CLOCK_TOLERANCE_SECS: u64 = 30;
const CERT_DOMAIN: &[u8] = b"atenea-one/issuer-cert/v1\0";
const CONFIG_DOMAIN: &[u8] = b"atenea-one/config/v1\0";
const BUNDLE_DOMAIN: &[u8] = b"atenea-one/device-bundle/v1\0";

pub fn generate_seed() -> [u8; 32] {
    let mut b = [0; 32];
    getrandom::fill(&mut b).expect("RNG del sistema");
    b
}
pub fn signing_key(seed: [u8; 32]) -> SigningKey {
    SigningKey::from_bytes(&seed)
}
fn hash(b: &[u8]) -> [u8; 32] {
    Blake2s256::digest(b).into()
}
pub fn key_id(public: &PublicKey) -> [u8; 8] {
    let digest = hash(public);
    std::array::from_fn(|i| digest[i])
}
fn message(domain: &[u8], b: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(domain.len() + b.len());
    m.extend_from_slice(domain);
    m.extend_from_slice(b);
    m
}
fn sign(key: &SigningKey, domain: &[u8], b: &[u8]) -> [u8; 64] {
    key.sign(&message(domain, b)).to_bytes()
}
fn check(key: &PublicKey, domain: &[u8], b: &[u8], sig: &[u8; 64]) -> Result<(), Error> {
    VerifyingKey::from_bytes(key)
        .map_err(|_| Error::BadSignature)?
        .verify_strict(&message(domain, b), &Signature::from_bytes(sig))
        .map_err(|_| Error::BadSignature)
}
fn valid_anchor(k: &PublicKey) -> bool {
    *k != [0; 32] && VerifyingKey::from_bytes(k).is_ok_and(|v| !v.is_weak())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Prefix {
    pub addr: IpAddr,
    pub len: u8,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub device_id: DeviceId,
    pub noise_pubkey: PublicKey,
    pub addrs: Vec<IpAddr>,
    pub endpoints: Vec<SocketAddr>,
    pub routes: Vec<Prefix>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Selector {
    Any,
    Device(DeviceId),
    Prefix(Prefix),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Rule {
    pub src: Selector,
    pub dst: Selector,
    pub proto: u8,
    pub port_min: u16,
    pub port_max: u16,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvertisedRoute {
    pub prefix: Prefix,
    pub snat: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DnsConfig {
    pub servers: Vec<IpAddr>,
    pub domains: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceConfig {
    pub network_id: NetworkId,
    pub device_id: DeviceId,
    pub issuer_serial: u64,
    pub config_version: u64,
    pub not_before: u64,
    pub not_after: u64,
    pub noise_pubkey: PublicKey,
    pub identity_pubkey: PublicKey,
    pub mtu: u16,
    pub tunnel_addrs: Vec<IpAddr>,
    pub network_prefixes: Vec<Prefix>,
    pub peers: Vec<Peer>,
    pub rules: Vec<Rule>,
    pub advertised: Vec<AdvertisedRoute>,
    pub dns: DnsConfig,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuerCert {
    pub root_key_id: [u8; 8],
    pub network_id: NetworkId,
    pub issuer_serial: u64,
    pub not_before: u64,
    pub not_after: u64,
    pub issuer_pubkey: PublicKey,
    pub next_anchor: PublicKey,
    pub signature: [u8; 64],
}
impl IssuerCert {
    /// Verifica una delegación para el control plane, sin tolerancia de reloj.
    pub fn verify(&self, root: &PublicKey, network: NetworkId, now: u64) -> Result<(), Error> {
        if !valid_anchor(root)
            || self.root_key_id != key_id(root)
            || self.network_id != network
            || self.not_before > now
            || self.not_after <= now
            || self.not_after <= self.not_before
            || self.not_after - self.not_before > MAX_CERT_VALIDITY_SECS
            || (self.next_anchor != [0; 32] && !valid_anchor(&self.next_anchor))
        {
            return Err(Error::InvalidStructure);
        }
        check(root, CERT_DOMAIN, &self.encode()[..114], &self.signature)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn issue(
        root: &SigningKey,
        network_id: NetworkId,
        issuer_serial: u64,
        not_before: u64,
        not_after: u64,
        issuer_pubkey: PublicKey,
        next_anchor: Option<PublicKey>,
    ) -> Result<Self, Error> {
        let mut c = Self::unsigned(
            &root.verifying_key().to_bytes(),
            network_id,
            issuer_serial,
            not_before,
            not_after,
            issuer_pubkey,
            next_anchor,
        )?;
        c.signature = sign(root, CERT_DOMAIN, &c.encode()[..114]);
        Ok(c)
    }
    /// Certificado con la firma a cero, para que la raíz lo firme fuera de este proceso (ADR-043).
    #[allow(clippy::too_many_arguments)]
    pub fn unsigned(
        root: &PublicKey,
        network_id: NetworkId,
        issuer_serial: u64,
        not_before: u64,
        not_after: u64,
        issuer_pubkey: PublicKey,
        next_anchor: Option<PublicKey>,
    ) -> Result<Self, Error> {
        let next_anchor = next_anchor.unwrap_or([0; 32]);
        if not_after <= not_before
            || not_after - not_before > MAX_CERT_VALIDITY_SECS
            || (next_anchor != [0; 32] && !valid_anchor(&next_anchor))
        {
            return Err(Error::InvalidStructure);
        }
        Ok(Self {
            root_key_id: key_id(root),
            network_id,
            issuer_serial,
            not_before,
            not_after,
            issuer_pubkey,
            next_anchor,
            signature: [0; 64],
        })
    }
    /// Bytes exactos que la raíz debe firmar: prefijo de dominio y cuerpo del certificado.
    pub fn signing_input(&self) -> Vec<u8> {
        message(CERT_DOMAIN, &self.encode()[..114])
    }
    /// Cierra el certificado con una firma externa y la verifica contra la raíz: una firma ajena no sale de aquí.
    pub fn with_signature(mut self, root: &PublicKey, signature: [u8; 64]) -> Result<Self, Error> {
        check(root, CERT_DOMAIN, &self.encode()[..114], &signature)?;
        self.signature = signature;
        Ok(self)
    }
    pub fn encode(&self) -> [u8; 178] {
        let mut b = Vec::with_capacity(178);
        b.extend_from_slice(&[1, 1]);
        b.extend_from_slice(&self.root_key_id);
        b.extend_from_slice(&self.network_id);
        for n in [self.issuer_serial, self.not_before, self.not_after] {
            b.extend_from_slice(&n.to_be_bytes());
        }
        b.extend_from_slice(&self.issuer_pubkey);
        b.extend_from_slice(&self.next_anchor);
        b.extend_from_slice(&self.signature);
        let mut out = [0u8; 178];
        out.copy_from_slice(&b);
        out
    }
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(b);
        r.header(1)?;
        let c = Self {
            root_key_id: r.array()?,
            network_id: r.array()?,
            issuer_serial: r.u64()?,
            not_before: r.u64()?,
            not_after: r.u64()?,
            issuer_pubkey: r.array()?,
            next_anchor: r.array()?,
            signature: r.array()?,
        };
        r.end()?;
        Ok(c)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceBundle {
    pub device_id: DeviceId,
    pub noise_pubkey: PublicKey,
    pub identity_pubkey: PublicKey,
    pub proof: [u8; 64],
}
impl DeviceBundle {
    pub fn create(device_id: DeviceId, noise_pubkey: PublicKey, identity: &SigningKey) -> Self {
        let mut b = Self {
            device_id,
            noise_pubkey,
            identity_pubkey: identity.verifying_key().to_bytes(),
            proof: [0; 64],
        };
        b.proof = sign(identity, BUNDLE_DOMAIN, &b.encode()[..82]);
        b
    }
    pub fn encode(&self) -> [u8; 146] {
        let mut b = [0; 146];
        b[..2].copy_from_slice(&[1, 3]);
        b[2..18].copy_from_slice(&self.device_id);
        b[18..50].copy_from_slice(&self.noise_pubkey);
        b[50..82].copy_from_slice(&self.identity_pubkey);
        b[82..].copy_from_slice(&self.proof);
        b
    }
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(b);
        r.header(3)?;
        let b = Self {
            device_id: r.array()?,
            noise_pubkey: r.array()?,
            identity_pubkey: r.array()?,
            proof: r.array()?,
        };
        r.end()?;
        Ok(b)
    }
    pub fn verify(&self) -> Result<(), Error> {
        check(
            &self.identity_pubkey,
            BUNDLE_DOMAIN,
            &self.encode()[..82],
            &self.proof,
        )
    }
    pub fn fingerprint(&self) -> String {
        fingerprint_text(&hash(&self.encode()))
    }
}
fn fingerprint_text(h: &[u8; 32]) -> String {
    h[..16]
        .chunks(2)
        .map(|c| format!("{:02x}{:02x}", c[0], c[1]))
        .collect::<Vec<_>>()
        .join("-")
}
/// Huella de una raíz de confianza (mismo formato que la de dispositivo, dominio propio).
pub fn anchor_fingerprint(anchor: &PublicKey) -> String {
    let mut m = b"atenea-one/anchor-fingerprint/v1".to_vec();
    m.extend_from_slice(anchor);
    fingerprint_text(&hash(&m))
}
#[cfg(test)]
mod anchor_tests {
    #[test]
    fn huella_de_raiz_vector_fijo() {
        let anchor = core::array::from_fn(|i| i as u8 + 0x20);
        assert_eq!(
            super::anchor_fingerprint(&anchor),
            "6c4b-fd0b-2585-9aae-61ad-9159-3650-be21"
        );
    }
}
pub fn issue_config(
    issuer: &SigningKey,
    cert: &IssuerCert,
    cfg: &DeviceConfig,
) -> Result<Vec<u8>, Error> {
    if cert.issuer_pubkey != issuer.verifying_key().to_bytes()
        || cert.network_id != cfg.network_id
        || cert.issuer_serial != cfg.issuer_serial
    {
        return Err(Error::InvalidStructure);
    }
    let body = cfg.encode()?;
    let mut b = Vec::with_capacity(251 + body.len());
    b.extend_from_slice(b"AOCF\x01");
    b.extend_from_slice(&cert.encode());
    b.extend_from_slice(&(body.len() as u32).to_be_bytes());
    b.extend_from_slice(&body);
    b.extend_from_slice(&sign(issuer, CONFIG_DOMAIN, &body));
    Ok(b)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentState {
    pub network_id: NetworkId,
    pub device_id: DeviceId,
    pub anchors: Vec<PublicKey>,
    pub max_config_version: u64,
    pub max_issuer_serial: u64,
    pub max_time_observed: u64,
    pub last_config_hash: [u8; 32],
}
impl AgentState {
    pub fn new(network_id: NetworkId, device_id: DeviceId, anchor: PublicKey) -> Self {
        Self {
            network_id,
            device_id,
            anchors: vec![anchor],
            max_config_version: 0,
            max_issuer_serial: 0,
            max_time_observed: 0,
            last_config_hash: [0; 32],
        }
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = b"AOST\x01".to_vec();
        b.extend_from_slice(&self.network_id);
        b.extend_from_slice(&self.device_id);
        b.push(self.anchors.len() as u8);
        for a in &self.anchors {
            b.extend_from_slice(a);
        }
        for n in [
            self.max_config_version,
            self.max_issuer_serial,
            self.max_time_observed,
        ] {
            b.extend_from_slice(&n.to_be_bytes());
        }
        b.extend_from_slice(&self.last_config_hash);
        b
    }
    pub fn from_bytes(b: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(b);
        if r.array::<4>()? != *b"AOST" || r.u8()? != 1 {
            return Err(Error::UnsupportedVersion);
        }
        let network_id = r.array()?;
        let device_id = r.array()?;
        let n = r.count8(1, 2)?;
        let mut anchors = Vec::with_capacity(n);
        for _ in 0..n {
            let a = r.array()?;
            if !valid_anchor(&a) || anchors.contains(&a) {
                return Err(Error::Malformed);
            }
            anchors.push(a);
        }
        let s = Self {
            network_id,
            device_id,
            anchors,
            max_config_version: r.u64()?,
            max_issuer_serial: r.u64()?,
            max_time_observed: r.u64()?,
            last_config_hash: r.array()?,
        };
        r.end()?;
        Ok(s)
    }
}
pub struct LocalKeys {
    pub noise_pub: PublicKey,
    pub identity_pub: PublicKey,
}
pub struct Verified {
    pub config: DeviceConfig,
    pub state: AgentState,
    pub noop: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Malformed,
    UnsupportedVersion,
    TooLarge,
    InvalidStructure,
    BadSignature,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "codificación inválida",
            Self::UnsupportedVersion => "versión o tipo no admitido",
            Self::TooLarge => "mensaje demasiado grande",
            Self::InvalidStructure => "estructura inválida",
            Self::BadSignature => "firma inválida",
        })
    }
}
impl std::error::Error for Error {}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    TooLarge,
    UnsupportedVersion,
    Malformed,
    UnknownRoot,
    BadCertSignature,
    CertExpired,
    CertNotYetValid,
    IssuerRollback,
    BadConfigSignature,
    ScopeMismatch,
    WrongDevice,
    ConfigRollback,
    Expired,
    NotYetValid,
    ClockAnomaly,
    InvalidStructure,
}
impl ConfigError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::UnsupportedVersion => "unsupported_version",
            Self::Malformed => "malformed",
            Self::UnknownRoot => "unknown_root",
            Self::BadCertSignature => "bad_cert_signature",
            Self::CertExpired => "cert_expired",
            Self::CertNotYetValid => "cert_not_yet_valid",
            Self::IssuerRollback => "issuer_rollback",
            Self::BadConfigSignature => "bad_config_signature",
            Self::ScopeMismatch => "scope_mismatch",
            Self::WrongDevice => "wrong_device",
            Self::ConfigRollback => "config_rollback",
            Self::Expired => "expired",
            Self::NotYetValid => "not_yet_valid",
            Self::ClockAnomaly => "clock_anomaly",
            Self::InvalidStructure => "invalid_structure",
        }
    }
}
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for ConfigError {}
#[cfg(test)]
mod tests;
