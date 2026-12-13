// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0

/// Estado de la VPN del sistema (`NEVPNStatus`) sin NetworkExtension, para decidir con `swift test`.
enum VPNState: Sendable {
    case invalid, disconnected, connecting, connected, reasserting, disconnecting
}

/// Qué hace la app al pedir una red, según el estado de su VPN. Se decide antes de tocar los ajustes: reescribir la red
/// de un túnel activo y arrancarlo no lo cambia, y `startVPNTunnel` sobre un túnel ya activo no avisa de nada.
enum ConnectPlan: Equatable, Sendable {
    /// La misma red ya está conectada.
    case done
    /// La misma red está conectando: se espera su resultado sin arrancar otra vez.
    case waitCurrent
    /// Se está desconectando: se espera a que termine y se arranca.
    case waitStopped
    case start
    /// Otra red está activa: un solo túnel a la vez, como en Android.
    case otherNetwork

    static func decide(state: VPNState, active: String?, wanted: String) -> ConnectPlan {
        switch state {
        case .connected:
            return active == wanted ? .done : .otherNetwork
        case .connecting, .reasserting:
            return active == wanted ? .waitCurrent : .otherNetwork
        case .disconnecting:
            return .waitStopped
        case .invalid, .disconnected:
            return .start
        }
    }
}

/// Resultado de un arranque visto en `state`.
enum ConnectOutcome: Equatable, Sendable {
    case connected, failed

    /// `changed`: llegó un aviso de cambio desde que se pidió el arranque, que siempre parte de desconectada. Sin aviso,
    /// «desconectada» es aún el estado previo; con él, es un fallo aunque no se llegara a ver «conectando».
    static func of(_ state: VPNState, changed: Bool) -> ConnectOutcome? {
        switch state {
        case .connected:
            return .connected
        case .disconnected, .invalid:
            return changed ? .failed : nil
        case .connecting, .reasserting, .disconnecting:
            return nil
        }
    }
}
