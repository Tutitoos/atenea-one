// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Foundation
import NetworkExtension

/// Enciende y apaga el túnel de una red unida. La app no arranca el motor (ADR-035): entrega la red al
/// proveedor de la extensión, que la lee con `networkStartConfig` y arranca `atenea-mobile` allí.
enum TunnelControl {
    static func up(root: String, network: String) async throws {
        // Falla con el texto del núcleo si la red no existe, antes de tocar los ajustes de VPN.
        _ = try networkStartConfig(root: root, network: network)
        let manager = try await ownManager() ?? NETunnelProviderManager()
        let proto = NETunnelProviderProtocol()
        proto.providerBundleIdentifier = tunnelBundleId
        proto.serverAddress = "atenea"
        proto.providerConfiguration = ["network": network]
        manager.protocolConfiguration = proto
        manager.localizedDescription = "Atenea"
        manager.isEnabled = true
        try await manager.saveToPreferences()
        try await manager.loadFromPreferences()
        try await connect(manager.connection)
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

    /// Arranca el túnel y espera a que conecte. `startVPNTunnel` vuelve antes de que el proveedor arranque: sin esta
    /// espera, un fallo del motor nunca llega a la app. Se suscribe antes de arrancar para no perder ningún cambio.
    private static func connect(_ connection: NEVPNConnection) async throws {
        // El iterador se crea antes de arrancar: así no se pierde ningún cambio de estado.
        let changes = NotificationCenter.default.notifications(named: .NEVPNStatusDidChange, object: connection).makeAsyncIterator()
        try connection.startVPNTunnel()
        try await withThrowingTaskGroup(of: Void.self) { group in
            group.addTask { [changes] in
                var changes = changes
                // Un «desconectado» sin «conectando» antes es el estado anterior, que llega tarde: no cuenta.
                var connecting = false
                while await changes.next() != nil {
                    switch connection.status {
                    case .connected:
                        return
                    case .connecting, .reasserting:
                        connecting = true
                    case .disconnected where connecting, .invalid:
                        throw ConnectError(message: await lastDisconnectMessage(connection))
                    default:
                        break
                    }
                }
                throw ConnectError(message: "El túnel no ha conectado.")
            }
            group.addTask {
                // Cancelada cuando ya conectó o falló: no es un error.
                do { try await Task.sleep(nanoseconds: 60_000_000_000) } catch { return }
                throw ConnectError(message: "El túnel no ha conectado en 60 s.")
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
        Bundle.main.object(forInfoDictionaryKey: "AteneaTunnelBundleId") as? String
    }

    /// El gestor de Atenea en los ajustes del sistema, si ya existe.
    private static func ownManager() async throws -> NETunnelProviderManager? {
        try await NETunnelProviderManager.loadAllFromPreferences().first {
            ($0.protocolConfiguration as? NETunnelProviderProtocol)?.providerBundleIdentifier == tunnelBundleId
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
