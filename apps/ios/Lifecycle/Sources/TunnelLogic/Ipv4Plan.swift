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
        let v4 = addrs.compactMap(Self.parse)
        addresses = v4.map { $0.ip }
        masks = v4.map { Self.mask(prefix: $0.prefix) }
        let subnets = v4.compactMap { a -> Route? in
            guard a.prefix < 32, let network = Self.network(a.ip, prefix: a.prefix) else { return nil }
            return Route(destination: network, mask: Self.mask(prefix: a.prefix))
        }
        routes = subnets + extra.compactMap(Self.parse).compactMap { e -> Route? in
            Self.network(e.ip, prefix: e.prefix).map { Route(destination: $0, mask: Self.mask(prefix: e.prefix)) }
        }
    }

    /// `ip/prefijo` con una dirección IPv4 válida y un prefijo de 0 a 32.
    static func parse(_ cidr: String) -> (ip: String, prefix: Int)? {
        let p = cidr.split(separator: "/")
        guard p.count == 2, let prefix = Int(p[1]), (0...32).contains(prefix) else { return nil }
        var a = in_addr()
        guard inet_pton(AF_INET, String(p[0]), &a) == 1 else { return nil }
        return (String(p[0]), prefix)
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
