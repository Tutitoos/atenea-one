// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Backend de Android e iOS (ADR-035): no toca el sistema, solo anota lo que el agente pide.
//!
//! En móvil la app nativa es quien configura la VPN (`VpnService.Builder`, `NEPacketTunnelNetworkSettings`),
//! y lo hace con direcciones, rutas, DNS y MTU que ya conoce el motor. Este módulo los acumula y la
//! app los lee con [`Network::snapshot`]. No ejecuta procesos ni lee el estado del host.
use super::HostNetwork;
use atenea_one_identity::{AdvertisedRoute, DnsConfig, Prefix};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Lo que el motor quiere que la app aplique.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkState {
    pub addrs: Vec<(IpAddr, u8)>,
    pub routes: Vec<String>,
    pub dns: Option<DnsConfig>,
    pub mtu: usize,
}

#[derive(Default)]
pub struct Binaries;

/// Clonarlo comparte el estado: el motor guarda una copia y la app consulta otra.
#[derive(Clone, Default)]
pub struct Network {
    state: Arc<Mutex<NetworkState>>,
    /// Prefijos de las redes locales del teléfono (Wi-Fi, datos), que solo conoce la capa nativa. Aparte de
    /// `state`: `cleanup` no los borra, son del entorno y no de la VPN.
    host_routes: Arc<Mutex<Vec<Prefix>>>,
    /// Sube con cada cambio de `host_routes`: el motor vuelve a aplicar la configuración sin esperar a otra.
    host_generation: Arc<AtomicU64>,
}

impl Network {
    pub fn new(_interface: String, _bins: Binaries) -> Self {
        Self::default()
    }

    pub fn ensure_available() -> Result<(), String> {
        Ok(())
    }

    /// Copia del estado actual; el cierre del `Mutex` es breve y nunca espera a la E/S.
    #[allow(dead_code)] // lo lee `atenea-one-mobile` (ADR-035)
    pub fn snapshot(&self) -> NetworkState {
        self.lock().clone()
    }

    /// La app entrega los prefijos de las redes locales del teléfono; sirven para que una ruta aprobada que
    /// solape una LAN local quede en `conflict` y no la tape (igual que en escritorio). Un conjunto distinto del
    /// anterior hace que el motor reaplique la configuración vigente; repetir el mismo no hace nada.
    pub fn set_host_routes(&self, mut routes: Vec<Prefix>) {
        routes.sort_by_key(|p| (p.addr, p.len));
        routes.dedup();
        let mut current = self.host_routes.lock().unwrap_or_else(|e| e.into_inner());
        if *current != routes {
            *current = routes;
            self.host_generation.fetch_add(1, Ordering::Release);
        }
    }

    fn lock(&self) -> MutexGuard<'_, NetworkState> {
        // El estado es un valor simple: tras un pánico en otro hilo sigue siendo coherente.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl HostNetwork for Network {
    fn supports_subnet_routing(&self) -> bool {
        false
    }
    fn configure_link(&self, mtu: usize, addrs: &[(IpAddr, u8)]) -> Result<(), String> {
        let mut s = self.lock();
        s.mtu = mtu;
        s.addrs = addrs.to_vec();
        Ok(())
    }
    fn existing_routes(&self) -> Result<Vec<Prefix>, String> {
        Ok(self
            .host_routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }
    fn existing_routes_generation(&self) -> u64 {
        self.host_generation.load(Ordering::Acquire)
    }
    fn tunnel_routes(&self) -> Result<Vec<Prefix>, String> {
        Ok(Vec::new())
    }
    fn add_route(&self, prefix: &str) -> Result<(), String> {
        let mut s = self.lock();
        if !s.routes.iter().any(|r| r == prefix) {
            s.routes.push(prefix.to_owned());
        }
        Ok(())
    }
    fn remove_route(&self, prefix: &str) -> Result<(), String> {
        self.lock().routes.retain(|r| r != prefix);
        Ok(())
    }
    fn set_dns(&self, dns: &DnsConfig) -> Result<(), String> {
        self.lock().dns = Some(dns.clone());
        Ok(())
    }
    fn clear_dns(&self) -> Result<(), String> {
        self.lock().dns = None;
        Ok(())
    }
    fn set_snat(&self, _routes: &[AdvertisedRoute], _replace: bool) -> Result<(), String> {
        Err("subnet routing unsupported on mobile".into())
    }
    fn cleanup(&self) -> Result<(), String> {
        // La app desmonta la VPN; no queda nada del sistema que limpiar.
        *self.lock() = NetworkState::default();
        Ok(())
    }
    fn forwarding(&self, _ipv6: bool) -> bool {
        false
    }
    async fn local_addrs(&self, _port: u16) -> Vec<SocketAddr> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn host() -> Network {
        Network::new("atenea-one0".into(), Binaries)
    }

    #[test]
    fn mobile_collects_link_routes_and_dns() {
        let h = host();
        let ip = IpAddr::V4(Ipv4Addr::new(10, 1, 0, 2));
        let dns = DnsConfig {
            servers: vec![IpAddr::V4(Ipv4Addr::new(10, 1, 0, 1))],
            domains: vec!["atenea-one.lan".into()],
        };
        h.configure_link(1280, &[(ip, 32)]).unwrap();
        h.add_route("10.1.0.0/24").unwrap();
        h.add_route("10.1.0.0/24").unwrap(); // idempotente
        h.set_dns(&dns).unwrap();
        assert_eq!(
            h.snapshot(),
            NetworkState {
                addrs: vec![(ip, 32)],
                routes: vec!["10.1.0.0/24".into()],
                dns: Some(dns),
                mtu: 1280,
            }
        );
    }

    #[test]
    fn mobile_local_routes_change_generation_only_when_the_set_changes() {
        let h = host();
        let p = |text: &str| {
            let (addr, len) = text.split_once('/').unwrap();
            Prefix {
                addr: addr.parse().unwrap(),
                len: len.parse().unwrap(),
            }
        };
        assert_eq!(h.existing_routes_generation(), 0);
        h.set_host_routes(vec![p("10.0.0.0/24"), p("fd00::/64")]);
        assert_eq!(h.existing_routes_generation(), 1);
        h.set_host_routes(vec![p("fd00::/64"), p("10.0.0.0/24"), p("10.0.0.0/24")]);
        assert_eq!(h.existing_routes_generation(), 1, "mismo conjunto");
        h.set_host_routes(Vec::new());
        assert_eq!(h.existing_routes_generation(), 2);
        assert!(h.existing_routes().unwrap().is_empty());
    }

    #[test]
    fn mobile_remove_route_and_clear_dns_reset_state() {
        let h = host();
        h.add_route("10.1.0.0/24").unwrap();
        h.add_route("10.2.0.0/24").unwrap();
        h.set_dns(&DnsConfig::default()).unwrap();
        h.remove_route("10.1.0.0/24").unwrap();
        h.remove_route("10.9.0.0/24").unwrap(); // ausente: no falla
        h.clear_dns().unwrap();
        let s = h.snapshot();
        assert_eq!(s.routes, vec!["10.2.0.0/24".to_string()]);
        assert_eq!(s.dns, None);
    }

    #[test]
    fn mobile_rejects_subnet_routing() {
        let h = host();
        assert!(!h.supports_subnet_routing());
        let err = h.set_snat(&[], true).unwrap_err();
        assert!(err.contains("mobile"));
    }

    #[test]
    fn mobile_clone_shares_state_and_cleanup_resets_it() {
        let h = host();
        let app_side = h.clone();
        h.add_route("10.1.0.0/24").unwrap();
        assert_eq!(app_side.snapshot().routes.len(), 1);
        h.cleanup().unwrap();
        assert_eq!(app_side.snapshot(), NetworkState::default());
    }

    #[test]
    fn mobile_host_routes_come_from_the_app_and_survive_cleanup() {
        let h = host();
        let lan = Prefix {
            addr: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 0)),
            len: 24,
        };
        h.clone().set_host_routes(vec![lan.clone()]);
        assert_eq!(h.existing_routes().unwrap(), vec![lan.clone()]);
        h.cleanup().unwrap();
        assert_eq!(h.existing_routes().unwrap(), vec![lan]);
    }

    #[tokio::test]
    async fn mobile_reports_no_host_state() {
        let h = host();
        assert!(Network::ensure_available().is_ok());
        assert!(h.existing_routes().unwrap().is_empty());
        assert!(h.tunnel_routes().unwrap().is_empty());
        assert!(!h.forwarding(false) && !h.forwarding(true));
        assert!(h.local_addrs(1).await.is_empty());
    }
}
