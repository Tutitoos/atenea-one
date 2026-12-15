// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Emisión offline de claves y configuraciones firmadas (contrato `signed-config-v1/v2`).
//! Corre en la estación de administración o en el emisor, nunca en el agente.

use atenea_one_crypto::hex;
use atenea_one_enroll::{device_create, read_seed, write_new, write_secret};
use atenea_one_identity::{
    AdvertisedRoute, DeviceBundle, DeviceConfig, DeviceId, DnsConfig, IssuerCert, Peer, Prefix,
    Rule, Selector, generate_seed, issue_config, signing_key,
};
use serde::Deserialize;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Escritura atómica (temporal + rename): el agente nunca lee un fichero a medias.
#[expect(
    clippy::disallowed_methods,
    reason = "mueve o reemplaza sin sync_all ni limpieza del temporal; pendiente de migrar al reemplazo duradero (ADR-008)"
)]
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn root_init(out: &Path) -> Result<(), String> {
    let seed = generate_seed();
    write_secret(out, &hex::encode(&seed))?;
    println!(
        "{}",
        hex::encode(&signing_key(seed).verifying_key().to_bytes())
    );
    Ok(())
}

pub enum RootPublicSource<'a> {
    Seed(&'a Path),
    Hex(&'a str),
}

/// Escribe la clave pública raíz (hex) para usarla con un firmante externo (ADR-043).
pub fn root_public(from: RootPublicSource, out: &Path) -> Result<(), String> {
    let public = match from {
        RootPublicSource::Seed(p) => read_seed(p)?.verifying_key().to_bytes(),
        RootPublicSource::Hex(h) => {
            hex::decode::<32>(h.trim()).ok_or("hex: se esperan 64 dígitos hex (32 bytes)")?
        }
    };
    write_new(out, format!("{}\n", hex::encode(&public)).as_bytes())
}

/// Quién firma con la raíz: su semilla en fichero, o un firmante externo con la clave pública (ADR-043).
#[derive(clap::Args)]
#[command(group(clap::ArgGroup::new("raiz").required(true).args(["root", "root_signer"])))]
pub struct RootArgs {
    /// Semilla de la raíz (fichero). Excluyente con `--root-signer`.
    #[arg(long, conflicts_with_all = ["root_public", "root_signer"])]
    root: Option<PathBuf>,
    /// Clave pública de la raíz (fichero hex, ver `root-public`), con la que se verifica la firma del firmante.
    #[arg(long, requires = "root_signer")]
    root_public: Option<PathBuf>,
    /// Programa que firma: recibe por stdin los bytes a firmar y escribe en stdout 64 bytes (Ed25519 en bruto).
    #[arg(long, requires = "root_public")]
    root_signer: Option<PathBuf>,
    /// Segundos que se espera al firmante (un token que pide confirmación puede tardar).
    #[arg(long, default_value_t = 120, requires = "root_signer")]
    root_signer_timeout: u64,
}

/// Firma con el firmante externo: la CLI no escribe nada si la firma no verifica contra la clave pública.
fn sign_with_signer(
    program: &Path,
    timeout: Duration,
    unsigned: IssuerCert,
    root_public: &[u8; 32],
) -> Result<IssuerCert, String> {
    let signature = run_root_signer(program, &unsigned.signing_input(), timeout)?;
    unsigned
        .with_signature(root_public, signature)
        .map_err(|_| {
            "firmante: la firma no verifica con la clave pública raíz indicada".to_string()
        })
}

/// Ejecuta el firmante y devuelve su firma de 64 bytes; cualquier otra cosa es un error.
fn run_root_signer(program: &Path, input: &[u8], timeout: Duration) -> Result<[u8; 64], String> {
    let name = program.display();
    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("firmante {name}: {e}"))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(format!("firmante {name}: sin tuberías"));
    };
    let data = input.to_vec();
    // Hilos aparte: un firmante que no lee o no cierra su salida no debe bloquear a la CLI.
    std::thread::spawn(move || stdin.write_all(&data));
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let r = stdout.take(65).read_to_end(&mut out).map(|_| out);
        let _ = tx.send(r);
    });
    let Ok(read) = rx.recv_timeout(timeout) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "firmante {name}: sin respuesta en {} s",
            timeout.as_secs()
        ));
    };
    let out = read.map_err(|e| format!("firmante {name}: {e}"))?;
    let status = child.wait().map_err(|e| format!("firmante {name}: {e}"))?;
    if !status.success() {
        return Err(format!("firmante {name}: terminó con {status}"));
    }
    <[u8; 64]>::try_from(out.as_slice()).map_err(|_| {
        format!(
            "firmante {name}: debe devolver exactamente 64 bytes, devolvió {}{}",
            out.len(),
            if out.len() > 64 { " o más" } else { "" }
        )
    })
}

/// Emite un certificado de emisor con la raíz que indique el operador.
#[allow(clippy::too_many_arguments)]
fn issue_cert(
    root: &RootArgs,
    network: [u8; 16],
    serial: u64,
    not_before: u64,
    not_after: u64,
    issuer_pub: [u8; 32],
    next: Option<[u8; 32]>,
) -> Result<IssuerCert, String> {
    if let Some(seed) = &root.root {
        let key = read_seed(seed)?;
        return IssuerCert::issue(
            &key, network, serial, not_before, not_after, issuer_pub, next,
        )
        .map_err(|e| format!("certificado: {e:?}"));
    }
    let (Some(public), Some(signer)) = (&root.root_public, &root.root_signer) else {
        return Err("indica --root, o --root-public con --root-signer".into());
    };
    let text = fs::read_to_string(public).map_err(|e| format!("{}: {e}", public.display()))?;
    let root_public =
        hex::decode::<32>(text.trim()).ok_or("root-public: se esperan 64 dígitos hex")?;
    let unsigned = IssuerCert::unsigned(
        &root_public,
        network,
        serial,
        not_before,
        not_after,
        issuer_pub,
        next,
    )
    .map_err(|e| format!("certificado: {e:?}"))?;
    sign_with_signer(
        signer,
        Duration::from_secs(root.root_signer_timeout),
        unsigned,
        &root_public,
    )
}

pub fn issuer_init(
    root: &RootArgs,
    network_id: &str,
    serial: u64,
    valid_days: u64,
    next_anchor: Option<&str>,
    out_dir: &Path,
) -> Result<(), String> {
    let network_id =
        hex::decode::<16>(network_id).ok_or("network-id: se esperan 32 dígitos hex")?;
    let next = match next_anchor {
        Some(h) => Some(hex::decode::<32>(h).ok_or("next-anchor: se esperan 64 dígitos hex")?),
        None => None,
    };
    let seed = generate_seed();
    let issuer_pub = signing_key(seed).verifying_key().to_bytes();
    let now = now_secs();
    let cert = issue_cert(
        root,
        network_id,
        serial,
        now,
        now + valid_days * 86400,
        issuer_pub,
        next,
    )?;
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    write_secret(&out_dir.join("issuer.key"), &hex::encode(&seed))?;
    write_new(&out_dir.join("issuer.cert"), &cert.encode())?;
    println!("{}", hex::encode(&issuer_pub));
    Ok(())
}
#[derive(clap::Args)]
pub struct IssuerCertArgs {
    #[command(flatten)]
    root: RootArgs,
    /// Semilla de la clave de emisor (fichero), si se tiene. Alternativa a `--issuer-pub`.
    #[arg(
        long,
        required_unless_present = "issuer_pub",
        conflicts_with = "issuer_pub"
    )]
    issuer_key: Option<PathBuf>,
    /// Clave pública del emisor en hexadecimal (64 dígitos), la que muestra el panel (`GET /api/v1/issuer`):
    /// permite firmar el certificado sin tener la clave privada del servidor.
    #[arg(long)]
    issuer_pub: Option<String>,
    #[arg(long)]
    network_id: String,
    #[arg(long)]
    serial: u64,
    #[arg(long)]
    valid_days: u64,
    #[arg(long)]
    next_anchor: Option<String>,
    #[arg(long)]
    out: PathBuf,
}

pub fn issuer_cert(args: IssuerCertArgs) -> Result<(), String> {
    let issuer_pub = match (&args.issuer_key, &args.issuer_pub) {
        (Some(path), _) => read_seed(path)?.verifying_key().to_bytes(),
        (None, Some(hex_pub)) => {
            let bytes =
                hex::decode::<32>(hex_pub).ok_or("issuer-pub: se esperan 64 dígitos hex")?;
            if atenea_one_identity::VerifyingKey::from_bytes(&bytes)
                .map_or(true, |key| key.is_weak())
            {
                return Err("issuer-pub: clave pública no válida".into());
            }
            bytes
        }
        (None, None) => return Err("falta --issuer-key o --issuer-pub".into()),
    };
    let network =
        hex::decode::<16>(&args.network_id).ok_or("network-id: se esperan 32 dígitos hex")?;
    if !(1..=90).contains(&args.valid_days) {
        return Err("valid-days debe estar entre 1 y 90".into());
    }
    let next = args
        .next_anchor
        .as_deref()
        .map(|s| hex::decode::<32>(s).ok_or("next-anchor: se esperan 64 dígitos hex"))
        .transpose()?;
    let now = now_secs();
    let cert = issue_cert(
        &args.root,
        network,
        args.serial,
        now,
        now + args.valid_days * 86400,
        issuer_pub,
        next,
    )?;
    write_new(&args.out, &cert.encode())
}

pub fn device_init(dir: &Path) -> Result<(), String> {
    let (device_id, noise_public, fingerprint) = device_create(dir)?;
    println!("device_id={}", hex::encode(&device_id));
    println!("noise_public={}", hex::encode(&noise_public));
    println!("fingerprint={fingerprint}");
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    network_id: String,
    device_bundle: PathBuf,
    config_version: Option<u64>,
    not_before: Option<u64>,
    validity_secs: u64,
    mtu: Option<u16>,
    tunnel_addrs: Vec<IpAddr>,
    network_prefixes: Vec<String>,
    #[serde(default, rename = "peer")]
    peers: Vec<SpecPeer>,
    #[serde(default, rename = "rule")]
    rules: Vec<SpecRule>,
    #[serde(default, rename = "advertise")]
    advertised: Vec<SpecAdvertise>,
    #[serde(default)]
    dns: SpecDns,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecPeer {
    bundle: PathBuf,
    addrs: Vec<IpAddr>,
    #[serde(default)]
    endpoints: Vec<SocketAddr>,
    #[serde(default)]
    routes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecAdvertise {
    prefix: String,
    snat: bool,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecDns {
    #[serde(default)]
    servers: Vec<IpAddr>,
    #[serde(default)]
    domains: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecRule {
    src: String,
    dst: String,
    proto: Option<String>,
    ports: Option<String>,
}

fn load_bundle(path: &Path) -> Result<DeviceBundle, String> {
    let b = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bundle = DeviceBundle::parse(&b).map_err(|e| format!("{}: {e:?}", path.display()))?;
    bundle
        .verify()
        .map_err(|_| format!("{}: prueba de posesión inválida", path.display()))?;
    eprintln!(
        "  paquete {} huella {}  (verifíquela por otro canal)",
        path.display(),
        bundle.fingerprint()
    );
    Ok(bundle)
}

fn parse_prefix(s: &str) -> Result<Prefix, String> {
    let (a, l) = s
        .split_once('/')
        .ok_or_else(|| format!("prefijo sin /longitud: {s}"))?;
    Ok(Prefix {
        addr: a.parse().map_err(|_| format!("dirección inválida: {a}"))?,
        len: l.parse().map_err(|_| format!("longitud inválida: {l}"))?,
    })
}

fn parse_selector(s: &str, own: &DeviceId, peers: &[DeviceId]) -> Result<Selector, String> {
    match s {
        "any" => Ok(Selector::Any),
        "self" => Ok(Selector::Device(*own)),
        _ => {
            if let Some(n) = s.strip_prefix("peer:") {
                let i: usize = n.parse().map_err(|_| format!("selector inválido: {s}"))?;
                return peers
                    .get(i)
                    .map(|d| Selector::Device(*d))
                    .ok_or_else(|| format!("peer inexistente: {s}"));
            }
            if let Some(p) = s.strip_prefix("prefix:") {
                return Ok(Selector::Prefix(parse_prefix(p)?));
            }
            Err(format!(
                "selector inválido: {s} (any | self | peer:N | prefix:CIDR)"
            ))
        }
    }
}

fn parse_proto(s: Option<&str>) -> Result<u8, String> {
    match s.unwrap_or("any") {
        "any" => Ok(0),
        "icmp" => Ok(1),
        "tcp" => Ok(6),
        "udp" => Ok(17),
        "icmpv6" => Ok(58),
        n => n.parse().map_err(|_| format!("proto inválido: {n}")),
    }
}

fn parse_ports(s: Option<&str>) -> Result<(u16, u16), String> {
    let Some(s) = s else { return Ok((0, 0)) };
    let bad = || format!("puertos inválidos: {s}");
    match s.split_once('-') {
        Some((a, b)) => Ok((a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?)),
        None => {
            let p: u16 = s.parse().map_err(|_| bad())?;
            Ok((p, p))
        }
    }
}

/// Emite el fichero de configuración firmado de un dispositivo a partir de una especificación TOML.
pub fn issue(issuer_key: &Path, issuer_cert: &Path, spec: &Path, out: &Path) -> Result<(), String> {
    let issuer = read_seed(issuer_key)?;
    let cert_bytes =
        fs::read(issuer_cert).map_err(|e| format!("{}: {e}", issuer_cert.display()))?;
    let cert = IssuerCert::parse(&cert_bytes).map_err(|e| format!("certificado: {e:?}"))?;
    let text = fs::read_to_string(spec).map_err(|e| format!("{}: {e}", spec.display()))?;
    let s: Spec = toml::from_str(&text).map_err(|e| format!("{}: {e}", spec.display()))?;
    let network_id =
        hex::decode::<16>(&s.network_id).ok_or("network_id: se esperan 32 dígitos hex")?;
    if network_id != cert.network_id {
        return Err(
            "la red de la especificación no coincide con la del certificado de emisor".into(),
        );
    }
    let own = load_bundle(&s.device_bundle)?;
    let mut peers = Vec::new();
    for p in &s.peers {
        let b = load_bundle(&p.bundle)?;
        peers.push(Peer {
            device_id: b.device_id,
            noise_pubkey: b.noise_pubkey,
            addrs: p.addrs.clone(),
            endpoints: p.endpoints.clone(),
            routes: p
                .routes
                .iter()
                .map(|p| parse_prefix(p))
                .collect::<Result<_, _>>()?,
        });
    }
    let peer_ids: Vec<DeviceId> = peers.iter().map(|p| p.device_id).collect();
    let rules = s
        .rules
        .iter()
        .map(|r| {
            let (port_min, port_max) = parse_ports(r.ports.as_deref())?;
            Ok(Rule {
                src: parse_selector(&r.src, &own.device_id, &peer_ids)?,
                dst: parse_selector(&r.dst, &own.device_id, &peer_ids)?,
                proto: parse_proto(r.proto.as_deref())?,
                port_min,
                port_max,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let not_before = s.not_before.unwrap_or_else(now_secs);
    let mut cfg = DeviceConfig {
        network_id,
        device_id: own.device_id,
        issuer_serial: cert.issuer_serial,
        // Milisegundos Unix por defecto: crece en cada reemisión sin llevar un contador.
        config_version: s.config_version.unwrap_or_else(now_millis),
        not_before,
        not_after: not_before + s.validity_secs,
        noise_pubkey: own.noise_pubkey,
        identity_pubkey: own.identity_pubkey,
        mtu: s.mtu.unwrap_or(1400),
        tunnel_addrs: s.tunnel_addrs,
        network_prefixes: s
            .network_prefixes
            .iter()
            .map(|p| parse_prefix(p))
            .collect::<Result<_, _>>()?,
        peers,
        rules,
        advertised: s
            .advertised
            .iter()
            .map(|a| {
                Ok(AdvertisedRoute {
                    prefix: parse_prefix(&a.prefix)?,
                    snat: a.snat,
                })
            })
            .collect::<Result<_, String>>()?,
        dns: DnsConfig {
            servers: s.dns.servers,
            domains: s.dns.domains,
        },
    };
    cfg.canonicalize();
    let file = issue_config(&issuer, &cert, &cfg).map_err(|e| format!("emisión: {e:?}"))?;
    write_atomic(out, &file)?;
    eprintln!(
        "emitida configuración v{} válida hasta {}",
        cfg.config_version, cfg.not_after
    );
    Ok(())
}

#[cfg(test)]
mod spec_tests {
    use super::*;

    #[cfg(not(any(unix, windows)))]
    #[test]
    fn private_keys_require_a_supported_permissions_backend() {
        let path = std::env::temp_dir().join(format!(
            "atenea-one-unsupported-secret-{}-{}",
            std::process::id(),
            now_millis()
        ));
        assert!(
            write_secret(&path, "secret")
                .unwrap_err()
                .contains("pendiente")
        );
        assert!(read_seed(&path).is_err());
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_signing_keys_use_private_custody() {
        let path = std::env::temp_dir().join(format!(
            "atenea-one-signing-{}-{}.key",
            std::process::id(),
            now_millis()
        ));
        let seed = generate_seed();
        match write_secret(&path, &hex::encode(&seed)) {
            Ok(()) => {
                assert_eq!(
                    read_seed(&path).unwrap().verifying_key(),
                    signing_key(seed).verifying_key()
                );
                assert!(write_secret(&path, "no sobrescribir").is_err());
                std::fs::remove_file(path).unwrap();
            }
            Err(error) => {
                assert!(error.contains("elevado"), "{error}");
                assert!(!path.exists());
            }
        }
    }

    const BASE: &str = r#"
network_id = "04040404040404040404040404040404"
device_bundle = "bundle.bin"
validity_secs = 300
tunnel_addrs = ["10.77.0.1"]
network_prefixes = ["10.77.0.0/24"]
"#;

    #[test]
    fn spec_v1_defaults_and_v2_explicit_snat() {
        let old: Spec = toml::from_str(BASE).unwrap();
        assert!(old.advertised.is_empty());
        assert!(old.dns.servers.is_empty());
        let extra = r#"
[[peer]]
bundle = "peer.bin"
addrs = ["10.77.0.2"]
routes = ["192.168.50.0/24"]
[[advertise]]
prefix = "172.16.0.0/16"
snat = false
[dns]
servers = ["192.168.50.53"]
domains = ["lab.internal"]
"#;
        let spec: Spec = toml::from_str(&format!("{BASE}{extra}")).unwrap();
        assert_eq!(spec.peers[0].routes, ["192.168.50.0/24"]);
        assert!(!spec.advertised[0].snat);
        assert_eq!(spec.dns.domains, ["lab.internal"]);
        assert!(
            toml::from_str::<Spec>(&format!("{BASE}{}", extra.replace("snat = false", "")))
                .is_err()
        );
        assert!(
            toml::from_str::<Spec>(&format!(
                "{BASE}{}",
                extra.replace("snat = false", "snat = true")
            ))
            .unwrap()
            .advertised[0]
                .snat
        );
    }
}
