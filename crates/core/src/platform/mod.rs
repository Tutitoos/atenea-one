// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Integración con el host; la política de red permanece en `netconf`.
use atenea_one_identity::{AdvertisedRoute, DnsConfig, Prefix};
use std::net::{IpAddr, SocketAddr};

pub mod lifecycle;
#[cfg(any(target_os = "linux", all(test, unix)))]
pub mod linux;
#[cfg(any(unix, target_os = "windows"))]
pub mod local_ipc;
#[cfg(any(target_os = "macos", all(test, unix)))]
pub mod macos;
pub mod mobile;
pub mod private_files;
// Aparte de `private_files.rs`: la CLI lo incluye con `#[path]` junto con sus tests, y estos instalan una
// clave de almacenamiento que es global al proceso y la CLI no debe heredar.
#[cfg(all(test, unix))]
mod private_files_sealed_tests;
#[cfg(target_os = "windows")]
pub mod service;
pub mod tun;
#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android",
    target_os = "ios"
)))]
pub mod unsupported;
#[cfg(any(target_os = "windows", test))]
pub mod windows;
pub use lifecycle::Lifecycle;
#[cfg(target_os = "linux")]
pub use linux::Network as Platform;
#[cfg(any(unix, target_os = "windows"))]
pub use local_ipc::LocalIpc;
#[cfg(target_os = "macos")]
pub use macos::Network as Platform;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::Network as Platform;
pub use tun::TunDevice;
#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_os = "android",
    target_os = "ios"
)))]
pub use unsupported::Network as Platform;
#[cfg(target_os = "windows")]
pub use windows::Network as Platform;

/// El identificador del enlace pertenece al backend (nombre Unix o índice/LUID Windows).
pub(crate) trait HostNetwork {
    fn supports_subnet_routing(&self) -> bool;
    fn configure_link(&self, mtu: usize, addrs: &[(IpAddr, u8)]) -> Result<(), String>;
    /// Rutas no predeterminadas de otros enlaces, para comprobar conflictos.
    fn existing_routes(&self) -> Result<Vec<Prefix>, String>;
    /// Cambia cuando el backend sabe que `existing_routes` cambió sin que lo pida el agente (móvil). Los demás lo
    /// leen del sistema en cada aplicación y no avisan.
    fn existing_routes_generation(&self) -> u64 {
        0
    }
    /// Rutas no predeterminadas que salen por otro túnel del host (otra red Atenea, VPN), no por
    /// una interfaz física. Solo lectura.
    fn tunnel_routes(&self) -> Result<Vec<Prefix>, String>;
    fn add_route(&self, prefix: &str) -> Result<(), String>;
    fn remove_route(&self, prefix: &str) -> Result<(), String>;
    /// Solo lectura; un error impide aplicar la configuración.
    fn dns_domain_conflict(&self, _: &DnsConfig) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set_dns(&self, dns: &DnsConfig) -> Result<(), String>;
    fn clear_dns(&self) -> Result<(), String>;
    fn set_snat(&self, routes: &[AdvertisedRoute], replace: bool) -> Result<(), String>;
    /// `Some(false)` si el SNAT que el agente instaló ya no existe (otro lo quitó). `None`: no se puede saber o no aplica.
    /// Solo lectura.
    fn snat_present(&self) -> Option<bool> {
        None
    }
    fn cleanup(&self) -> Result<(), String>;
    fn forwarding(&self, ipv6: bool) -> bool;
    async fn local_addrs(&self, port: u16) -> Vec<SocketAddr>;
    /// Direcciones locales de los sockets TCP en escucha (sin procesos ni usuarios). Solo lectura.
    async fn listening_tcp(&self) -> Result<Vec<SocketAddr>, String> {
        Ok(Vec::new())
    }
}
