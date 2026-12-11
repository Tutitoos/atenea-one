// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import XCTest
@testable import TunnelLogic

private struct Stopped: Error, Equatable {}

final class StopSignalTests: XCTestCase {
    func testNoStopRequestedDoesNotThrow() throws {
        XCTAssertNoThrow(try StopSignal().throwIfRequested(Stopped()))
    }

    func testStopRequestedDuringStartMakesEveryCheckpointThrow() {
        let signal = StopSignal()
        signal.request()
        XCTAssertTrue(signal.isRequested)
        XCTAssertThrowsError(try signal.throwIfRequested(Stopped())) { XCTAssertEqual($0 as? Stopped, Stopped()) }
        XCTAssertThrowsError(try signal.throwIfRequested(Stopped()))
    }

    func testRequestingTwiceIsHarmless() {
        let signal = StopSignal()
        signal.request()
        signal.request()
        XCTAssertTrue(signal.isRequested)
    }

    func testRequestFromAnotherThreadIsSeenByTheWaiter() {
        let signal = StopSignal()
        let done = expectation(description: "el hilo de espera ve la parada")
        Thread {
            while !signal.isRequested { Thread.sleep(forTimeInterval: 0.001) }
            done.fulfill()
        }.start()
        signal.request()
        wait(for: [done], timeout: 5)
    }
}

final class Ipv4PlanTests: XCTestCase {
    func testAddsTheSubnetRouteThatIosDoesNotAdd() {
        let plan = Ipv4Plan(addrs: ["10.64.0.5/24"], routes: [])
        XCTAssertEqual(plan.addresses, ["10.64.0.5"])
        XCTAssertEqual(plan.masks, ["255.255.255.0"])
        XCTAssertEqual(plan.routes, [.init(destination: "10.64.0.0", mask: "255.255.255.0")])
    }

    func testHostAddressGetsNoSubnetRoute() {
        let plan = Ipv4Plan(addrs: ["10.64.0.5/32"], routes: [])
        XCTAssertEqual(plan.masks, ["255.255.255.255"])
        XCTAssertEqual(plan.routes, [])
    }

    func testIpv6IsLeftOutBecauseTheV4SettingsRejectIt() {
        let plan = Ipv4Plan(addrs: ["10.64.0.5/24", "fd64::5/64"], routes: ["fd64::/64", "10.65.0.0/16"])
        XCTAssertEqual(plan.addresses, ["10.64.0.5"])
        XCTAssertEqual(
            plan.routes,
            [.init(destination: "10.64.0.0", mask: "255.255.255.0"), .init(destination: "10.65.0.0", mask: "255.255.0.0")]
        )
    }

    func testMalformedEntriesAreIgnored() {
        let plan = Ipv4Plan(addrs: ["10.64.0.5", "nope/24", "10.64.0.6/24/1"], routes: ["", "10.0.0.0"])
        XCTAssertEqual(plan.addresses, [])
        XCTAssertEqual(plan.routes, [])
    }

    func testNetworkMasksTheHostBits() {
        XCTAssertEqual(Ipv4Plan.network("192.168.7.200", prefix: 20), "192.168.0.0")
        XCTAssertEqual(Ipv4Plan.network("10.1.2.3", prefix: 0), "0.0.0.0")
        XCTAssertNil(Ipv4Plan.network("not-an-ip", prefix: 24))
    }

    func testMaskForEveryEdgePrefix() {
        XCTAssertEqual(Ipv4Plan.mask(prefix: 0), "0.0.0.0")
        XCTAssertEqual(Ipv4Plan.mask(prefix: 10), "255.192.0.0")
        XCTAssertEqual(Ipv4Plan.mask(prefix: 32), "255.255.255.255")
        XCTAssertEqual(Ipv4Plan.mask(prefix: 40), "255.255.255.255")
    }

    func testExtraRoutesAreNormalizedToTheirNetwork() {
        let plan = Ipv4Plan(addrs: [], routes: ["10.65.1.5/16", "10.1.2.3/32", "10.9.9.9/0"])
        XCTAssertEqual(plan.routes, [
            .init(destination: "10.65.0.0", mask: "255.255.0.0"),
            .init(destination: "10.1.2.3", mask: "255.255.255.255"),
            .init(destination: "0.0.0.0", mask: "0.0.0.0"),
        ])
    }

    func testPrefixOutsideZeroToThirtyTwoIsRejected() {
        let plan = Ipv4Plan(addrs: ["10.0.0.1/33", "10.0.0.2/-1", "10.0.0.3/abc"], routes: ["10.1.0.0/33", "10.2.0.0/-1"])
        XCTAssertEqual(plan.addresses, [])
        XCTAssertEqual(plan.masks, [])
        XCTAssertEqual(plan.routes, [])
    }

    func testPrefixZeroAndThirtyTwoAreAccepted() {
        let plan = Ipv4Plan(addrs: ["10.0.0.1/0", "10.0.0.2/32"], routes: [])
        XCTAssertEqual(plan.addresses, ["10.0.0.1", "10.0.0.2"])
        XCTAssertEqual(plan.masks, ["0.0.0.0", "255.255.255.255"])
        XCTAssertEqual(plan.routes, [Ipv4Plan.Route(destination: "0.0.0.0", mask: "0.0.0.0")])
    }
}

final class Ipv6PlanTests: XCTestCase {
    func testAddsTheSubnetRouteThatIosDoesNotAdd() {
        let plan = Ipv6Plan(addrs: ["fd64:1:2::5/64"], routes: [])
        XCTAssertEqual(plan.addresses, ["fd64:1:2::5"])
        XCTAssertEqual(plan.prefixes, [64])
        XCTAssertEqual(plan.routes, [.init(destination: "fd64:1:2::", prefix: 64)])
    }

    func testHostAddressGetsNoSubnetRoute() {
        let plan = Ipv6Plan(addrs: ["fd64::5/128"], routes: [])
        XCTAssertEqual(plan.prefixes, [128])
        XCTAssertEqual(plan.routes, [])
    }

    func testIpv4AndMalformedEntriesAreIgnored() {
        let plan = Ipv6Plan(
            addrs: ["10.64.0.5/24", "fd64::5", "nope/64", "fd64::6/129", "fd64::7/64/1"],
            routes: ["10.65.0.0/16", "", "fd64:2::/48"]
        )
        XCTAssertEqual(plan.addresses, [])
        XCTAssertEqual(plan.routes, [.init(destination: "fd64:2::", prefix: 48)])
    }

    func testNetworkMasksTheHostBitsInsideAByte() {
        XCTAssertEqual(Ipv6Plan.network("fe80::ffff", prefix: 10), "fe80::")
        XCTAssertEqual(Ipv6Plan.network("fd64:1:2:3::9", prefix: 52), "fd64:1:2::")
        XCTAssertEqual(Ipv6Plan.network("fd64::5", prefix: 0), "::")
        XCTAssertNil(Ipv6Plan.network("10.0.0.1", prefix: 24))
    }

    func testExtraRoutesAreNormalizedToTheirNetwork() {
        let plan = Ipv6Plan(addrs: [], routes: ["fd64:1:2::5/64", "fd64::9/128"])
        XCTAssertEqual(plan.routes, [.init(destination: "fd64:1:2::", prefix: 64), .init(destination: "fd64::9", prefix: 128)])
    }
}
