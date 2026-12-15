// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
import Capacitor

/// Registra el plugin `Atenea` cuando Capacitor ya ha creado el puente con la SPA.
final class AteneaOneViewController: CAPBridgeViewController {
    override func capacitorDidLoad() {
        bridge?.registerPluginInstance(AteneaOnePlugin())
    }
}
