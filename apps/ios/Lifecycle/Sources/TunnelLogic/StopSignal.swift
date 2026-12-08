// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import os

/// Parada pedida por `stopTunnel` mientras `startTunnel` sigue esperando (al motor, o a `setTunnelNetworkSettings`,
/// que cede el control). Sin comprobarla en esos puntos, un arranque que ya devolvió quedaba montando un túnel que
/// el sistema ya había dado por parado.
final class StopSignal: Sendable {
    private let state = OSAllocatedUnfairLock(initialState: false)

    var isRequested: Bool { state.withLock { $0 } }

    func request() { state.withLock { $0 = true } }

    /// Lanza `error` si ya se pidió la parada.
    func throwIfRequested(_ error: @autoclosure () -> Error) throws {
        if isRequested { throw error() }
    }
}
