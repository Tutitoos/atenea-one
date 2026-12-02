// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Dispositivo L3: recibe y envía paquetes IP puros, sin cabecera de plataforma.

use std::io;
#[cfg(unix)]
use std::os::fd::OwnedFd;
use tokio::sync::{
    Mutex,
    mpsc::{Receiver, Sender, error::TrySendError},
};

/// Capacidad de los canales de un TUN por canales; la fija quien los crea.
#[allow(dead_code)] // lo usa `atenea-mobile` (ADR-035)
pub const CHANNEL_DEPTH: usize = 256;

/// Dispositivo L3. Hay tres orígenes: el adaptador nativo del sistema, un descriptor ya abierto
/// (Android `VpnService`) o un par de canales (iOS `NEPacketTunnelProvider`, y pruebas).
pub struct TunDevice {
    inner: Inner,
}

#[allow(dead_code)] // `Fd` y `Channels` solo los construye el cliente móvil (ADR-035)
enum Inner {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    Native(atenea_tunnel::Tun),
    #[cfg(unix)]
    Fd(atenea_tunnel::FdTun),
    Channels {
        name: String,
        rx: Mutex<Receiver<Vec<u8>>>,
        tx: Sender<Vec<u8>>,
    },
}

impl TunDevice {
    /// Abre el adaptador dentro del runtime Tokio. En Windows su GUID es el UUID de la red (ADR-017 §3).
    pub fn open(name: &str, network: [u8; 16]) -> io::Result<Self> {
        #[cfg(target_os = "windows")]
        {
            atenea_tunnel::Tun::create_with_guid(name, network).map(|t| Self {
                inner: Inner::Native(t),
            })
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let _ = network;
            atenea_tunnel::Tun::create(name).map(|t| Self {
                inner: Inner::Native(t),
            })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = (name, network);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "TUN: backend de {} pendiente de implementación",
                    std::env::consts::OS
                ),
            ))
        }
    }

    /// Usa un descriptor ya abierto (lo entrega `VpnService` en Android). Pasa a ser nuestro.
    #[allow(dead_code)]
    #[cfg(unix)]
    pub fn from_fd(name: &str, fd: OwnedFd) -> io::Result<Self> {
        atenea_tunnel::FdTun::from_fd(name, fd).map(|t| Self {
            inner: Inner::Fd(t),
        })
    }

    /// Usa dos canales acotados: `rx` trae los paquetes que salen de la app y `tx` lleva los que
    /// entran. Si `tx` está lleno, `send` descarta el paquete en vez de esperar o crecer.
    #[allow(dead_code)]
    pub fn from_channels(name: &str, rx: Receiver<Vec<u8>>, tx: Sender<Vec<u8>>) -> Self {
        Self {
            inner: Inner::Channels {
                name: name.to_owned(),
                rx: Mutex::new(rx),
                tx,
            },
        }
    }

    pub fn name(&self) -> &str {
        match &self.inner {
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
            Inner::Native(t) => t.name(),
            #[cfg(unix)]
            Inner::Fd(t) => t.name(),
            Inner::Channels { name, .. } => name,
        }
    }

    /// Recibe un paquete IP completo; no incluye cabecera PI ni de familia. Con canales, un
    /// paquete mayor que `buf` se trunca, como la lectura de un TUN.
    pub async fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        match &self.inner {
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
            Inner::Native(t) => t.read_packet(buf).await,
            #[cfg(unix)]
            Inner::Fd(t) => t.read_packet(buf).await,
            Inner::Channels { rx, .. } => {
                let pkt = rx
                    .lock()
                    .await
                    .recv()
                    .await
                    .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
                let n = pkt.len().min(buf.len());
                buf[..n].copy_from_slice(&pkt[..n]);
                Ok(n)
            }
        }
    }

    /// Envía un paquete IP completo, sin añadir cabeceras de plataforma.
    pub async fn send(&self, packet: &[u8]) -> io::Result<usize> {
        match &self.inner {
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
            Inner::Native(t) => t.write_packet(packet).await,
            #[cfg(unix)]
            Inner::Fd(t) => t.write_packet(packet).await,
            Inner::Channels { tx, .. } => match tx.try_send(packet.to_vec()) {
                Ok(()) | Err(TrySendError::Full(_)) => Ok(packet.len()),
                Err(TrySendError::Closed(_)) => Err(io::ErrorKind::BrokenPipe.into()),
            },
        }
    }
}

#[cfg(test)]
mod channel_tests {
    use super::TunDevice;
    use std::io;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn channel_tun_roundtrips_packets() {
        let (in_tx, in_rx) = mpsc::channel(4);
        let (out_tx, mut out_rx) = mpsc::channel(4);
        let tun = TunDevice::from_channels("tun0", in_rx, out_tx);
        assert_eq!(tun.name(), "tun0");
        in_tx.send(vec![1, 2, 3, 4]).await.unwrap();
        let mut buf = [0u8; 16];
        let n = tun.recv(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &[1, 2, 3, 4]);
        assert_eq!(tun.send(&[9, 8]).await.unwrap(), 2);
        assert_eq!(out_rx.recv().await.unwrap(), vec![9, 8]);
    }

    #[tokio::test]
    async fn channel_tun_recv_reports_closed_when_sender_dropped() {
        let (in_tx, in_rx) = mpsc::channel(1);
        let (out_tx, _out_rx) = mpsc::channel(1);
        let tun = TunDevice::from_channels("tun0", in_rx, out_tx);
        drop(in_tx);
        let err = tun.recv(&mut [0u8; 8]).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }

    #[tokio::test]
    async fn channel_tun_drops_instead_of_growing_when_full() {
        let (_in_tx, in_rx) = mpsc::channel(1);
        let (out_tx, out_rx) = mpsc::channel(1);
        let tun = TunDevice::from_channels("tun0", in_rx, out_tx.clone());
        assert_eq!(tun.send(&[1]).await.unwrap(), 1);
        assert_eq!(tun.send(&[2]).await.unwrap(), 1);
        assert_eq!(out_tx.capacity(), 0);
        drop(out_rx);
        let err = tun.send(&[3]).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }

    #[tokio::test]
    async fn channel_tun_truncates_a_packet_larger_than_the_buffer() {
        let (in_tx, in_rx) = mpsc::channel(1);
        let (out_tx, _out_rx) = mpsc::channel(1);
        let tun = TunDevice::from_channels("tun0", in_rx, out_tx);
        in_tx.send(vec![5; 10]).await.unwrap();
        let mut buf = [0u8; 4];
        assert_eq!(tun.recv(&mut buf).await.unwrap(), 4);
    }
}

#[cfg(all(
    test,
    not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
))]
mod tests {
    use super::TunDevice;
    use std::io;

    #[test]
    fn unsupported_platform_has_no_tun_device() {
        let err = TunDevice::open("atenea0", [0; 16])
            .err()
            .expect("sin backend TUN");
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert!(err.to_string().contains(std::env::consts::OS));
    }
}
