// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Agente HTTP compartido por sync y coordinator: reutiliza las conexiones TLS entre peticiones.
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

static AGENT: Mutex<Option<ureq::Agent>> = Mutex::new(None);

pub(crate) fn agent() -> ureq::Agent {
    AGENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(|| {
            ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(5)))
                .timeout_global(Some(Duration::from_secs(15)))
                // Más que el intervalo de sincronización (60 s) y menos que el corte de HAProxy (90 s).
                .max_idle_age(Duration::from_secs(75))
                .max_redirects(0)
                .http_status_as_error(false)
                .build()
                .into()
        })
        .clone()
}

/// Descarta las conexiones guardadas (cambio de red o despertar).
pub(crate) fn reset() {
    *AGENT.lock().unwrap_or_else(PoisonError::into_inner) = None;
}
