// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! `classify` y `Policy::allows` sobre paquetes y configuraciones arbitrarias: nunca pánico; una política sin
//! reglas deniega; `allows` coincide con un modelo mínimo de las reglas; sin regla que cubra origen y destino
//! nunca se permite; y una política cuyas reglas tienen puertos no permite un fragmento no inicial.
#![no_main]
use arbitrary::Unstructured;
use atenea_one_identity::{DeviceConfig, DeviceId, Peer, Prefix, Rule, Selector};
use atenea_one_policies::{Flow, Policy, classify};
use libfuzzer_sys::fuzz_target;
use std::net::IpAddr;

const OWN: DeviceId = [1; 16];
const PEERS: [DeviceId; 2] = [[2; 16], [3; 16]];
/// Un dispositivo que no está en la configuración: sus reglas nunca casan.
const UNKNOWN: DeviceId = [9; 16];

/// Direcciones de 10.0.0.1 a 10.0.0.5. Cada una tiene como mucho un dueño; la 10.0.0.5 nunca lo tiene.
fn pool(i: u8) -> IpAddr {
    IpAddr::from([10, 0, 0, 1 + i % 5])
}

/// Dispositivo dueño de una IP. La configuración generada da a cada dirección como mucho un dueño.
fn owner(cfg: &DeviceConfig, ip: IpAddr) -> Option<DeviceId> {
    if cfg.tunnel_addrs.contains(&ip) {
        return Some(cfg.device_id);
    }
    cfg.peers
        .iter()
        .find(|p| p.addrs.contains(&ip))
        .map(|p| p.device_id)
}

/// Los `len` primeros bits coinciden (la longitud se genera dentro de rango).
fn in_prefix(p: &Prefix, ip: IpAddr) -> bool {
    match (p.addr, ip) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let mask = if p.len == 0 {
                0
            } else {
                u32::MAX << (32 - p.len)
            };
            u32::from(a) & mask == u32::from(b) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let mask = if p.len == 0 {
                0
            } else {
                u128::MAX << (128 - p.len)
            };
            u128::from(a) & mask == u128::from(b) & mask
        }
        _ => false,
    }
}

fn selects(s: &Selector, ip: IpAddr, device: Option<DeviceId>) -> bool {
    match s {
        Selector::Any => true,
        Selector::Device(id) => device == Some(*id),
        Selector::Prefix(p) => in_prefix(p, ip),
    }
}

/// Modelo mínimo: permite si alguna regla casa origen, destino, protocolo y puerto de destino.
fn model(cfg: &DeviceConfig, f: &Flow) -> bool {
    let (src, dst) = (owner(cfg, f.src), owner(cfg, f.dst));
    cfg.rules.iter().any(|r| {
        selects(&r.src, f.src, src)
            && selects(&r.dst, f.dst, dst)
            && (r.proto == 0 || r.proto == f.proto)
            && ((r.port_min, r.port_max) == (0, 0)
                || (!f.non_first_fragment
                    && f.dport
                        .is_some_and(|p| (r.port_min..=r.port_max).contains(&p))))
    })
}

fn check(cfg: &DeviceConfig, policy: &Policy, f: &Flow) {
    let allowed = policy.allows(f);
    assert_eq!(allowed, model(cfg, f), "allows no coincide con el modelo");
    let (src, dst) = (owner(cfg, f.src), owner(cfg, f.dst));
    if !cfg
        .rules
        .iter()
        .any(|r| selects(&r.src, f.src, src) && selects(&r.dst, f.dst, dst))
    {
        assert!(!allowed, "permitido sin regla que cubra origen y destino");
    }
    if f.non_first_fragment && cfg.rules.iter().all(|r| (r.port_min, r.port_max) != (0, 0)) {
        assert!(
            !allowed,
            "fragmento no inicial permitido por una regla con puertos"
        );
    }
}

fn selector(u: &mut Unstructured<'_>) -> arbitrary::Result<Selector> {
    Ok(match u.arbitrary::<u8>()? % 4 {
        0 => Selector::Any,
        1 => Selector::Device(
            [OWN, PEERS[0], PEERS[1], UNKNOWN][usize::from(u.arbitrary::<u8>()? % 4)],
        ),
        2 => Selector::Prefix(Prefix {
            addr: pool(u.arbitrary::<u8>()?),
            len: u.arbitrary::<u8>()? % 33,
        }),
        _ => Selector::Device(UNKNOWN),
    })
}

/// Configuración con reglas arbitrarias y direcciones repartidas entre dispositivos sin repetir.
fn config(u: &mut Unstructured<'_>) -> arbitrary::Result<DeviceConfig> {
    let mut tunnel_addrs = Vec::new();
    let mut peers: Vec<Peer> = PEERS
        .iter()
        .map(|&device_id| Peer {
            device_id,
            noise_pubkey: [0; 32],
            addrs: vec![],
            endpoints: vec![],
            routes: vec![],
        })
        .collect();
    for i in 0..4 {
        match u.arbitrary::<u8>()? % 4 {
            1 => tunnel_addrs.push(pool(i)),
            who @ (2 | 3) => peers[usize::from(who - 2)].addrs.push(pool(i)),
            _ => {}
        }
    }
    let mut rules = Vec::new();
    for _ in 0..u.arbitrary::<u8>()? % 4 {
        let src = selector(u)?;
        let dst = selector(u)?;
        let proto = [0, 6, 17, 1][usize::from(u.arbitrary::<u8>()? % 4)];
        let (port_min, port_max) = if u.arbitrary::<bool>()? {
            (0, 0)
        } else {
            (u.arbitrary::<u16>()? % 1100, u.arbitrary::<u16>()? % 1100)
        };
        rules.push(Rule {
            src,
            dst,
            proto,
            port_min,
            port_max,
        });
    }
    Ok(DeviceConfig {
        network_id: [0; 16],
        device_id: OWN,
        issuer_serial: 1,
        config_version: 1,
        not_before: 0,
        not_after: 1,
        noise_pubkey: [0; 32],
        identity_pubkey: [0; 32],
        mtu: 1400,
        tunnel_addrs,
        network_prefixes: vec![Prefix {
            addr: "10.0.0.0".parse().unwrap(),
            len: 24,
        }],
        peers,
        rules,
        advertised: vec![],
        dns: Default::default(),
    })
}

fn flow(u: &mut Unstructured<'_>) -> arbitrary::Result<Flow> {
    let proto = [6, 17, 1, 0][usize::from(u.arbitrary::<u8>()? % 4)];
    let port = u.arbitrary::<u16>()? % 1100;
    let dport = if u.arbitrary::<bool>()? {
        Some(port)
    } else {
        None
    };
    Ok(Flow {
        src: pool(u.arbitrary::<u8>()?),
        dst: pool(u.arbitrary::<u8>()?),
        proto,
        dport,
        non_first_fragment: u.arbitrary::<bool>()?,
    })
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(cfg) = config(&mut u) else { return };
    let policy = Policy::new(&cfg);
    if let Some(packet) = classify(data) {
        let bare = DeviceConfig {
            rules: vec![],
            ..cfg.clone()
        };
        assert!(
            !Policy::new(&bare).allows(&packet),
            "una política sin reglas permite un paquete"
        );
        check(&cfg, &policy, &packet);
    }
    if let Ok(f) = flow(&mut u) {
        check(&cfg, &policy, &f);
    }
});
