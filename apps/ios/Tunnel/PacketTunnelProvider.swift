// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Darwin
import Foundation
import NetworkExtension
import os
import UserNotifications

/// Spike del ADR-035, ya en la app de Capacitor: el motor de `atenea-mobile` corre en este proceso y esta
/// clase es el puente entre `packetFlow` y los canales de `TunChannels`.
///
/// La red la elige la app al encender el túnel (`providerConfiguration["network"]`); su configuración sale de
/// `networkStartConfig` dentro del App Group.
final class PacketTunnelProvider: NEPacketTunnelProvider {
    private let log = Logger(subsystem: "one.atenea.spike", category: "tunnel")
    private var session: Session?
    private var channels: TunChannels?
    private let stopping = OSAllocatedUnfairLock(initialState: false)
    private var metricsURL: URL?
    // Paquetes que entran al motor (`packetFlow` → motor) y que salen de él.
    private let counters = OSAllocatedUnfairLock(initialState: (UInt64(0), UInt64(0)))

    override func startTunnel(options: [String: NSObject]?) async throws {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "AteneaAppGroup") as? String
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

        // `devicectl` solo deja leer Library/Caches y Library/Preferences del App Group.
        metricsURL = base.appendingPathComponent("Library/Caches/metrics.log")
        try? FileManager.default.removeItem(at: metricsURL!)
        metric("antes_de_start")
        let tun = TunChannels()
        channels = tun
        let s = try start(config: config, tun: tun)
        // Sin guardarla, `stopTunnel` no paraba el motor y `handleAppMessage` (`device_ping`) siempre decía «Conecta la red».
        session = s
        metric("motor_arrancado")
        log.info("motor arrancado: \(String(describing: s.status()), privacy: .public)")

        // El motor aplica la configuración firmada y deja en `networkState` lo que hay que montar.
        let deadline = Date().addingTimeInterval(30)
        var net = s.networkState()
        while net.addrs.isEmpty, Date() < deadline, !isStopping {
            if case let .failed(reason) = s.status() { throw TunnelError.engine(reason) }
            try await Task.sleep(nanoseconds: 100_000_000)
            net = s.networkState()
        }
        // Una parada que llegó durante la espera ya devolvió: `stopTunnel` no ve nada que deshacer aquí.
        if isStopping { throw TunnelError.engine("Se desconectó antes de terminar de conectar.") }
        guard !net.addrs.isEmpty else { throw TunnelError.engine("sin configuración vigente tras 30 s") }
        log.info("red pedida: \(String(describing: net), privacy: .public)")

        // El destino remoto no se usa para enrutar: la extensión no tiene un único servidor.
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "127.0.0.1")
        // La extensión solo monta IPv4: el motor puede traer direcciones o rutas IPv6 y `NEIPv4*` las rechazaría.
        let isV4 = { (cidr: String) in
            let p = cidr.split(separator: "/")
            var a = in_addr()
            return p.count == 2 && inet_pton(AF_INET, String(p[0]), &a) == 1
        }
        let addrs = net.addrs.filter(isV4)
        let v4 = NEIPv4Settings(
            addresses: addrs.map { $0.split(separator: "/")[0].description },
            subnetMasks: addrs.map { Self.mask(prefix: Int($0.split(separator: "/")[1]) ?? 32) }
        )
        // iOS no añade la ruta de la subred de la dirección (Android sí): sin ella nada entra al túnel.
        let subnets = addrs.compactMap { a -> NEIPv4Route? in
            let p = a.split(separator: "/")
            guard let prefix = Int(p[1]), prefix < 32, let network = Self.network(String(p[0]), prefix: prefix) else { return nil }
            return NEIPv4Route(destinationAddress: network, subnetMask: Self.mask(prefix: prefix))
        }
        v4.includedRoutes = subnets + net.routes.filter(isV4).map {
            let p = $0.split(separator: "/")
            return NEIPv4Route(destinationAddress: String(p[0]), subnetMask: Self.mask(prefix: Int(p[1]) ?? 32))
        }
        settings.ipv4Settings = v4
        if !net.dnsServers.isEmpty {
            let dns = NEDNSSettings(servers: net.dnsServers)
            dns.searchDomains = net.dnsDomains
            settings.dnsSettings = dns
        }
        settings.mtu = NSNumber(value: net.mtu)
        try await setTunnelNetworkSettings(settings)
        // `setTunnelNetworkSettings` cede el control: la parada puede haber llegado mientras tanto. Fallar aquí hace que
        // el sistema desmonte lo que se acaba de montar, y no se arrancan los hilos de lectura y escritura.
        if isStopping { throw TunnelError.engine("Se desconectó antes de terminar de conectar.") }
        log.info("túnel establecido")

        readLoop(tun)
        let writer = Thread { [weak self] in self?.writeLoop(tun) }
        writer.name = "atenea-tun-out"
        writer.start()
        let monitor = Thread { [weak self] in self?.monitorLoop(s) }
        monitor.name = "atenea-monitor"
        monitor.start()
        let notices = Thread { [weak self] in self?.noticesLoop(s, root: base.path) }
        notices.name = "atenea-notices"
        notices.start()
    }

    override func stopTunnel(with reason: NEProviderStopReason) async {
        stopping.withLock { $0 = true }
        // Primero la parada del motor: así `nextOutbound` devuelve nil y el escritor termina.
        try? session?.stop()
        session = nil
        channels = nil
        log.info("túnel parado (\(reason.rawValue))")
    }

    private var isStopping: Bool { stopping.withLock { $0 } }

    /// `device_ping` de la app: la extensión es la dueña del túnel, así que el ping corre aquí. El mensaje es la
    /// dirección del par; la respuesta, `{"ok": <resumen>}` o `{"error": <texto para el usuario>}`.
    override func handleAppMessage(_ messageData: Data) async -> Data? {
        let address = String(decoding: messageData, as: UTF8.self)
        guard let s = session else {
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

    // `readPackets` entrega lotes y hay que volver a pedirlos; termina solo cuando la extensión para.
    private func readLoop(_ tun: TunChannels) {
        packetFlow.readPackets { [weak self] packets, _ in
            guard let self, !self.stopping.withLock({ $0 }) else { return }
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
    private func monitorLoop(_ s: Session) {
        var last = ""
        while !stopping.withLock({ $0 }) {
            let st = String(describing: s.status())
            if st != last { log.info("estado: \(st, privacy: .public)"); last = st }
            metric("status=\(st)")
            Thread.sleep(forTimeInterval: 10)
        }
    }

    // Cada 5 s: las redes locales (el núcleo cede ante ellas) y `notices`, que siempre avanza su estado y solo se
    // entrega si el usuario activó los avisos (la app ya pidió el permiso al sistema al activarlos).
    private func noticesLoop(_ s: Session, root: String) {
        while !stopping.withLock({ $0 }) {
            try? s.setLocalPrefixes(prefixes: LocalNetworks.prefixes())
            let texts = s.notices()
            if (try? notificationsGet(root: root)) == true {
                for text in texts { Self.post(text) }
            }
            Thread.sleep(forTimeInterval: 5)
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

    /// Dirección de red de `ip/prefix` (solo IPv4).
    private static func network(_ ip: String, prefix: Int) -> String? {
        var addr = in_addr()
        guard inet_pton(AF_INET, ip, &addr) == 1 else { return nil }
        let host = UInt32(bigEndian: addr.s_addr)
        let masked = host & (prefix <= 0 ? 0 : UInt32.max << UInt32(32 - min(prefix, 32)))
        return (0..<4).map { String((masked >> UInt32(24 - 8 * $0)) & 0xFF) }.joined(separator: ".")
    }

    private static func mask(prefix: Int) -> String {
        let bits: UInt32 = prefix <= 0 ? 0 : UInt32.max << UInt32(32 - min(prefix, 32))
        return (0..<4).map { String((bits >> UInt32(24 - 8 * $0)) & 0xFF) }.joined(separator: ".")
    }
}

enum TunnelError: LocalizedError, CustomNSError {
    case noGroupKey
    case noContainer(String)
    case engine(String)
    case noNetwork

    var errorDescription: String? {
        switch self {
        case .noGroupKey: "falta AteneaAppGroup en el Info.plist de la extensión"
        case .noNetwork: "falta la red en la configuración del túnel"
        case let .noContainer(group): "sin contenedor para el App Group \(group)"
        case let .engine(reason): "motor: \(reason)"
        }
    }

    // Sin esto la app solo ve «Code=0 (null)»: la descripción no cruza el XPC de Network Extension.
    var errorUserInfo: [String: Any] { [NSLocalizedDescriptionKey: errorDescription ?? ""] }
}


// Los hilos y callbacks de arriba solo tocan estado protegido por `stopping` o inmutable tras `startTunnel`.
extension PacketTunnelProvider: @unchecked Sendable {}