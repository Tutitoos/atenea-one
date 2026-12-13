// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! STUN: `parse` y `looks_like_stun` nunca entran en pánico; lo que se acepta como éxito (petición o
//! respuesta de Binding) se re-codifica a un mensaje equivalente; `sanitize_candidates` coincide con un modelo
//! exacto sobre listas arbitrarias de candidatos y cumple sus reglas: sin duplicados, longitud ≤ `max`, solo
//! direcciones aceptables y públicas antes que privadas.
#![no_main]
use arbitrary::Unstructured;
use atenea_one_nat_traversal::{
    Message, candidate_ok, encode_binding_request, encode_binding_success, looks_like_stun, parse,
    sanitize_candidates,
};
use libfuzzer_sys::fuzz_target;
use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
};

/// Espacio privado según la especificación (RFC 1918, 100.64/10 compartido y ULA fc00::/7), escrito aparte
/// del código para que el oráculo no lo reutilice.
fn private_spec(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            o[0] == 10
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 168)
                || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(a) => (a.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Modelo exacto: se queda con los aceptables sin repetir, en orden de entrada; públicos y luego privados; límite.
fn model(input: &[SocketAddr], max: usize) -> Vec<SocketAddr> {
    let mut seen = HashSet::new();
    let (private, public): (Vec<SocketAddr>, Vec<SocketAddr>) = input
        .iter()
        .copied()
        .filter(|a| candidate_ok(a) && seen.insert(*a))
        .partition(|a| private_spec(&a.ip()));
    public.into_iter().chain(private).take(max).collect()
}

/// Candidato de una de varias familias: IPv4 privada, IPv4 arbitraria, IPv6 ULA, IPv6 arbitraria.
fn candidate(u: &mut Unstructured<'_>, kind: u8) -> arbitrary::Result<SocketAddr> {
    let o = u.arbitrary::<[u8; 16]>()?;
    let port = u.arbitrary::<u16>()?;
    let ip: IpAddr = match kind {
        0 => Ipv4Addr::new(10, o[1], o[2], o[3]).into(),
        1 => Ipv4Addr::new(192, 168, o[2], o[3]).into(),
        2 => Ipv4Addr::new(o[0], o[1], o[2], o[3]).into(),
        3 => {
            let mut b = o;
            b[0] = 0xfc | (o[0] & 1);
            Ipv6Addr::from(b).into()
        }
        _ => Ipv6Addr::from(o).into(),
    };
    Ok(SocketAddr::new(ip, port))
}

fuzz_target!(|data: &[u8]| {
    let _ = looks_like_stun(data);
    match parse(data) {
        Ok(Message::BindingRequest { tx }) => {
            assert_eq!(
                parse(&encode_binding_request(&tx)),
                Ok(Message::BindingRequest { tx })
            );
        }
        Ok(Message::BindingSuccess { tx, mapped }) => {
            let again = encode_binding_success(&tx, mapped);
            assert_eq!(parse(&again), Ok(Message::BindingSuccess { tx, mapped }));
            assert!(sanitize_candidates([mapped], 8).iter().all(candidate_ok));
        }
        Err(_) => {}
    }

    let mut u = Unstructured::new(data);
    let max = usize::from(u.arbitrary::<u8>().unwrap_or(0)) % 9;
    let mut input: Vec<SocketAddr> = Vec::new();
    while input.len() < 32 {
        let Ok(kind) = u.arbitrary::<u8>() else { break };
        if kind % 7 == 6 && !input.is_empty() {
            // Repetición de un candidato anterior: ejercita la deduplicación.
            input.push(input[usize::from(kind) % input.len()]);
        } else {
            let Ok(c) = candidate(&mut u, kind % 6) else {
                break;
            };
            input.push(c);
        }
    }

    let out = sanitize_candidates(input.iter().copied(), max);
    assert_eq!(out, model(&input, max));
    assert!(
        out.len() <= max,
        "{} candidatos con límite {max}",
        out.len()
    );
    assert_eq!(
        out.iter().collect::<HashSet<_>>().len(),
        out.len(),
        "candidato repetido"
    );
    assert!(out.iter().all(candidate_ok), "candidato no aceptable");
    let first_private = out
        .iter()
        .position(|a| private_spec(&a.ip()))
        .unwrap_or(out.len());
    assert!(
        out[first_private..].iter().all(|a| private_spec(&a.ip())),
        "público después de privado"
    );
});
