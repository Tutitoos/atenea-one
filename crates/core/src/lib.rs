#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Motor del agente VPN: dueño de la TUN y de las claves del dispositivo.
//!
//! Es una librería para que lo usen el binario `atenea-one-agent` y, más adelante, los clientes
//! móviles (ADR-035). Solo `run` y `build_info` son públicos.

mod admin;
pub mod build_info;
mod config;
mod coord;
mod engine;
mod http;
mod ipc;
mod names;
mod net;
mod netconf;
mod netwatch;
mod packet;
mod platform;
mod relay;
pub mod run;
mod server;
mod services;
mod state;
mod sync;
#[cfg(all(test, unix))]
mod testutil;
mod versions;

/// Versión del motor; el binario `atenea-one-agent` debe llevar la misma (lo comprueba un test).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub use platform::TunDevice;
/// Estado de red que el motor pide a la app móvil (ADR-035).
pub use platform::mobile::{Network as MobileNetwork, NetworkState};
pub use platform::tun::CHANNEL_DEPTH;
