// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Foundation
// `NEVPNConnection` y el iterador de notificaciones no son `Sendable`; las usa una sola tarea cada vez.
@preconcurrency import NetworkExtension

/// Avisos de cambio de estado de una conexión. El iterador no es `Sendable` y se crea fuera de la tarea que lo consume
/// (para no perder avisos); pasa a esa única tarea y no se vuelve a usar fuera de ella.
private struct StatusChanges: @unchecked Sendable {
    let iterator: NotificationCenter.Notifications.Iterator
    init(_ connection: NEVPNConnection) {
        iterator = NotificationCenter.default.notifications(named: .NEVPNStatusDidChange, object: connection).makeAsyncIterator()
    }
}

/// Enciende y apaga el túnel de una red unida. La app no arranca el motor (ADR-035): entrega la red al
/// proveedor de la extensión, que la lee con `networkStartConfig` y arranca `atenea-one-mobile` allí.
enum TunnelControl {
    static func up(root: String, network: String) async throws {
        // Falla con el texto del núcleo si la red no existe, antes de tocar los ajustes de VPN.
        _ = try networkStartConfig(root: root, network: network)
        let existing = try await ownManager()
        if let existing {
            let active = (existing.protocolConfiguration as? NETunnelProviderProtocol)?.providerConfiguration?["network"] as? String
            switch ConnectPlan.decide(state: VPNState(existing.connection.status), active: active, wanted: network) {
            case .done:
                return
            case .waitCurrent:
                return try await connect(existing.connection, start: false)
            case .otherNetwork:
                throw ConnectError(message: "Ya hay otra red conectada: desconéctala antes de conectar esta.")
            case .waitStopped:
                try await waitStopped(existing.connection)
            case .start:
                break
            }
        }
        let manager = existing ?? NETunnelProviderManager()
        let proto = NETunnelProviderProtocol()
        proto.providerBundleIdentifier = tunnelBundleId
        proto.serverAddress = "atenea-one"
        proto.providerConfiguration = ["network": network]
        manager.protocolConfiguration = proto
        manager.localizedDescription = "Atenea"
        manager.isEnabled = true
        try await manager.saveToPreferences()
        try await manager.loadFromPreferences()
        try await connect(manager.connection, start: true)
    }

    static func down() async throws {
        try await ownManager()?.connection.stopVPNTunnel()
    }

    /// Pide al proveedor de la extensión cinco ecos al par y devuelve el resumen en JSON.
    static func ping(address: String) async throws -> String {
        guard let session = try await ownManager()?.connection as? NETunnelProviderSession,
              session.status == .connected
        else { throw PingError(message: "Conecta la red para probar la conexión.") }
        let reply: Data? = try await withCheckedThrowingContinuation { cont in
            do {
                try session.sendProviderMessage(Data(address.utf8)) { cont.resume(returning: $0) }
            } catch {
                cont.resume(throwing: error)
            }
        }
        guard let reply, let object = try JSONSerialization.jsonObject(with: reply) as? [String: String] else {
            throw PingError(message: "La extensión no respondió.")
        }
        if let text = object["ok"] { return text }
        throw PingError(message: object["error"] ?? "La operación falló.")
    }

    /// Espera a que conecte la red: la que arranca aquí (`start`) o la que ya estaba conectando. `startVPNTunnel` vuelve
    /// antes de que el proveedor arranque: sin esta espera, un fallo del motor nunca llega a la app.
    private static func connect(_ connection: NEVPNConnection, start: Bool) async throws {
        // El iterador se crea antes de arrancar: así no se pierde ningún cambio de estado.
        let changes = StatusChanges(connection)
        if start { try connection.startVPNTunnel() }
        try await within(60, "El túnel no ha conectado en 60 s.") { [changes] in
            let changes = changes.iterator
            // Se mira el estado actual en cada aviso, no el que trae: un fallo rápido puede llegar sin dejar ver
            // «conectando». Sin arrancar aquí, la red ya estaba conectando y su estado actual cuenta.
            var changed = !start
            while true {
                switch ConnectOutcome.of(VPNState(connection.status), changed: changed) {
                case .some(.connected):
                    return
                case .some(.failed):
                    throw ConnectError(message: await lastDisconnectMessage(connection))
                case .none:
                    break
                }
                guard await changes.next() != nil else { break }
                changed = true
            }
            throw ConnectError(message: "El túnel no ha conectado.")
        }
    }

    /// Espera a que termine una desconexión en curso antes de arrancar otra vez.
    private static func waitStopped(_ connection: NEVPNConnection) async throws {
        let changes = StatusChanges(connection)
        try await within(30, "La red anterior no ha terminado de desconectarse.") { [changes] in
            let changes = changes.iterator
            repeat {
                if connection.status == .disconnected || connection.status == .invalid { return }
            } while await changes.next() != nil
        }
    }

    /// Ejecuta `body` con un plazo de `seconds`; si vence, falla con `message`.
    private static func within(_ seconds: UInt64, _ message: String, _ body: @escaping @Sendable () async throws -> Void) async throws {
        try await withThrowingTaskGroup(of: Void.self) { group in
            group.addTask(operation: body)
            group.addTask {
                // Cancelada cuando `body` ya terminó: no es un error.
                do { try await Task.sleep(nanoseconds: seconds * 1_000_000_000) } catch { return }
                throw ConnectError(message: message)
            }
            _ = try await group.next()
            group.cancelAll()
        }
    }

    /// El motivo de la última desconexión, en el texto que ve el usuario.
    private static func lastDisconnectMessage(_ connection: NEVPNConnection) async -> String {
        let error = await withCheckedContinuation { (cont: CheckedContinuation<Error?, Never>) in
            connection.fetchLastDisconnectError { cont.resume(returning: $0) }
        }
        return error?.localizedDescription ?? "El túnel no ha podido conectar."
    }

    private static var tunnelBundleId: String? {
        Bundle.main.object(forInfoDictionaryKey: "AteneaOneTunnelBundleId") as? String
    }

    /// El gestor de Atenea en los ajustes del sistema, si ya existe.
    private static func ownManager() async throws -> NETunnelProviderManager? {
        try await NETunnelProviderManager.loadAllFromPreferences().first {
            ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == tunnelBundleId
        }
    }
}

extension VPNState {
    init(_ status: NEVPNStatus) {
        switch status {
        case .invalid: self = .invalid
        case .disconnected: self = .disconnected
        case .connecting: self = .connecting
        case .connected: self = .connected
        case .reasserting: self = .reasserting
        case .disconnecting: self = .disconnecting
        @unknown default: self = .invalid
        }
    }
}

struct PingError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

struct ConnectError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}
