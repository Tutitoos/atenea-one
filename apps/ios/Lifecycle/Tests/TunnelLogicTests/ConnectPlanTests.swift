// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import XCTest
@testable import TunnelLogic

final class ConnectPlanTests: XCTestCase {
    func testTheSameNetworkIsNotStartedAgain() {
        XCTAssertEqual(ConnectPlan.decide(state: .connected, active: "casa", wanted: "casa"), .done)
        XCTAssertEqual(ConnectPlan.decide(state: .connecting, active: "casa", wanted: "casa"), .waitCurrent)
        XCTAssertEqual(ConnectPlan.decide(state: .reasserting, active: "casa", wanted: "casa"), .waitCurrent)
    }

    func testAnotherNetworkIsRefusedWhileOneIsActive() {
        for state in [VPNState.connected, .connecting, .reasserting] {
            XCTAssertEqual(ConnectPlan.decide(state: state, active: "casa", wanted: "oficina"), .otherNetwork)
        }
    }

    func testAStoppedOrStoppingTunnelStarts() {
        XCTAssertEqual(ConnectPlan.decide(state: .disconnected, active: "casa", wanted: "oficina"), .start)
        XCTAssertEqual(ConnectPlan.decide(state: .invalid, active: nil, wanted: "casa"), .start)
        XCTAssertEqual(ConnectPlan.decide(state: .disconnecting, active: "casa", wanted: "casa"), .waitStopped)
    }

    func testAFastFailureIsSeenEvenWithoutConnecting() {
        // Antes del primer aviso, «desconectado» es el estado previo al arranque, no un fallo.
        XCTAssertNil(ConnectOutcome.of(.disconnected, changed: false))
        // Tras el arranque desde desconectada, un aviso que ya muestra «desconectado» es un fallo aunque no se viera
        // «conectando».
        XCTAssertEqual(ConnectOutcome.of(.disconnected, changed: true), .failed)
        XCTAssertEqual(ConnectOutcome.of(.invalid, changed: true), .failed)
        XCTAssertEqual(ConnectOutcome.of(.connected, changed: false), .connected)
        XCTAssertNil(ConnectOutcome.of(.connecting, changed: true))
        XCTAssertNil(ConnectOutcome.of(.reasserting, changed: true))
    }
}
