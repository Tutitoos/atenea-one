// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.content.Intent
import android.net.VpnService
import android.os.Bundle
import com.getcapacitor.BridgeActivity

/** La SPA de escritorio dentro del WebView de Capacitor (ADR-036), con el plugin `Atenea` como único puente. */
class MainActivity : BridgeActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        // Antes de `super.onCreate`: Capacitor carga los plugins registrados ahí.
        registerPlugin(AteneaPlugin::class.java)
        super.onCreate(savedInstanceState)
        // Laboratorio del spike (scripts/mobile/android-lab.sh), hasta que el alta de la SPA lo sustituya:
        // `am start -n one.atenea.spike/.MainActivity --ez connect true` arranca la red de `files/atenea/`.
        if (intent.getBooleanExtra("connect", false)) {
            val consent = VpnService.prepare(this)
            if (consent != null) startActivityForResult(consent, REQUEST_VPN) else AteneaVpnService.start(this, null)
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQUEST_VPN && resultCode == RESULT_OK) AteneaVpnService.start(this, null)
    }

    private companion object {
        const val REQUEST_VPN = 1
    }
}
