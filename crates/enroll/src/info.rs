// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Lo que se puede saber de un código de unión y del estado de una red sin disco ni red.
use atenea_one_crypto::hex;
use atenea_one_identity::anchor_fingerprint;
use atenea_one_identity::join_code::JoinCode;
use serde::Serialize;

pub fn uuid(b: &[u8; 16]) -> String {
    let h = hex::encode(b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

pub fn server_of(url: &str) -> String {
    url.strip_prefix("https://")
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or_default()
        .into()
}

#[derive(Serialize)]
pub struct ConnectivityInfo {
    pub stun_host: String,
    pub relay_ca_sha256: Option<String>,
}

/// Nunca incluye el token del código.
#[derive(Serialize)]
pub struct CodeInfo<'a> {
    pub name: &'a str,
    pub server: String,
    pub network_id: String,
    pub root_fingerprint: String,
    pub has_token: bool,
    /// Lo que el código anuncia para llegar al STUN y al relay (ADR-018); `null` si no lleva bloque.
    pub connectivity: Option<ConnectivityInfo>,
}

pub fn code_info(code: &JoinCode) -> CodeInfo<'_> {
    CodeInfo {
        name: &code.name,
        server: server_of(&code.url),
        network_id: uuid(&code.network_id),
        root_fingerprint: anchor_fingerprint(&code.root_anchor),
        has_token: code.token.is_some(),
        connectivity: code.connectivity.as_ref().map(|c| ConnectivityInfo {
            stun_host: c.stun_host.clone(),
            relay_ca_sha256: c.relay_ca_sha256.as_ref().map(|h| hex::encode(h)),
        }),
    }
}

/// Estado de una red según su socket de estado.
pub enum State {
    Stopped,
    NoConfig,
    Connected,
    Conflict(String),
    Unknown(String),
}

impl State {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Stopped => "detenida",
            Self::NoConfig => "iniciada_sin_configuracion",
            Self::Connected => "conectada",
            Self::Conflict(_) => "conflicto",
            Self::Unknown(_) => "desconocida",
        }
    }
    pub fn text(&self) -> String {
        match self {
            Self::Stopped => "detenida".into(),
            Self::NoConfig => "iniciada, sin configuración".into(),
            Self::Connected => "conectada".into(),
            Self::Conflict(d) => format!("conflicto: {d}"),
            Self::Unknown(d) => format!("desconocida ({d})"),
        }
    }
}

/// Interpreta la respuesta JSON de `status` de un agente que contestó.
pub fn state_from_status(text: &str) -> State {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let cfg = &v["config"];
    if matches!(
        cfg["last_error"].as_str(),
        Some("network_overlap" | "dns_domain_conflict")
    ) {
        State::Conflict(format!(
            "{}: {}",
            cfg["last_error"].as_str().unwrap_or("conflicto"),
            cfg["last_error_detail"]
                .as_str()
                .unwrap_or("solapa con otra red o ruta local")
        ))
    } else if cfg["version"].as_u64().unwrap_or(0) > 0 {
        State::Connected
    } else {
        State::NoConfig
    }
}
