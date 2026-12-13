// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import XCTest
@testable import TunnelLogic

final class SessionSlotTests: XCTestCase {
    func testAdoptedSessionIsHandedBackOnStopAndDroppedAfterRelease() {
        var slot = SessionSlot<String, Int>()
        XCTAssertTrue(slot.adopt("motor", 1))
        XCTAssertEqual(slot.requestStop(), "motor")
        slot.release()
        XCTAssertNil(slot.engine)
        XCTAssertNil(slot.channels)
    }

    func testStopThatArrivesBeforeAdoptMakesAdoptRefuseAndStoresNothing() {
        var slot = SessionSlot<String, Int>()
        XCTAssertNil(slot.requestStop())
        XCTAssertFalse(slot.adopt("motor", 1))
        XCTAssertNil(slot.engine)
        XCTAssertNil(slot.channels)
    }

    func testAStopAfterAFailedStartThatAlreadyStoppedFindsNothing() {
        var slot = SessionSlot<String, Int>()
        _ = slot.adopt("motor", 1)
        // El arranque falla después de adoptar y para el motor él mismo.
        XCTAssertEqual(slot.requestStop(), "motor")
        slot.release()
        // Si iOS llama después a `stopTunnel`, no hay nada que parar dos veces.
        XCTAssertNil(slot.requestStop())
    }

    func testSessionStaysUntilReleasedSoAFailedStopCanBeRetried() {
        var slot = SessionSlot<String, Int>()
        _ = slot.adopt("motor", 1)
        XCTAssertEqual(slot.requestStop(), "motor")
        XCTAssertEqual(slot.engine, "motor")
    }
}
