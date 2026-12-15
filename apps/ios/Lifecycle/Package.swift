// swift-tools-version:5.9
// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import PackageDescription

// La lógica de la extensión de túnel que no necesita NetworkExtension ni el motor, para probarla con `swift test`
// sin dispositivo. Los mismos ficheros entran en el objetivo de la extensión (`project.yml`).
let package = Package(
    name: "AteneaOneTunnelLogic",
    platforms: [.macOS(.v13), .iOS(.v16)],
    targets: [
        .target(name: "TunnelLogic"),
        .testTarget(name: "TunnelLogicTests", dependencies: ["TunnelLogic"]),
    ]
)
