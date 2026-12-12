// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Avisos del sistema (preferencia `notifications_*`): qué merece un aviso y cuándo. Es la misma decisión que
//! `apps/desktop/internal/notify` (red caída o recuperada, un par un minuto por relay, certificado por caducar),
//! con reloj explícito; la entrega la hace la capa nativa (canal de notificaciones de Android, `UNUserNotificationCenter`).
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Segundos por relay antes de avisar de un par que antes iba directo.
const RELAY_SECS: i64 = 60;
/// El certificado del emisor avisa desde 14 días antes y como mucho una vez al día.
const CERT_WARN_SECS: i64 = 14 * 86400;
const CERT_REPEAT_SECS: i64 = 86400;

#[derive(Default)]
struct Peer {
    direct: bool,
    relay_since: Option<i64>,
    notified: bool,
}

/// Decisiones de aviso de una sesión. El valor por defecto es usable.
#[derive(Default)]
pub(crate) struct State {
    initialized: bool,
    connected: bool,
    lost: bool,
    peers: HashMap<String, Peer>,
    certificate_at: Option<i64>,
}

impl State {
    /// Avisos de una muestra del estado del agente; `status` es `None` si no contestó.
    pub(crate) fn sample(&mut self, status: Option<&Value>, now: i64) -> Vec<String> {
        let null = Value::Null;
        let st = status.unwrap_or(&null);
        let connected = status.is_some() && st["config"]["lease_active"].as_bool() == Some(true);
        let mut messages = Vec::new();
        if self.initialized {
            if self.connected && !connected {
                self.lost = true;
                messages.push("La red ha perdido la conexión".to_owned());
            } else if connected && self.lost {
                self.lost = false;
                messages.push("La red vuelve a estar conectada".to_owned());
            }
        }
        self.connected = connected;
        // Sin respuesta del agente no se sabe nada de los pares ni del certificado: conservar lo anterior evita
        // perder, por ejemplo, que un par iba directo y llevar su cuenta de relay a cero.
        if status.is_none() {
            self.initialized = true;
            return messages;
        }
        let peers = st["peers"].as_array().map_or(&[][..], Vec::as_slice);
        let present: HashSet<&str> = peers
            .iter()
            .filter_map(|p| p["public_key"].as_str())
            .collect();
        self.peers.retain(|key, _| present.contains(key.as_str()));
        for p in peers {
            let Some(key) = p["public_key"].as_str() else {
                continue;
            };
            let prev = self.peers.entry(key.to_owned()).or_default();
            let path = p["path"].as_str().unwrap_or("none");
            if path == "direct" {
                *prev = Peer {
                    direct: true,
                    ..Peer::default()
                };
            } else if path.starts_with("relay-") && prev.direct {
                let since = *prev.relay_since.get_or_insert(now);
                if self.initialized && now.saturating_sub(since) >= RELAY_SECS && !prev.notified {
                    prev.notified = true;
                    let name = p["name"].as_str().unwrap_or("Un dispositivo");
                    messages.push(format!("{name} lleva un minuto por relay"));
                }
            } else {
                // Sin camino (o relay sin haber ido directo): el minuto por relay vuelve a empezar, pero se recuerda
                // que fue directo y si ya se avisó; solo una vuelta a directo rearma el aviso.
                prev.relay_since = None;
            }
        }

        if self.initialized
            && let Some(expiry) = st["server"]["issuer_cert_not_after_unix"].as_i64()
            && expiry.saturating_sub(now) <= CERT_WARN_SECS
            && self
                .certificate_at
                .is_none_or(|at| now.saturating_sub(at) >= CERT_REPEAT_SECS)
        {
            self.certificate_at = Some(now);
            messages.push("El certificado de la red caduca en 14 días o menos".to_owned());
        }
        self.initialized = true;
        messages
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn up(peers: Value) -> Value {
        json!({"config": {"lease_active": true}, "peers": peers})
    }

    fn peer(path: &str) -> Value {
        json!([{"public_key": "k1", "name": "Portátil", "path": path}])
    }

    #[test]
    fn connection_loss_and_recovery_are_reported_once_and_never_at_start() {
        let mut s = State::default();
        assert!(s.sample(None, 0).is_empty(), "la primera muestra no avisa");
        assert!(s.sample(Some(&up(json!([]))), 1).is_empty());
        assert_eq!(s.sample(None, 2), ["La red ha perdido la conexión"]);
        assert!(s.sample(None, 3).is_empty());
        assert_eq!(
            s.sample(Some(&up(json!([]))), 4),
            ["La red vuelve a estar conectada"]
        );
        assert!(s.sample(Some(&up(json!([]))), 5).is_empty());
    }

    #[test]
    fn a_peer_that_was_direct_warns_after_a_minute_on_relay_only_once() {
        let mut s = State::default();
        s.sample(Some(&up(peer("direct"))), 0);
        s.sample(Some(&up(peer("direct"))), 1);
        assert!(s.sample(Some(&up(peer("relay-1"))), 10).is_empty());
        assert!(s.sample(Some(&up(peer("relay-1"))), 69).is_empty());
        assert_eq!(
            s.sample(Some(&up(peer("relay-1"))), 70),
            ["Portátil lleva un minuto por relay"]
        );
        assert!(s.sample(Some(&up(peer("relay-1"))), 200).is_empty());
        // Volver a directo rearma el aviso.
        s.sample(Some(&up(peer("direct"))), 201);
        s.sample(Some(&up(peer("relay-1"))), 202);
        assert_eq!(s.sample(Some(&up(peer("relay-1"))), 262).len(), 1);
    }

    #[test]
    fn a_sample_without_answer_keeps_the_peers_already_seen() {
        let mut s = State::default();
        s.sample(Some(&up(peer("direct"))), 0);
        s.sample(None, 1);
        s.sample(Some(&up(peer("relay-1"))), 2);
        assert_eq!(
            s.sample(Some(&up(peer("relay-1"))), 62),
            ["Portátil lleva un minuto por relay"]
        );
    }

    #[test]
    fn a_peer_that_never_was_direct_does_not_warn() {
        let mut s = State::default();
        s.sample(Some(&up(peer("relay-1"))), 0);
        s.sample(Some(&up(peer("none"))), 1);
        assert!(s.sample(Some(&up(peer("relay-1"))), 500).is_empty());
    }

    #[test]
    fn a_gap_without_path_keeps_the_direct_history_and_warns_once() {
        let mut s = State::default();
        s.sample(Some(&up(peer("direct"))), 0);
        // Cambio de red: el camino directo cae, hay un momento sin camino y el par sigue por relay.
        s.sample(Some(&up(peer("none"))), 1);
        assert!(s.sample(Some(&up(peer("relay-1"))), 10).is_empty());
        assert!(s.sample(Some(&up(peer("relay-1"))), 69).is_empty());
        assert_eq!(
            s.sample(Some(&up(peer("relay-1"))), 70),
            ["Portátil lleva un minuto por relay"]
        );
        // Otro corte sin volver a directo no repite el aviso.
        s.sample(Some(&up(peer("none"))), 71);
        s.sample(Some(&up(peer("relay-1"))), 72);
        assert!(s.sample(Some(&up(peer("relay-1"))), 200).is_empty());
    }

    #[test]
    fn a_gap_restarts_the_relay_minute() {
        let mut s = State::default();
        s.sample(Some(&up(peer("direct"))), 0);
        s.sample(Some(&up(peer("relay-1"))), 1);
        s.sample(Some(&up(peer("relay-1"))), 40);
        s.sample(Some(&up(peer("none"))), 41);
        s.sample(Some(&up(peer("relay-1"))), 50);
        assert!(s.sample(Some(&up(peer("relay-1"))), 109).is_empty());
        assert_eq!(s.sample(Some(&up(peer("relay-1"))), 110).len(), 1);
    }

    #[test]
    fn the_certificate_warns_within_14_days_and_at_most_once_a_day() {
        let at = |expiry: i64| {
            let mut v = up(json!([]));
            v["server"] = json!({"issuer_cert_not_after_unix": expiry});
            v
        };
        let mut s = State::default();
        s.sample(Some(&at(10_000_000)), 0);
        assert!(
            s.sample(Some(&at(10_000_000)), 1).is_empty(),
            "lejos de caducar"
        );
        let soon = 1_000;
        assert_eq!(s.sample(Some(&at(soon)), 2).len(), 1);
        assert!(s.sample(Some(&at(soon)), 3600).is_empty());
        assert_eq!(s.sample(Some(&at(soon)), 2 + 86400).len(), 1);
    }
}
