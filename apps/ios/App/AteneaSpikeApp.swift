// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import NetworkExtension
import SwiftUI

@main
struct AteneaSpikeApp: App {
    var body: some Scene {
        WindowGroup { ContentView() }
    }
}

/// Un interruptor que enciende y apaga el túnel. La app no sabe darse de alta todavía (fase 4): la
/// configuración del laboratorio viaja dentro de la app, en la carpeta `SpikeConfig`.
final class TunnelController: ObservableObject {
    @Published var status: NEVPNStatus = .invalid
    @Published var message = ""
    private var manager: NETunnelProviderManager?

    init() {
        NotificationCenter.default.addObserver(
            forName: .NEVPNStatusDidChange, object: nil, queue: .main
        ) { [weak self] n in
            guard let c = n.object as? NEVPNConnection else { return }
            self?.status = c.status
            NSLog("atenea: estado del túnel \(c.status.rawValue)")
            // Sin esto un fallo de la extensión (p. ej. el motor no arranca) no deja rastro en la app.
            if c.status == .disconnected {
                c.fetchLastDisconnectError { e in NSLog("atenea: último error de la extensión: \(e.map { "\($0)" } ?? "ninguno")") }
            }
        }
        Task {
            await load()
            // `--connect` (p. ej. `simctl launch … --connect`): enciende el túnel sin tocar la pantalla.
            if CommandLine.arguments.contains("--connect") { await set(true) }
            if status != .invalid { NSLog("atenea: estado \(status.rawValue) \(message)") } else { NSLog("atenea: sin gestor \(message)") }
        }
    }

    var isOn: Bool { status == .connected || status == .connecting || status == .reasserting }

    @MainActor func load() async {
        do {
            manager = try await NETunnelProviderManager.loadAllFromPreferences().first
            status = manager?.connection.status ?? .invalid
        } catch { message = "\(error.localizedDescription)" }
    }

    @MainActor func set(_ on: Bool) async {
        do {
            if !on { manager?.connection.stopVPNTunnel(); return }
            try Seed.copyConfig()
            let m = manager ?? NETunnelProviderManager()
            let p = NETunnelProviderProtocol()
            p.providerBundleIdentifier = Bundle.main.object(forInfoDictionaryKey: "AteneaTunnelBundleId") as? String
            p.serverAddress = "atenea"
            m.protocolConfiguration = p
            m.localizedDescription = "Atenea (spike)"
            m.isEnabled = true
            try await m.saveToPreferences()
            try await m.loadFromPreferences()
            manager = m
            try m.connection.startVPNTunnel()
            message = ""
        } catch { message = "\(error.localizedDescription)" }
    }
}

/// Copia la carpeta `SpikeConfig` del bundle al App Group, donde la lee la extensión.
enum Seed {
    static func copyConfig() throws {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "AteneaAppGroup") as? String,
              let base = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        else { throw SeedError.noAppGroup }
        guard let src = Bundle.main.url(forResource: "SpikeConfig", withExtension: nil) else {
            throw SeedError.noConfig
        }
        let fm = FileManager.default
        let dst = base.appendingPathComponent("atenea", isDirectory: true)
        try fm.createDirectory(at: dst, withIntermediateDirectories: true)
        for name in ["noise.key", "identity.key", "config.bin", "mobile.toml"] {
            let to = dst.appendingPathComponent(name)
            try? fm.removeItem(at: to)
            try fm.copyItem(at: src.appendingPathComponent(name), to: to)
        }
        // Las claves del laboratorio son nuevas en cada ejecución: el estado anterior no sirve.
        for stale in ["state.bin", "a.sock"] { try? fm.removeItem(at: dst.appendingPathComponent(stale)) }
    }
}

enum SeedError: LocalizedError {
    case noAppGroup, noConfig
    var errorDescription: String? {
        switch self {
        case .noAppGroup: "falta el App Group"
        case .noConfig: "la app no lleva la carpeta SpikeConfig"
        }
    }
}

struct ContentView: View {
    @StateObject private var tunnel = TunnelController()

    var body: some View {
        VStack(spacing: 16) {
            Toggle("Túnel", isOn: Binding(
                get: { tunnel.isOn },
                set: { on in Task { await tunnel.set(on) } }
            ))
            Text("Estado: \(String(describing: tunnel.status))")
            if !tunnel.message.isEmpty { Text(tunnel.message).foregroundStyle(.red) }
        }
        .padding()
    }
}
