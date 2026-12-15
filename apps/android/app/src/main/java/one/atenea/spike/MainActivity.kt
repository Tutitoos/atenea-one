// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.os.Bundle
import com.getcapacitor.BridgeActivity

/** La SPA de escritorio dentro del WebView de Capacitor (ADR-036), con el plugin `Atenea` como único puente. */
class MainActivity : BridgeActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // Antes de `super.onCreate`: Capacitor carga los plugins registrados ahí.
        registerPlugin(AteneaOnePlugin::class.java)
        super.onCreate(savedInstanceState)
    }
}
