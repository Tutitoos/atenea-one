// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! TUN L3 sobre un descriptor ya abierto por otro proceso o componente.
//!
//! En Android lo entrega `VpnService.Builder.establish()`: el sistema ya creó la interfaz, así que
//! aquí solo se leen y escriben paquetes IP puros. El descriptor pasa a ser nuestro y se cierra
//! al soltar el `FdTun`.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use tokio::io::unix::AsyncFd;

pub struct FdTun {
    fd: AsyncFd<OwnedFd>,
    name: String,
}

impl FdTun {
    /// Toma posesión de `fd` y lo pone en modo no bloqueante. Debe llamarse dentro de un runtime Tokio.
    pub fn from_fd(name: &str, fd: OwnedFd) -> io::Result<FdTun> {
        set_nonblocking(&fd)?;
        #[allow(unsafe_code)]
        // SAFETY: `OwnedFd` posee un descriptor válido, ya no bloqueante, y AsyncFd lo conserva
        // sin reemplazarlo ni cerrarlo por otra vía.
        let fd = unsafe { AsyncFd::register(fd) }.map_err(io::Error::from)?;
        Ok(FdTun {
            fd,
            name: name.to_owned(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Lee un paquete IP completo.
    pub async fn read_packet(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let mut guard = self.fd.readable().await?;
            #[allow(unsafe_code)]
            // SAFETY: `buf` es un búfer válido de `buf.len()` bytes y el fd está abierto.
            let r = guard.try_io(|inner| {
                let n =
                    unsafe { libc::read(inner.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(n as usize)
                }
            });
            if let Ok(res) = r {
                return res;
            }
        }
    }

    /// Escribe un paquete IP completo.
    pub async fn write_packet(&self, pkt: &[u8]) -> io::Result<usize> {
        loop {
            let mut guard = self.fd.writable().await?;
            #[allow(unsafe_code)]
            // SAFETY: `pkt` es un búfer válido de `pkt.len()` bytes y el fd está abierto.
            let r = guard.try_io(|inner| {
                let n = unsafe { libc::write(inner.as_raw_fd(), pkt.as_ptr().cast(), pkt.len()) };
                if n < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(n as usize)
                }
            });
            if let Ok(res) = r {
                return res;
            }
        }
    }
}

fn set_nonblocking(fd: &OwnedFd) -> io::Result<()> {
    #[allow(unsafe_code)]
    // SAFETY: fcntl sobre un descriptor abierto y propio; no toca memoria.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    #[allow(unsafe_code)]
    // SAFETY: igual que arriba.
    let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::FdTun;
    use std::os::fd::{FromRawFd, OwnedFd};

    /// `socketpair(SOCK_DGRAM)` conserva los límites de cada paquete, como un TUN.
    fn pair() -> (OwnedFd, OwnedFd) {
        let mut fds = [0; 2];
        #[allow(unsafe_code)]
        // SAFETY: `fds` tiene sitio para dos descriptores; ambos quedan propiedad de `OwnedFd`.
        let rc = unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, fds.as_mut_ptr()) };
        assert_eq!(rc, 0);
        #[allow(unsafe_code)]
        // SAFETY: socketpair devolvió dos descriptores válidos que nadie más posee.
        unsafe {
            (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
        }
    }

    #[tokio::test]
    async fn fd_tun_roundtrips_packets_over_a_socketpair() {
        let (a, b) = pair();
        let tun = FdTun::from_fd("tun0", a).unwrap();
        let peer = FdTun::from_fd("peer", b).unwrap();
        assert_eq!(tun.name(), "tun0");
        assert_eq!(peer.write_packet(&[1, 2, 3]).await.unwrap(), 3);
        assert_eq!(peer.write_packet(&[9; 40]).await.unwrap(), 40);
        let mut buf = [0u8; 64];
        let n = tun.read_packet(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &[1, 2, 3]);
        let n = tun.read_packet(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &[9; 40][..]);
        tun.write_packet(&[7, 7]).await.unwrap();
        let n = peer.read_packet(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &[7, 7]);
    }
}
