// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Darwin
import Foundation
import NetworkExtension
import os

/// Spike del ADR-035: el motor de `atenea-mobile` corre dentro de la extensión y esta clase es el
/// puente entre `packetFlow` y los canales de `TunChannels`.
///
/// La configuración (claves, `config.bin` y `mobile.toml`) la deja la app en `atenea/` del App Group.
final class PacketTunnelProvider: NEPacketTunnelProvider {
    private let log = Logger(subsystem: "one.atenea.spike", category: "tunnel")
    private var session: Session?
    private var channels: TunChannels?
    private let stopping = OSAllocatedUnfairLock(initialState: false)

    override func startTunnel(options: [String: NSObject]?) async throws {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "AteneaAppGroup") as? String
        else { throw TunnelError.noGroupKey }
        guard let base = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        else { throw TunnelError.noContainer(group) }
        let dir = base.appendingPathComponent("atenea", isDirectory: true)
        let toml = try String(contentsOf: dir.appendingPathComponent("mobile.toml"), encoding: .utf8)

        let tun = TunChannels()
        channels = tun
        let s = try start(config: MobileConfig(stateDir: dir.path, configToml: toml), tun: tun)
        session = s
        log.info("motor arrancado: \(String(describing: s.status()), privacy: .public)")

        // El motor aplica la configuración firmada y deja en `networkState` lo que hay que montar.
        let deadline = Date().addingTimeInterval(30)
        var net = s.networkState()
        while net.addrs.isEmpty, Date() < deadline {
            if case let .failed(reason) = s.status() { throw TunnelError.engine(reason) }
            try await Task.sleep(nanoseconds: 100_000_000)
            net = s.networkState()
        }
        guard !net.addrs.isEmpty else { throw TunnelError.engine("sin configuración vigente tras 30 s") }
        log.info("red pedida: \(String(describing: net), privacy: .public)")

        // El destino remoto no se usa para enrutar: la extensión no tiene un único servidor.
        let settings = NEPacketTunnelNetworkSettings(tunnelRemoteAddress: "127.0.0.1")
        let v4 = NEIPv4Settings(
            addresses: net.addrs.map { $0.split(separator: "/")[0].description },
            subnetMasks: net.addrs.map { Self.mask(prefix: Int($0.split(separator: "/")[1]) ?? 32) }
        )
        v4.includedRoutes = net.routes.map {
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
        log.info("túnel establecido")

        readLoop(tun)
        let writer = Thread { [weak self] in self?.writeLoop(tun) }
        writer.name = "atenea-tun-out"
        writer.start()
        let monitor = Thread { [weak self] in self?.monitorLoop(s) }
        monitor.name = "atenea-monitor"
        monitor.start()
    }

    override func stopTunnel(with reason: NEProviderStopReason) async {
        stopping.withLock { $0 = true }
        // Primero la parada del motor: así `nextOutbound` devuelve nil y el escritor termina.
        try? session?.stop()
        session = nil
        channels = nil
        log.info("túnel parado (\(reason.rawValue))")
    }

    // `readPackets` entrega lotes y hay que volver a pedirlos; termina solo cuando la extensión para.
    private func readLoop(_ tun: TunChannels) {
        packetFlow.readPackets { [weak self] packets, _ in
            guard let self, !self.stopping.withLock({ $0 }) else { return }
            for p in packets { tun.pushPacket(packet: p) }
            self.readLoop(tun)
        }
    }

    private func writeLoop(_ tun: TunChannels) {
        while let p = tun.nextOutbound() {
            // El primer nibble decide la familia: `packetFlow` no la deduce.
            let family = (p.first ?? 0) >> 4 == 6 ? AF_INET6 : AF_INET
            packetFlow.writePackets([p], withProtocols: [NSNumber(value: family)])
        }
        log.info("escritor terminado")
    }

    // Memoria disponible de la extensión (Step 3 del plan): el límite de iOS es el dato que decide.
    private func monitorLoop(_ s: Session) {
        var last = ""
        while !stopping.withLock({ $0 }) {
            let st = String(describing: s.status())
            if st != last { log.info("estado: \(st, privacy: .public)"); last = st }
            log.info("memoria disponible: \(os_proc_available_memory() / 1024) KiB")
            Thread.sleep(forTimeInterval: 10)
        }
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

    var errorDescription: String? {
        switch self {
        case .noGroupKey: "falta AteneaAppGroup en el Info.plist de la extensión"
        case let .noContainer(group): "sin contenedor para el App Group \(group)"
        case let .engine(reason): "motor: \(reason)"
        }
    }

    // Sin esto la app solo ve «Code=0 (null)»: la descripción no cruza el XPC de Network Extension.
    var errorUserInfo: [String: Any] { [NSLocalizedDescriptionKey: errorDescription ?? ""] }
}


// Los hilos y callbacks de arriba solo tocan estado protegido por `stopping` o inmutable tras `startTunnel`.
extension PacketTunnelProvider: @unchecked Sendable {}