// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Ping por el túnel (`device_ping`): un móvil no puede abrir un socket ICMP, así que el eco IPv4 se inyecta en
//! los canales del motor como si lo hubiera enviado una app, y la respuesta se retira de la cola de salida
//! (`TunChannels::next_outbound`) antes de que llegue al sistema, que no tiene a nadie esperándola.
use crate::TunChannels;
use serde_json::{Value, json};
use std::net::Ipv4Addr;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Paquetes por ping, como `ping -c 5` en el escritorio.
const PACKETS: u16 = 5;
/// Un envío por segundo; el último espera además su respuesta dentro de su propia ranura.
pub(crate) const SLOT: Duration = Duration::from_secs(1);
const IDENT: u16 = 0x4242;

/// Quien espera respuestas de un par: el ping en curso.
pub(crate) struct Tap {
    peer: Ipv4Addr,
    replies: mpsc::Sender<u16>,
}

fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data
        .chunks(2)
        .map(|c| u32::from(c[0]) << 8 | u32::from(*c.get(1).unwrap_or(&0)))
        .sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Eco ICMP IPv4 mínimo (sin datos) de `src` a `dst`.
pub(crate) fn echo_request(src: Ipv4Addr, dst: Ipv4Addr, seq: u16) -> Vec<u8> {
    let mut icmp = vec![
        8,
        0,
        0,
        0,
        (IDENT >> 8) as u8,
        IDENT as u8,
        (seq >> 8) as u8,
        seq as u8,
    ];
    let c = checksum(&icmp);
    icmp[2..4].copy_from_slice(&c.to_be_bytes());
    let mut ip = vec![0x45, 0, 0, 28, 0, 0, 0x40, 0, 64, 1, 0, 0];
    ip.extend_from_slice(&src.octets());
    ip.extend_from_slice(&dst.octets());
    let c = checksum(&ip);
    ip[10..12].copy_from_slice(&c.to_be_bytes());
    ip.extend_from_slice(&icmp);
    ip
}

/// Número de secuencia si `packet` es la respuesta de eco de `peer` a uno de nuestros ecos.
pub(crate) fn echo_reply_seq(packet: &[u8], peer: Ipv4Addr) -> Option<u16> {
    let ihl = usize::from(*packet.first()? & 0x0f) * 4;
    // Una cabecera IPv4 mide al menos 20 bytes: con menos, los índices fijos de abajo se saldrían.
    let icmp = packet.get(ihl.max(20)..ihl.max(20) + 8)?;
    (packet[0] >> 4 == 4
        && packet[9] == 1
        && packet[12..16] == peer.octets()
        && icmp[0] == 0
        && u16::from_be_bytes([icmp[4], icmp[5]]) == IDENT)
        .then(|| u16::from_be_bytes([icmp[6], icmp[7]]))
}

impl Tap {
    /// Si es la respuesta que espera el ping, la entrega a él y devuelve `true` (no debe llegar al sistema).
    pub(crate) fn take(&self, packet: &[u8]) -> bool {
        echo_reply_seq(packet, self.peer).is_some_and(|seq| self.replies.send(seq).is_ok())
    }
}

/// Quita el tap al terminar, por la vía que sea.
struct Armed<'a>(&'a TunChannels);

impl Drop for Armed<'_> {
    fn drop(&mut self) {
        self.0.set_tap(None);
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Resumen con las claves y tipos que valida la SPA (`pingResult`); los tiempos son nulos si no llegó nada.
fn summary(sent: u16, rtts: &[f64]) -> Value {
    let received = u16::try_from(rtts.len()).unwrap_or(u16::MAX);
    let loss = f64::from(sent - received) / f64::from(sent) * 100.0;
    let stat = |f: Option<f64>| f.map_or(Value::Null, |v| json!(round3(v)));
    json!({
        "sent": sent,
        "received": received,
        "loss_pct": round3(loss),
        "min_ms": stat(rtts.iter().copied().reduce(f64::min)),
        "avg_ms": stat((!rtts.is_empty()).then(|| rtts.iter().sum::<f64>() / rtts.len() as f64)),
        "max_ms": stat(rtts.iter().copied().reduce(f64::max)),
    })
}

/// Cinco ecos de `me` a `peer` por el túnel; devuelve el resumen en JSON.
pub(crate) fn run(
    tun: &TunChannels,
    me: Ipv4Addr,
    peer: Ipv4Addr,
    slot: Duration,
) -> Result<String, String> {
    let (tx, rx) = mpsc::channel();
    if !tun.set_tap_if_free(Tap { peer, replies: tx }) {
        return Err("ya hay un ping en curso".into());
    }
    let _armed = Armed(tun);
    let mut sent_at: Vec<Instant> = Vec::new();
    let mut rtts: Vec<f64> = Vec::new();
    // Un eco duplicado por la red o por dos caminos no cuenta dos veces: `received` nunca pasa de `sent`.
    let mut answered = [false; PACKETS as usize];
    for seq in 0..PACKETS {
        sent_at.push(Instant::now());
        tun.push_packet(echo_request(me, peer, seq));
        let end = sent_at[usize::from(seq)] + slot;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            let Ok(got) = rx.recv_timeout(left) else {
                break;
            };
            if let Some(t) = sent_at.get(usize::from(got))
                && !std::mem::replace(&mut answered[usize::from(got)], true)
            {
                rtts.push(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }
    Ok(summary(PACKETS, &rtts).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Ipv4Addr = Ipv4Addr::new(100, 64, 0, 2);
    const PEER: Ipv4Addr = Ipv4Addr::new(100, 64, 0, 7);

    fn reply(request: &[u8]) -> Vec<u8> {
        let mut p = request.to_vec();
        let (src, dst) = (request[12..16].to_vec(), request[16..20].to_vec());
        p[12..16].copy_from_slice(&dst);
        p[16..20].copy_from_slice(&src);
        p[20] = 0;
        p
    }

    /// Motor de mentira: responde a los ecos cuya secuencia cumple `answer`.
    fn engine(tun: &std::sync::Arc<TunChannels>, answer: fn(u16) -> bool) {
        let (mut rx, tx) = crate::lock(&tun.engine_side).take().unwrap();
        std::thread::spawn(move || {
            while let Some(p) = rx.blocking_recv() {
                let seq = u16::from_be_bytes([p[26], p[27]]);
                if answer(seq) && tx.blocking_send(reply(&p)).is_err() {
                    break;
                }
            }
        });
    }

    #[test]
    fn summary_counts_loss_and_keeps_null_times() {
        let none = summary(5, &[]);
        assert_eq!(none["loss_pct"], 100.0);
        assert!(none["avg_ms"].is_null() && none["min_ms"].is_null());
        let some = summary(5, &[1.0, 3.0]);
        assert_eq!(some["received"], 2);
        assert_eq!(some["loss_pct"], 60.0);
        assert_eq!(some["avg_ms"], 2.0);
        assert_eq!(some["max_ms"], 3.0);
    }

    #[test]
    fn ping_counts_answers_and_hides_replies_from_the_native_side() {
        let tun = TunChannels::new();
        engine(&tun, |seq| seq % 2 == 0);
        // Lo que sale hacia el sistema: las respuestas del ping no deben aparecer.
        let (leak_tx, leak_rx) = mpsc::channel();
        let reader = tun.clone();
        std::thread::spawn(move || {
            while let Some(p) = reader.next_outbound() {
                let _ = leak_tx.send(p);
            }
        });
        let out = run(&tun, ME, PEER, Duration::from_millis(60)).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            (v["sent"].as_u64(), v["received"].as_u64()),
            (Some(5), Some(3))
        );
        assert_eq!(v["loss_pct"], 40.0);
        assert!(v["min_ms"].as_f64().is_some());
        assert!(leak_rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn duplicated_reply_is_counted_once() {
        let tun = TunChannels::new();
        let (mut rx, tx) = crate::lock(&tun.engine_side).take().unwrap();
        std::thread::spawn(move || {
            while let Some(p) = rx.blocking_recv() {
                let r = reply(&p);
                if tx.blocking_send(r.clone()).is_err() || tx.blocking_send(r).is_err() {
                    break;
                }
            }
        });
        let reader = tun.clone();
        std::thread::spawn(move || while reader.next_outbound().is_some() {});
        let out = run(&tun, ME, PEER, Duration::from_millis(60)).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["received"], 5);
        assert_eq!(v["loss_pct"], 0.0);
    }

    #[test]
    fn replies_from_other_hosts_are_not_taken() {
        let ping = echo_request(ME, PEER, 0);
        let other = reply(&echo_request(ME, Ipv4Addr::new(100, 64, 0, 9), 0));
        assert_eq!(echo_reply_seq(&reply(&ping), PEER), Some(0));
        assert_eq!(echo_reply_seq(&other, PEER), None);
        assert_eq!(
            echo_reply_seq(&ping, PEER),
            None,
            "un eco de ida no es respuesta"
        );
        assert_eq!(echo_reply_seq(&[0x45], PEER), None);
    }

    #[test]
    fn second_ping_is_refused_while_one_is_running() {
        let tun = TunChannels::new();
        let (tx, _rx) = mpsc::channel();
        assert!(tun.set_tap_if_free(Tap {
            peer: PEER,
            replies: tx
        }));
        let err = run(&tun, ME, PEER, Duration::from_millis(10)).unwrap_err();
        assert!(err.contains("en curso"), "{err}");
    }
}
