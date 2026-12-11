// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

/// Sesión del motor y sus canales, guardados bajo el cerrojo del proveedor. Aquí vive la decisión de adoptar o
/// parar, sin cerrojo ni NetworkExtension, para probarla con `swift test`.
///
/// `stopTunnel` marca la parada y se lleva la sesión que ya exista. Un arranque que termina después no la adopta y
/// debe parar la suya: así el motor nunca queda vivo sin que nadie lo conozca.
struct SessionSlot<Engine: Sendable, Channels: Sendable>: Sendable {
    private(set) var engine: Engine?
    private(set) var channels: Channels?
    private var stopRequested = false

    /// `false` si la parada ya llegó: la sesión no se guarda y el llamador debe pararla.
    mutating func adopt(_ engine: Engine, _ channels: Channels) -> Bool {
        guard !stopRequested else { return false }
        self.engine = engine
        self.channels = channels
        return true
    }

    /// Marca la parada y devuelve la sesión que hay que parar. Se conserva hasta `release`, para que un fallo de
    /// parada no la suelte.
    mutating func requestStop() -> Engine? {
        stopRequested = true
        return engine
    }

    /// Suelta la sesión una vez el motor ha parado.
    mutating func release() {
        engine = nil
        channels = nil
    }
}
