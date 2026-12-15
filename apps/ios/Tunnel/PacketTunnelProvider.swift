// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Darwin
import Foundation
// `NetworkExtension` aún no marca `Sendable` sus tipos (`startTunnel(options:)` recibe `[String: NSObject]?`).
@preconcurrency import NetworkExtension
import os
import UserNotifications

/// Spike del ADR-035, ya en la app de Capacitor: el motor de `atenea-one-mobile` corre en este proceso y esta
/// clase es el puente entre `packetFlow` y los canales de `TunChannels`.
///
/// La red la elige la app al encender el túnel (`providerConfiguration["network"]`); su configuración sale de
/// `networkStartConfig` dentro del App Group.
final class PacketTunnelProvider: NEPacketTunnelProvider {
    private let log = Logger(subsystem: "one.atenea.spike", category: "tunnel")
    // Sesión y canales bajo un cerrojo: `stopTunnel` y `handleAppMessage` los leen desde hilos distintos.
    private let slot = OSAllocatedUnfairLock(initialState: SessionSlot<Session, TunChannels>())
    private let stopping = StopSignal()
    private var metricsURL: URL?
    // Paquetes que entran al motor (`packetFlow` → motor) y que salen de él.
    private let counters = OSAllocatedUnfairLock(initialState: (UInt64(0), UInt64(0)))

    override nonisolated(nonsending) func startTunnel(options: [String: NSObject]?) async throws {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "AteneaOneAppGroup") as? String
        else { throw TunnelError.noGroupKey }
        guard let base = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        else { throw TunnelError.noContainer(group) }
        do { try StorageKey.ensure(root: base.path) }
        catch { throw TunnelError.engine(error.localizedDescription) }
        // La app elige la red al encender el túnel (`TunnelControl.up`): su carpeta y su `config.toml` salen del núcleo.
        guard let network = (protocolConfiguration as? NETunnelProviderProtocol)?.providerConfiguration?["network"] as? String
        else { throw TunnelError.noNetwork }
        let config: MobileConfig
        do { config = try networkStartConfig(root: base.path, network: network) }
        catch MobileError.Operation(let reason) { throw TunnelError.engine(reason) }

        // Solo en compilaciones de depuración: `metrics.log` crece sin límite (una línea cada 10 s) y es de medición del
        // spike. `devicectl` solo deja leer Library/Caches y Library/Preferences del App Group.
        #if DEBUG
        metricsURL = base.appendingPathComponent("Library/Caches/metrics.log")
        try? FileManager.default.removeItem(at: metricsURL!)
        #endif
        metric("antes_de_start")
        let tun = TunChannels()
        let s: Session
        // Sin envolverlo, la app solo ve «Code=0 (null)» (`AlreadyRunning`, `StateDirTooLong`, `InvalidConfig`).
        do { s = try start(config: config, tun: tun) }
        catch MobileError.Operation(let reason) { throw TunnelError.engine(reason) }
        catch { throw TunnelError.engine(error.localizedDescription) }
        // Adoptar bajo el cerrojo: si `stopTunnel` llegó durante `start`, no vio sesión que parar y la paramos aquí.
        guard slot.withLock({ $0.adopt(s, tun) }) else {
            try? s.stop()
            throw TunnelError.engine("Se desconectó antes de terminar de conectar.")
        }
        do {
            try await bringUp(s, tun, root: base.path)
        } catch {
            // iOS no garantiza `stopTunnel` tras un arranque fallido: sin esto el motor seguía vivo y, si el proceso
            // sobrevivía, el siguiente arranque recibía `AlreadyRunning`. Un `stopTunnel` posterior ya no encuentra sesión.
            stopping.request()
            stopEngine()
            throw error
        }
    }

    /// Lo que sigue a adoptar el motor: esperar su red, montarla y arrancar los hilos. Un fallo aquí lo deshace quien llama.
    private func bringUp(_ s: Session, _ tun: TunChannels, root: String) async throws {
        // Antes de montar la VPN: una ruta aprobada que solape la LAN actual no debe llegar a instalarse.
        try? s.setLocalPrefixes(prefixes: LocalNetworks.prefixes())
        metric("motor_arrancado")
        log.info("motor arrancado: \(Self.kind(s.status()), privacy: .public)")

        // El motor aplica la configuración firmada y deja en `networkState` lo que hay que montar.
        let deadline = Date().addingTimeInterval(30)
        var net = s.networkState()
        while net.addrs.isEmpty, Date() < deadline, !stopping.isRequested {
            if case let .failed(reason) = s.status() { throw TunnelError.engine(reason) }
            try await Task.sleep(nanoseconds: 100_000_000)
            net = s.networkState()
        }
        // Una parada que llegó durante la espera ya devolvió: `stopTunnel` no ve nada que deshacer aquí.
        try stopping.throwIfRequested(TunnelError.engine("Se desconectó antes de terminar de conectar."))
        guard !net.addrs.isEmpty else { throw TunnelError.engine("sin configuración vigente tras 30 s") }
        // Solo cardinalidades y MTU en claro: direcciones, rutas, DNS y dominios describen la red del usuario.
        log.info("red pedida: \(net.addrs.count, privacy: .public) direcciones, \(net.routes.count, privacy: .public) rutas, \(net.dnsServers.count, privacy: .public) DNS, \(net.dnsDomains.count, privacy: .public) dominios, mtu \(net.mtu, privacy: .public)")

        let settings = Self.tunnelSettings(net)
        try await setTunnelNetworkSettings(settings)
        // `setTunnelNetworkSettings` cede el control: la parada puede haber llegado mientras tanto. Fallar aquí hace que
        // el sistema desmonte lo que se acaba de montar, y no se arrancan los hilos de lectura y escritura.
        try stopping.throwIfRequested(TunnelError.engine("Se desconectó antes de terminar de conectar."))
        log.info("túnel establecido")

        readLoop(tun)
        let writer = Thread { [weak self] in self?.writeLoop(tun) }
        writer.name = "atenea-one-tun-out"
        writer.start()
        let applied = net
        let monitor = Thread { [weak self] in self?.monitorLoop(s, applied: applied) }
        monitor.name = "atenea-one-monitor"
        monitor.start()
        let notices = Thread { [weak self] in self?.noticesLoop(s, root: root) }
        notices.name = "atenea-one-notices"
        notices.start()
    }

    override func stopTunnel(with reason: NEProviderStopReason) async {
        stopping.request()
        stopEngine()
        log.info("túnel parado (\(reason.rawValue))")
    }

    /// Para el motor adoptado, si lo hay. Primero el motor: así `nextOutbound` devuelve nil y el escritor termina. `stop`
    /// espera hasta cinco segundos; si no termina, se reintenta sin soltar la sesión, que sigue en marcha.
    private func stopEngine() {
        guard let s = slot.withLock({ $0.requestStop() }) else { return }
        for attempt in 1...3 {
            do {
                try s.stop()
                slot.withLock { $0.release() }
                return
            } catch {
                log.error("el motor no paró (intento \(attempt)): \(String(describing: error), privacy: .private)")
            }
        }
    }

    /// `device_ping` de la app: la extensión es la dueña del túnel, así que el ping corre aquí. El mensaje es la
    /// dirección del par; la respuesta, `{"ok": <resumen>}` o `{"error": <texto para el usuario>}`.
    override func handleAppMessage(_ messageData: Data) async -> Data? {
        let address = String(decoding: messageData, as: UTF8.self)
        guard let s = slot.withLock({ $0.engine }) else {
            return Self.reply(["error": "Conecta la red para probar la conexión."])
        }
        // El ping bloquea unos 5 s: fuera del hilo cooperativo.
        let result: [String: String] = await Task.detached {
            do { return ["ok": try s.ping(address: address)] }
            catch MobileError.Operation(let reason) { return ["error": reason] }
            catch { return ["error": "La operación falló."] }
        }.value
        return Self.reply(result)
    }

    private static func reply(_ value: [String: String]) -> Data? {
        try? JSONSerialization.data(withJSONObject: value)
    }

    /// La configuración de la VPN que pide el motor. Se monta al arrancar y de nuevo cuando la red cambia (`monitorLoop`).
    private static func tunnelSettings(_ net: NetworkSnapshot) -> NEPacketTunnelNetworkSettings {
        // El destino remoto no se usa para enrutar: la extensión no tiene un único servidor.
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "127.0.0.1")
        // `NEIPv4Settings` solo admite IPv4 y iOS no añade la ruta de la subred de la dirección: `Ipv4Plan` lo resuelve;
        // `Ipv6Plan` hace lo mismo con IPv6 (como Android, que monta ambas familias).
        let plan = Ipv4Plan(addrs: net.addrs, routes: net.routes)
        let v4 = NEIPv4Settings(addresses: plan.addresses, subnetMasks: plan.masks)
        v4.includedRoutes = plan.routes.map { NEIPv4Route(destinationAddress: $0.destination, subnetMask: $0.mask) }
        settings.ipv4Settings = v4
        let plan6 = Ipv6Plan(addrs: net.addrs, routes: net.routes)
        if !plan6.addresses.isEmpty {
            let v6 = NEIPv6Settings(addresses: plan6.addresses, networkPrefixLengths: plan6.prefixes.map { NSNumber(value: $0) })
            v6.includedRoutes = plan6.routes.map { NEIPv6Route(destinationAddress: $0.destination, networkPrefixLength: NSNumber(value: $0.prefix)) }
            settings.ipv6Settings = v6
        }
        // Sin `matchDomains`: los servidores de la red resuelven todo mientras el túnel está activo (ADR-041). No se
        // corrige solo aquí: Android no tiene dominios de enrutamiento.
        if !net.dnsServers.isEmpty {
            let dns = NEDNSSettings(servers: net.dnsServers)
            dns.searchDomains = net.dnsDomains
            settings.dnsSettings = dns
        }
        settings.mtu = NSNumber(value: net.mtu)
        return settings
    }

    // `readPackets` entrega lotes y hay que volver a pedirlos; termina solo cuando la extensión para.
    private func readLoop(_ tun: TunChannels) {
        packetFlow.readPackets { [weak self] packets, _ in
            guard let self, !self.stopping.isRequested else { return }
            self.counters.withLock { $0.0 += UInt64(packets.count) }
            for p in packets { tun.pushPacket(packet: p) }
            self.readLoop(tun)
        }
    }

    private func writeLoop(_ tun: TunChannels) {
        while let p = tun.nextOutbound() {
            counters.withLock { $0.1 += 1 }
            // El primer nibble decide la familia: `packetFlow` no la deduce.
            let family = (p.first ?? 0) >> 4 == 6 ? AF_INET6 : AF_INET
            packetFlow.writePackets([p], withProtocols: [NSNumber(value: family)])
        }
        log.info("escritor terminado")
    }

    // Memoria de la extensión (Step 3 del plan): el límite de iOS es el dato que decide. Se anota en
    // `metrics.log` del App Group, que se lee desde el Mac con `devicectl device copy from`.
    private func monitorLoop(_ s: Session, applied: NetworkSnapshot) {
        var last = ""
        var mounted = AppliedNetwork(applied)
        while !stopping.isRequested {
            let status = s.status()
            let st = String(describing: status)
            if st != last { log.info("estado: \(Self.kind(status), privacy: .public) \(st, privacy: .private)"); last = st }
            metric("status=\(st)")
            // El motor terminó con el túnel ya montado (`run_with` devolvió un error, el canal de entrada murió...): sin
            // esto iOS sigue mostrando «Conectado» y el tráfico se pierde. Como `stopSelf` en Android: el sistema llama a
            // `stopTunnel`, que libera el motor.
            if case let .failed(reason) = status {
                cancelTunnelWithError(TunnelError.engine(reason))
                return
            }
            // El servidor puede cambiar la ruta, el DNS o el MTU después de arrancar: se vuelve a montar. Sin direcciones
            // no hay configuración que montar (el motor está parando): se espera al siguiente ciclo. Un fallo se reintenta.
            let current = s.networkState()
            if mounted.sync(current, mountable: !current.addrs.isEmpty, apply: applyNetwork) {
                log.info("red cambiada: montada de nuevo")
            }
            sleepUnlessStopping(10)
        }
    }

    /// Monta `net` y espera la respuesta del sistema, como mucho 30 s. Solo desde `monitorLoop`, que no es el hilo
    /// en el que el sistema entrega la respuesta. `false` si falló o no respondió: el siguiente ciclo lo reintenta.
    private func applyNetwork(_ net: NetworkSnapshot) -> Bool {
        log.info("red cambiada: se vuelve a montar")
        let done = DispatchSemaphore(value: 0)
        let succeeded = OSAllocatedUnfairLock(initialState: false)
        setTunnelNetworkSettings(Self.tunnelSettings(net)) { [weak self] error in
            if let error {
                self?.log.error("reaplicar la red: \(error.localizedDescription, privacy: .private)")
            } else {
                succeeded.withLock { $0 = true }
            }
            done.signal()
        }
        return done.wait(timeout: .now() + 30) == .success && succeeded.withLock { $0 }
    }

    // Cada 5 s: las redes locales (el núcleo cede ante ellas) y `notices`, que siempre avanza su estado y solo se
    // entrega si el usuario activó los avisos (la app ya pidió el permiso al sistema al activarlos).
    private func noticesLoop(_ s: Session, root: String) {
        while !stopping.isRequested {
            try? s.setLocalPrefixes(prefixes: LocalNetworks.prefixes())
            let texts = s.notices()
            if (try? notificationsGet(root: root)) == true {
                for text in texts { Self.post(text) }
            }
            sleepUnlessStopping(5)
        }
    }

    // Duerme en tramos de 250 ms: una parada corta la espera en vez de dejar el bucle hasta 10 s haciendo IPC
    // contra un motor parado y reteniendo la sesión.
    private func sleepUnlessStopping(_ seconds: Double) {
        let end = Date().addingTimeInterval(seconds)
        while !stopping.isRequested, Date() < end {
            Thread.sleep(forTimeInterval: 0.25)
        }
    }

    private static func post(_ text: String) {
        let content = UNMutableNotificationContent()
        content.title = "Atenea One"
        content.body = text
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
    }

    private func metric(_ note: String) {
        guard let url = metricsURL else { return }
        let (rx, tx) = counters.withLock { ($0.0, $0.1) }
        let line = "\(ISO8601DateFormatter().string(from: Date())) \(note) footprint_kib=\(Self.footprintKiB()) "
            + "available_kib=\(os_proc_available_memory() / 1024) tun_in=\(rx) tun_out=\(tx)\n"
        if let h = try? FileHandle(forWritingTo: url) {
            defer { try? h.close() }
            _ = try? h.seekToEnd()
            try? h.write(contentsOf: Data(line.utf8))
        } else {
            try? Data(line.utf8).write(to: url)
        }
    }

    private static func footprintKiB() -> UInt64 {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
        let kr = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        return kr == KERN_SUCCESS ? UInt64(info.phys_footprint) / 1024 : 0
    }
}

enum TunnelError: LocalizedError, CustomNSError {
    case noGroupKey
    case noContainer(String)
    case engine(String)
    case noNetwork

    var errorDescription: String? {
        switch self {
        case .noGroupKey: "falta AteneaOneAppGroup en el Info.plist de la extensión"
        case .noNetwork: "falta la red en la configuración del túnel"
        case let .noContainer(group): "sin contenedor para el App Group \(group)"
        case let .engine(reason): "motor: \(reason)"
        }
    }

    // Sin esto la app solo ve «Code=0 (null)»: la descripción no cruza el XPC de Network Extension.
    var errorUserInfo: [String: Any] { [NSLocalizedDescriptionKey: errorDescription ?? ""] }
}


// Los hilos y callbacks de arriba solo tocan estado protegido por `stopping` o `slot`; `metricsURL` se escribe antes de arrancarlos.
extension PacketTunnelProvider: @unchecked Sendable {}

extension PacketTunnelProvider {
    /// Estado sin el texto de `Failed`, que puede llevar rutas y direcciones: es lo único apto para el registro público.
    fileprivate static func kind(_ status: StatusSnapshot) -> String {
        switch status {
        case .stopped: return "stopped"
        case .starting: return "starting"
        case .running: return "running"
        case .failed: return "failed"
        }
    }
}