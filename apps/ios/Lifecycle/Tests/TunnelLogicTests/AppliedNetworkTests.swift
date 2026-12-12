// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import XCTest
@testable import TunnelLogic

final class AppliedNetworkTests: XCTestCase {
    func testAFailedApplyKeepsTheOldNetworkAndRetriesTheSameOne() {
        var mounted = AppliedNetwork("a")
        var calls: [String] = []
        XCTAssertFalse(mounted.sync("b", mountable: true) { calls.append($0); return false })
        XCTAssertEqual(mounted.value, "a")
        XCTAssertTrue(mounted.sync("b", mountable: true) { calls.append($0); return true })
        XCTAssertEqual(mounted.value, "b")
        XCTAssertEqual(calls, ["b", "b"])
    }

    func testTheLatestNetworkWinsAfterAChangeDuringTheWait() {
        var mounted = AppliedNetwork("a")
        var calls: [String] = []
        // Mientras se aplicaba «b» el motor pasó a «c»: el siguiente ciclo monta «c», no se queda en «b».
        XCTAssertTrue(mounted.sync("b", mountable: true) { calls.append($0); return true })
        XCTAssertTrue(mounted.sync("c", mountable: true) { calls.append($0); return true })
        XCTAssertEqual(mounted.value, "c")
        XCTAssertEqual(calls, ["b", "c"])
    }

    func testNothingIsAppliedWhenUnchangedOrNotMountable() {
        var mounted = AppliedNetwork("a")
        XCTAssertFalse(mounted.sync("a", mountable: true) { _ in XCTFail("ya montada"); return true })
        XCTAssertFalse(mounted.sync("b", mountable: false) { _ in XCTFail("sin direcciones"); return true })
        XCTAssertEqual(mounted.value, "a")
    }
}
