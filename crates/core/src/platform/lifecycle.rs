// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Solicitud de parada del host; la limpieza pertenece al bucle compartido.

use std::io;
#[cfg(unix)]
use tokio::signal::unix::{Signal, SignalKind, signal};

#[cfg(unix)]
pub struct Lifecycle {
    term: Signal,
    int: Signal,
    /// Solo con terminal: cerrarla es una parada; sin ella (`nohup`, servicio) SIGHUP conserva su disposición.
    hup: Option<Signal>,
}

#[cfg(windows)]
pub struct Lifecycle {
    interrupt: tokio::signal::windows::CtrlC,
    brk: tokio::signal::windows::CtrlBreak,
    close: tokio::signal::windows::CtrlClose,
    shutdown: tokio::signal::windows::CtrlShutdown,
    stop: tokio::sync::watch::Receiver<bool>,
}

#[cfg(not(any(unix, windows)))]
pub enum Lifecycle {}

impl Lifecycle {
    /// Registra las señales antes de entrar en el bucle de E/S.
    pub fn new() -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::io::IsTerminal;
            Ok(Self {
                term: signal(SignalKind::terminate())?,
                int: signal(SignalKind::interrupt())?,
                hup: if io::stdin().is_terminal() {
                    Some(signal(SignalKind::hangup())?)
                } else {
                    None
                },
            })
        }
        #[cfg(windows)]
        {
            Ok(Self {
                interrupt: tokio::signal::windows::ctrl_c()?,
                brk: tokio::signal::windows::ctrl_break()?,
                close: tokio::signal::windows::ctrl_close()?,
                shutdown: tokio::signal::windows::ctrl_shutdown()?,
                stop: super::service::stop_receiver(),
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "ciclo de vida: backend de {} pendiente de implementación",
                    std::env::consts::OS,
                ),
            ))
        }
    }

    /// Espera SIGTERM, SIGINT o (con terminal) SIGHUP en Unix; se puede cancelar dentro de `select!`.
    pub async fn wait(&mut self) {
        #[cfg(unix)]
        tokio::select! {
            _ = self.term.recv() => {},
            _ = self.int.recv() => {},
            () = async {
                match self.hup.as_mut() {
                    Some(hup) => { hup.recv().await; }
                    None => std::future::pending().await,
                }
            } => {},
        }
        #[cfg(windows)]
        {
            if *self.stop.borrow_and_update() {
                return;
            }
            tokio::select! {
                _ = self.interrupt.recv() => {},
                _ = self.brk.recv() => {},
                _ = self.close.recv() => {},
                _ = self.shutdown.recv() => {},
                _ = self.stop.changed() => {},
            }
        }
        #[cfg(not(any(unix, windows)))]
        match *self {}
    }
}

#[cfg(all(test, not(any(unix, windows))))]
mod tests {
    use super::Lifecycle;
    use std::io;

    #[test]
    fn unsupported_platform_has_no_lifecycle() {
        let err = Lifecycle::new()
            .err()
            .expect("sin backend de ciclo de vida");
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert!(err.to_string().contains(std::env::consts::OS));
    }
}
