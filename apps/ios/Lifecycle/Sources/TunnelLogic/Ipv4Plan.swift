// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Darwin

/// Lo que se monta en `NEIPv4Settings` a partir de las direcciones y rutas del motor (`ip/prefijo`).
///
/// `NEIPv4Settings` solo admite IPv4 (el IPv6 lo monta `Ipv6Plan`) y iOS no añade la ruta de la subred de cada
/// dirección (Android sí): sin ella nada entra al túnel, así que se añade aquí.
struct Ipv4Plan: Equatable {
    struct Route: Equatable {
        let destination: String
        let mask: String
    }

    let addresses: [String]
    let masks: [String]
    let routes: [Route]

    init(addrs: [String], routes extra: [String]) {
        let v4 = addrs.filter(Self.isV4)
        addresses = v4.map { String($0.split(separator: "/")[0]) }
        masks = v4.map { Self.mask(prefix: Int($0.split(separator: "/")[1]) ?? 32) }
        let subnets = v4.compactMap { a -> Route? in
            let p = a.split(separator: "/")
            guard let prefix = Int(p[1]), prefix < 32, let network = Self.network(String(p[0]), prefix: prefix) else { return nil }
            return Route(destination: network, mask: Self.mask(prefix: prefix))
        }
        routes = subnets + extra.filter(Self.isV4).compactMap { e -> Route? in
            let p = e.split(separator: "/")
            let prefix = Int(p[1]) ?? 32
            return Self.network(String(p[0]), prefix: prefix).map { Route(destination: $0, mask: Self.mask(prefix: prefix)) }
        }
    }

    /// `ip/prefijo` con una dirección IPv4 válida.
    static func isV4(_ cidr: String) -> Bool {
        let p = cidr.split(separator: "/")
        var a = in_addr()
        return p.count == 2 && inet_pton(AF_INET, String(p[0]), &a) == 1
    }

    /// Dirección de red de `ip/prefix` (solo IPv4).
    static func network(_ ip: String, prefix: Int) -> String? {
        var addr = in_addr()
        guard inet_pton(AF_INET, ip, &addr) == 1 else { return nil }
        let host = UInt32(bigEndian: addr.s_addr)
        let masked = host & (prefix <= 0 ? 0 : UInt32.max << UInt32(32 - min(prefix, 32)))
        return (0..<4).map { String((masked >> UInt32(24 - 8 * $0)) & 0xFF) }.joined(separator: ".")
    }

    static func mask(prefix: Int) -> String {
        let bits: UInt32 = prefix <= 0 ? 0 : UInt32.max << UInt32(32 - min(prefix, 32))
        return (0..<4).map { String((bits >> UInt32(24 - 8 * $0)) & 0xFF) }.joined(separator: ".")
    }
}
