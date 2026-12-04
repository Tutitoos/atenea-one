// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Darwin
import Foundation

/// Las redes locales del teléfono (Wi-Fi, datos), sin el túnel: el núcleo cede ante ellas (`Session.setLocalPrefixes`).
enum LocalNetworks {
    static func prefixes() -> [String] {
        var head: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&head) == 0, let first = head else { return [] }
        defer { freeifaddrs(head) }
        var found: [String] = []
        for entry in sequence(first: first, next: { $0.pointee.ifa_next }) {
            let ifa = entry.pointee
            let name = String(cString: ifa.ifa_name)
            guard ifa.ifa_flags & UInt32(IFF_UP) != 0, ifa.ifa_flags & UInt32(IFF_LOOPBACK) == 0,
                  !name.hasPrefix("utun"), !name.hasPrefix("ipsec"),
                  let addr = ifa.ifa_addr, let mask = ifa.ifa_netmask
            else { continue }
            let text: String?
            switch Int32(addr.pointee.sa_family) {
            case AF_INET: text = v4(addr, mask)
            case AF_INET6: text = v6(addr, mask)
            default: text = nil
            }
            if let text, !found.contains(text) { found.append(text) }
        }
        return found
    }

    private static func v4(_ addr: UnsafePointer<sockaddr>, _ mask: UnsafePointer<sockaddr>) -> String? {
        let a = addr.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr.s_addr }
        let m = mask.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr.s_addr }
        var network = in_addr(s_addr: a & m)
        var buffer = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
        guard inet_ntop(AF_INET, &network, &buffer, socklen_t(buffer.count)) != nil else { return nil }
        return "\(String(cString: buffer))/\(m.nonzeroBitCount)"
    }

    private static func v6(_ addr: UnsafePointer<sockaddr>, _ mask: UnsafePointer<sockaddr>) -> String? {
        var a = addr.withMemoryRebound(to: sockaddr_in6.self, capacity: 1) { $0.pointee.sin6_addr }
        let m = mask.withMemoryRebound(to: sockaddr_in6.self, capacity: 1) { $0.pointee.sin6_addr }
        let bytes = withUnsafeBytes(of: &a) { Array($0) }
        let maskBytes = withUnsafeBytes(of: m) { Array($0) }
        // Enlace local (fe80::/10): solo existe en ese enlace y no se anuncia.
        if bytes[0] == 0xfe, bytes[1] & 0xc0 == 0x80 { return nil }
        var network = in6_addr()
        withUnsafeMutableBytes(of: &network) { raw in
            for i in 0..<16 { raw[i] = bytes[i] & maskBytes[i] }
        }
        var buffer = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
        guard inet_ntop(AF_INET6, &network, &buffer, socklen_t(buffer.count)) != nil else { return nil }
        return "\(String(cString: buffer))/\(maskBytes.reduce(0) { $0 + $1.nonzeroBitCount })"
    }
}
