// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Salud global de una red a partir del JSON de estado del agente. Mismo criterio que
//! `apps/desktop/internal/health` (la SPA muestra `level`, `text` y `reasons` sin recalcular nada).
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Segundos que se tolera un lease perdido antes de darlo por caída: tras suspender el equipo el agente lo
/// caduca y tarda en renovarlo.
const LEASE_GRACE_SECS: i64 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Health {
    Ok,
    Degraded,
    Down,
}

#[derive(Debug)]
pub struct Assessment {
    pub health: Health,
    pub text: String,
    pub reasons: Vec<String>,
}

impl Assessment {
    pub fn level(&self) -> &'static str {
        match self.health {
            Health::Ok => "ok",
            Health::Degraded => "degraded",
            Health::Down => "down",
        }
    }
}

/// Cuándo se vio por primera vez el lease perdido, por clave pública.
static LOST_SINCE: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

/// Evalúa con el reloj real y recuerda, por clave pública, desde cuándo falta el lease.
pub fn assess(status: &Value) -> Assessment {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    assess_tracking(status, now)
}

fn assess_tracking(status: &Value, now: i64) -> Assessment {
    let key = status["public_key"].as_str().unwrap_or_default().to_owned();
    let since = {
        let mut guard = LOST_SINCE.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(HashMap::new);
        if status["config"]["lease_active"].as_bool() == Some(true) {
            map.remove(&key);
            None
        } else {
            Some(*map.entry(key).or_insert(now))
        }
    };
    assess_at(status, now, since)
}

/// `assess` con el instante y el inicio del lease perdido inyectados.
pub fn assess_at(status: &Value, now: i64, lease_lost_since: Option<i64>) -> Assessment {
    let mut health = Health::Ok;
    let mut why: Vec<String> = Vec::new();
    let mut worsen = |h: Health, text: String| {
        health = health.max(h);
        if !text.is_empty() {
            why.push(text);
        }
    };
    let lease_lost = status["config"]["lease_active"].as_bool() != Some(true);
    let reconnecting = lease_lost && lease_lost_since.is_some_and(|t| now - t < LEASE_GRACE_SECS);
    if reconnecting {
        worsen(Health::Degraded, String::new());
    } else if lease_lost {
        worsen(Health::Down, "sin lease activo".into());
    }
    if let Some(e) = status["config"]["last_error"].as_str() {
        // «expired» es la propia caducidad del lease: se explica con «Reconectando…», no con un error.
        if !(reconnecting && e == "expired") {
            worsen(Health::Down, format!("configuración: {e}"));
        }
    }
    if let Some(e) = status["sync"]["last_error"].as_str() {
        worsen(Health::Degraded, format!("control plane: {e}"));
    }
    if let Some(e) = status["coordinator"]["last_error"].as_str() {
        worsen(Health::Degraded, format!("coordinator: {e}"));
    }
    if let Some(expiry) = status["server"]["issuer_cert_not_after_unix"].as_i64() {
        let left = expiry.saturating_sub(now);
        if left <= 0 {
            worsen(Health::Down, "El certificado de la red ha caducado".into());
        } else if left <= 14 * 86400 {
            worsen(
                Health::Degraded,
                format!(
                    "El certificado de la red caduca en {} días",
                    (left + 86399) / 86400
                ),
            );
        }
    }
    let peers = status["peers"].as_array().map_or(&[][..], Vec::as_slice);
    if peers
        .iter()
        .any(|p| matches!(p["path"].as_str(), Some("relay-udp" | "relay-tls")))
    {
        worsen(Health::Degraded, String::new());
    }
    let first = |default: &str| why.first().map_or(default, String::as_str).to_owned();
    let text = match health {
        Health::Ok if peers.is_empty() => "Conectado (sin otros dispositivos)".to_owned(),
        Health::Ok => "Conectado".to_owned(),
        Health::Degraded if reconnecting => "Reconectando…".to_owned(),
        Health::Degraded => format!("Degradado: {}", first("algún dispositivo por relay")),
        Health::Down => format!("Sin conexión: {}", first("sin detalle")),
    };
    Assessment {
        health,
        text,
        reasons: why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000;

    fn status(lease: bool, path: &str) -> Value {
        json!({"config": {"lease_active": lease, "last_error": null}, "sync": {"last_error": null},
            "coordinator": {"last_error": null}, "peers": [{"path": path}]})
    }

    #[test]
    fn health_follows_lease_errors_and_paths() {
        for (path, want) in [
            ("direct", Health::Ok),
            ("relay-udp", Health::Degraded),
            ("none", Health::Ok),
            ("probing", Health::Ok),
            ("relay-tls", Health::Degraded),
        ] {
            assert_eq!(
                assess_at(&status(true, path), NOW, None).health,
                want,
                "{path}"
            );
        }
        let a = assess_at(&status(false, "direct"), NOW, Some(NOW - 1000));
        assert_eq!(a.health, Health::Down);
        assert_eq!(a.text, "Sin conexión: sin lease activo");
        assert_eq!(a.level(), "down");
        assert_eq!(a.reasons, ["sin lease activo"]);
        let mut s = status(true, "direct");
        s["sync"]["last_error"] = json!("acceso denegado");
        let a = assess_at(&s, NOW, None);
        assert_eq!(a.health, Health::Degraded);
        assert_eq!(a.text, "Degradado: control plane: acceso denegado");
    }

    #[test]
    fn certificate_warning_boundaries() {
        for seconds in [14 * 86400 + 1, 14 * 86400, 3 * 86400, 1, 0, -1] {
            let mut s = status(true, "direct");
            s["server"] = json!({"issuer_cert_not_after_unix": NOW + seconds});
            let a = assess_at(&s, NOW, None);
            let (health, reasons): (Health, Vec<String>) = match seconds {
                ..=0 => (
                    Health::Down,
                    vec!["El certificado de la red ha caducado".into()],
                ),
                1..=1_209_600 => (
                    Health::Degraded,
                    vec![format!(
                        "El certificado de la red caduca en {} días",
                        (seconds + 86399) / 86400
                    )],
                ),
                _ => (Health::Ok, vec![]),
            };
            assert_eq!((a.health, a.reasons), (health, reasons), "{seconds}");
        }
        for server in [
            Value::Null,
            json!({}),
            json!({"issuer_cert_not_after_unix": null}),
        ] {
            let mut s = status(true, "direct");
            s["server"] = server;
            assert_eq!(assess_at(&s, NOW, None).health, Health::Ok);
        }
    }

    #[test]
    fn lost_lease_is_reconnecting_only_during_grace() {
        let mut s = status(false, "none");
        s["config"]["last_error"] = json!("expired");
        s["sync"]["last_error"] = json!("error de red");
        for since in [NOW, NOW - (LEASE_GRACE_SECS - 1)] {
            let a = assess_at(&s, NOW, Some(since));
            assert_eq!(
                (a.health, a.text.as_str()),
                (Health::Degraded, "Reconectando…")
            );
            assert!(
                a.reasons
                    .iter()
                    .all(|r| r != "sin lease activo" && r != "configuración: expired")
            );
        }
        let a = assess_at(&s, NOW, Some(NOW - LEASE_GRACE_SECS));
        assert_eq!(a.health, Health::Down);
        assert_eq!(a.text, "Sin conexión: sin lease activo");
        let mut s = status(false, "none");
        s["config"]["last_error"] = json!("firma inválida");
        assert_eq!(assess_at(&s, NOW, Some(NOW)).health, Health::Down);
        assert_eq!(
            assess_at(&status(true, "direct"), NOW, Some(NOW - 1000)).health,
            Health::Ok
        );
    }

    #[test]
    fn lost_lease_is_tracked_per_key() {
        let keyed = |lease: bool, key: &str| {
            let mut s = status(lease, "none");
            s["public_key"] = json!(key);
            s
        };
        let s = keyed(false, "tracked-k1");
        assert_eq!(assess_tracking(&s, NOW).text, "Reconectando…");
        assert_eq!(
            assess_tracking(&s, NOW + LEASE_GRACE_SECS).health,
            Health::Down
        );
        assert_eq!(
            assess_tracking(&keyed(false, "tracked-k2"), NOW + LEASE_GRACE_SECS).text,
            "Reconectando…"
        );
        assess_tracking(&keyed(true, "tracked-k1"), NOW + LEASE_GRACE_SECS);
        assert_eq!(
            assess_tracking(&s, NOW + LEASE_GRACE_SECS).text,
            "Reconectando…"
        );
    }

    /// Los mismos casos los recorre `apps/desktop/internal/health`: si los dos cálculos divergen, falla uno.
    #[test]
    fn shared_fixture_cases() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../tests/fixtures/health/cases.json"))
                .unwrap();
        assert!(!cases.is_empty());
        for c in cases {
            let name = c["name"].as_str().unwrap();
            let a = assess_at(
                &c["status"],
                c["now"].as_i64().unwrap(),
                c["lease_lost_since"].as_i64(),
            );
            let want = &c["want"];
            let reasons: Vec<&str> = want["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap())
                .collect();
            assert_eq!(a.level(), want["level"].as_str().unwrap(), "{name}");
            assert_eq!(a.text, want["text"].as_str().unwrap(), "{name}");
            assert_eq!(a.reasons, reasons, "{name}");
        }
    }
}
