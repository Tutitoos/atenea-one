// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
// Capacitor aún no anota `Sendable` en `CAPPlugin` ni `CAPPluginCall`; el plugin los usa desde su cola global.
@preconcurrency import Capacitor
import Foundation
import UIKit
import UserNotifications

// Capacitor documenta que una llamada se resuelve o rechaza desde cualquier hilo, pero no la marca `Sendable`.
extension CAPPluginCall: @retroactive @unchecked Sendable {}

/// Puente de la SPA (ADR-036): `call({cmd, args})` es la misma orden que el escritorio manda a Go, y la resuelve
/// el núcleo Rust (`atenea-one-mobile`) por UniFFI. Las respuestas son el texto JSON que la SPA ya valida; los
/// errores, el texto que se muestra al usuario. El motor no corre aquí: lo arranca la extensión del túnel.
@objc(AteneaOnePlugin)
// El plugin no guarda estado mutable: sus métodos solo leen constantes y usan la llamada que reciben.
public class AteneaOnePlugin: CAPPlugin, CAPBridgedPlugin, @unchecked Sendable {
    public let identifier = "AteneaOnePlugin"
    public let jsName = "AteneaOne"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "call", returnType: CAPPluginReturnPromise),
    ]

    @objc func call(_ call: CAPPluginCall) {
        guard let cmd = call.getString("cmd") else {
            call.reject("Operación desconocida.")
            return
        }
        let args = call.getObject("args") ?? [:]
        // El núcleo hace E/S y red: fuera del hilo del bridge, como el plugin de Android.
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                try self.dispatch(call, cmd: cmd, args: args)
            } catch {
                call.reject(Self.userText(error))
            }
        }
    }

    private func dispatch(_ call: CAPPluginCall, cmd: String, args: JSObject) throws {
        // Antes de nada: sin la clave de almacenamiento el núcleo se niega a tocar claves privadas.
        try StorageKey.ensure(root: try Self.appRoot())
        switch cmd {
        // Como `ClientStatus` de Go, es un objeto y no un texto.
        case "client_status":
            done(call, try JSONSerialization.jsonObject(with: Data(clientStatus().utf8)))
        case "network_list":
            done(call, try networkList(root: try Self.appRoot()))
        case "network_legacy":
            done(call, "{\"present\":false}") // no hay instalación heredada en el móvil
        case "network_inspect":
            done(call, try networkInspect(code: string(args, "code")))
        case "status":
            done(call, try networkStatus(root: try Self.appRoot(), network: string(args, "network")))
        case "network_apply":
            try apply(call, args: args)
        case "notifications_get":
            let root = try Self.appRoot()
            Task {
                do {
                    let allowed = await Self.notificationsAllowed()
                    self.done(call, try notificationsGet(root: root) && allowed)
                } catch { call.reject(Self.userText(error)) }
            }
        case "autostart_get":
            done(call, NSNull())
        case "open_panel":
            try open(call, try networkPanelUrl(root: try Self.appRoot(), network: string(args, "network"), deviceId: args["deviceId"] as? String))
        case "open_service":
            try open(call, try networkServiceUrl(root: try Self.appRoot(), network: string(args, "network"), deviceId: string(args, "deviceId"), port: UInt32(exactly: args["port"] as? Int ?? 0) ?? 0))
        // Publicar (o dejar de publicar) los servicios de este dispositivo en la red (ADR-024).
        case "services_publish_set":
            try servicesPublishSet(root: try Self.appRoot(), network: string(args, "network"), on: args["on"] as? Bool ?? false)
            done(call, NSNull())
        case "device_ping":
            let address = string(args, "address")
            Task {
                do { self.done(call, try await TunnelControl.ping(address: address)) }
                catch { call.reject(Self.userText(error)) }
            }
        case "admin_apply":
            let params = try JSONSerialization.data(withJSONObject: args["params"] ?? [String: Any]())
            done(call, try adminApply(root: try Self.appRoot(), network: string(args, "network"), op: string(args, "op"), params: String(decoding: params, as: UTF8.self)))
        case "notifications_set":
            let on = args["on"] as? Bool ?? false
            let root = try Self.appRoot()
            Task {
                do {
                    // Activar es lo que pide el permiso al sistema; sin él la preferencia no se enciende.
                    if on, !(try await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) {
                        call.reject("Permite las notificaciones de Atenea One en Ajustes del sistema.")
                        return
                    }
                    try notificationsSet(root: root, on: on)
                    self.done(call, NSNull())
                } catch { call.reject(Self.userText(error)) }
            }
        // No existe «abrir al iniciar sesión» en el móvil: `autostart_get` es null y la SPA oculta el interruptor.
        case "autostart_set":
            call.reject("No disponible en el móvil.")
        default:
            call.reject("Operación desconocida.")
        }
    }

    /// Abre una URL que ya validó el núcleo en el navegador del sistema.
    private func open(_ call: CAPPluginCall, _ text: String) throws {
        guard let url = URL(string: text) else { throw OpenError() }
        DispatchQueue.main.async {
            UIApplication.shared.open(url, options: [:]) { ok in
                if ok { self.done(call, NSNull()) } else { call.reject("No se pudo abrir el enlace.") }
            }
        }
    }

    private static func notificationsAllowed() async -> Bool {
        let status = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
        return status == .authorized || status == .provisional || status == .ephemeral
    }

    private func apply(_ call: CAPPluginCall, args: JSObject) throws {
        let network = string(args, "network")
        switch string(args, "op") {
        case "join":
            done(call, try networkJoin(root: try Self.appRoot(), code: string(args, "code"), deviceName: Self.deviceName()))
        case "leave":
            done(call, try networkLeave(root: try Self.appRoot(), network: network, offline: false))
        case "up":
            Task {
                do {
                    try await TunnelControl.up(root: try Self.appRoot(), network: network)
                    self.done(call, "")
                } catch {
                    call.reject(Self.userText(error))
                }
            }
        case "down":
            Task {
                do {
                    try await TunnelControl.down()
                    self.done(call, "")
                } catch {
                    call.reject(Self.userText(error))
                }
            }
        default:
            call.reject("Operación desconocida.")
        }
    }

    private func done(_ call: CAPPluginCall, _ value: Any) {
        call.resolve(["value": value])
    }

    private func string(_ args: JSObject, _ key: String) -> String {
        args[key] as? String ?? ""
    }

    /// La raíz del App Group: el núcleo guarda cada red en `<raíz>/<id>/`. Debe ser la raíz y no una subcarpeta,
    /// para que el socket de cada red quepa en `sun_path`.
    private static func appRoot() throws -> String {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "AteneaOneAppGroup") as? String,
              let url = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        else { throw AppGroupError() }
        return url.path
    }

    /// El nombre que verá el administrador al aprobar. Desde iOS 16, sin la entitlement de nombre asignado por el
    /// usuario, `UIDevice.name` devuelve solo el modelo («iPhone») y todos los móviles saldrían iguales en el panel:
    /// en ese caso se añade un sufijo estable de la instalación.
    private static func deviceName() -> String {
        let (name, model, vendor) = DispatchQueue.main.sync {
            (UIDevice.current.name, UIDevice.current.model, UIDevice.current.identifierForVendor?.uuidString)
        }
        guard name == model, let vendor else { return name }
        return "\(name) \(vendor.prefix(4).lowercased())"
    }

    /// El texto que ve el usuario: el de `Operation` tal cual, como en Android.
    private static func userText(_ error: Error) -> String {
        switch error {
        case MobileError.Operation(let reason): return reason
        case MobileError.InvalidConfig(let reason): return "configuración inválida: \(reason)"
        case is MobileError: return "La operación falló."
        default: return error.localizedDescription
        }
    }
}

private struct AppGroupError: LocalizedError {
    var errorDescription: String? { "No hay contenedor del App Group." }
}

private struct OpenError: LocalizedError {
    var errorDescription: String? { "El enlace no es válido." }
}
