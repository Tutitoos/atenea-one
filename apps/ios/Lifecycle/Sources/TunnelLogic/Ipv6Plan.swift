// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Darwin

/// Lo que se monta en `NEIPv6Settings` a partir de las direcciones y rutas del motor (`ip/prefijo`): la contraparte
/// de `Ipv4Plan`. iOS tampoco añade la ruta de la subred de cada dirección IPv6, así que se añade aquí.
struct Ipv6Plan: Equatable {
    struct Route: Equatable {
        let destination: String
        let prefix: Int
    }

    let addresses: [String]
    let prefixes: [Int]
    let routes: [Route]

    init(addrs: [String], routes extra: [String]) {
        let v6 = addrs.compactMap(Self.parse)
        addresses = v6.map { $0.ip }
        prefixes = v6.map { $0.prefix }
        let subnets = v6.compactMap { a -> Route? in
            guard a.prefix < 128, let network = Self.network(a.ip, prefix: a.prefix) else { return nil }
            return Route(destination: network, prefix: a.prefix)
        }
        routes = subnets + extra.compactMap(Self.parse).compactMap { r -> Route? in
            Self.network(r.ip, prefix: r.prefix).map { Route(destination: $0, prefix: r.prefix) }
        }
    }

    /// `ip/prefijo` con una dirección IPv6 válida y un prefijo de 0 a 128.
    static func parse(_ cidr: String) -> (ip: String, prefix: Int)? {
        let p = cidr.split(separator: "/")
        guard p.count == 2, let prefix = Int(p[1]), (0...128).contains(prefix) else { return nil }
        var a = in6_addr()
        guard inet_pton(AF_INET6, String(p[0]), &a) == 1 else { return nil }
        return (String(p[0]), prefix)
    }

    /// Dirección de red de `ip/prefix` (solo IPv6), en la forma abreviada canónica.
    static func network(_ ip: String, prefix: Int) -> String? {
        var addr = in6_addr()
        guard inet_pton(AF_INET6, ip, &addr) == 1 else { return nil }
        withUnsafeMutableBytes(of: &addr) { bytes in
            for i in 0..<16 {
                let kept = max(0, min(8, prefix - i * 8))
                bytes[i] &= kept == 0 ? 0 : UInt8(truncatingIfNeeded: 0xFF << (8 - kept))
            }
        }
        var buffer = [CChar](repeating: 0, count: 46)
        guard inet_ntop(AF_INET6, &addr, &buffer, socklen_t(buffer.count)) != nil else { return nil }
        return String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }
}
