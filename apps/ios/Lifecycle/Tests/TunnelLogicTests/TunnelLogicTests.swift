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
}
