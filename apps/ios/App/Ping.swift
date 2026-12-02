// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Darwin
import Foundation

/// `ping` ICMP sin privilegios (socket de datagramas ICMP, el que usa SimplePing): sirve para medir el
/// túnel desde el propio iPhone, que no tiene terminal. Solo IPv4.
enum Ping {
    struct Result {
        var sent = 0
        var received = 0
        var rtts: [Double] = []

        var summary: String {
            let avg = rtts.isEmpty ? 0 : rtts.reduce(0, +) / Double(rtts.count)
            return "\(received)/\(sent) respuestas, rtt medio \(String(format: "%.1f", avg)) ms, "
                + "máx \(String(format: "%.1f", rtts.max() ?? 0)) ms"
        }
    }

    /// Bloquea el hilo que lo llama: `count` peticiones de `size` bytes de carga, una tras otra (con `pause`
    /// entre ellas, 0 para ir lo más rápido que permita la respuesta).
    static func run(host: String, count: Int, size: Int, pause: TimeInterval = 0.2) -> Result {
        var result = Result()
        let fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_ICMP)
        guard fd >= 0 else { NSLog("atenea: ping: socket falló (errno \(errno))"); return result }
        defer { close(fd) }
        var timeout = timeval(tv_sec: 2, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        guard inet_pton(AF_INET, host, &addr.sin_addr) == 1 else { return result }

        for seq in 0..<count {
            var packet = [UInt8](repeating: 0, count: 8 + size)
            packet[0] = 8 // echo request
            packet[6] = UInt8(seq >> 8)
            packet[7] = UInt8(seq & 0xFF)
            let sum = checksum(packet)
            packet[2] = UInt8(sum >> 8)
            packet[3] = UInt8(sum & 0xFF)
            let start = Date()
            let sent = withUnsafePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    sendto(fd, packet, packet.count, 0, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
                }
            }
            result.sent += 1
            var buffer = [UInt8](repeating: 0, count: 2048)
            let n = sent > 0 ? recv(fd, &buffer, buffer.count, 0) : -1
            // Darwin entrega la cabecera IP delante del mensaje ICMP.
            if n > 20 {
                let ihl = Int(buffer[0] & 0x0F) * 4
                if n > ihl, buffer[ihl] == 0 {
                    result.received += 1
                    result.rtts.append(Date().timeIntervalSince(start) * 1000)
                }
            }
            if pause > 0 { Thread.sleep(forTimeInterval: pause) }
        }
        return result
    }

    private static func checksum(_ bytes: [UInt8]) -> UInt16 {
        var sum: UInt32 = 0
        var i = 0
        while i + 1 < bytes.count {
            sum += UInt32(bytes[i]) << 8 | UInt32(bytes[i + 1])
            i += 2
        }
        if i < bytes.count { sum += UInt32(bytes[i]) << 8 }
        while sum >> 16 != 0 { sum = (sum & 0xFFFF) + (sum >> 16) }
        return ~UInt16(sum & 0xFFFF)
    }
}
