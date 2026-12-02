// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.app.Activity
import android.content.Intent
import android.net.VpnService
import android.os.Bundle
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

/** Interruptor mínimo del spike: pide el permiso de VPN y arranca o para el servicio. */
class MainActivity : Activity() {
    private lateinit var label: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        label = TextView(this).apply { text = "Atenea spike: parado"; textSize = 18f }
        val on = Button(this).apply { text = "Activar"; setOnClickListener { connect() } }
        val off = Button(this).apply { text = "Parar"; setOnClickListener { disconnect() } }
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(48, 96, 48, 48)
            addView(label); addView(on); addView(off)
        })
        // Para automatizar: `am start -n one.atenea.spike/.MainActivity --ez connect true`.
        if (intent.getBooleanExtra("connect", false)) connect()
    }

    private fun connect() {
        val consent = VpnService.prepare(this)
        if (consent != null) startActivityForResult(consent, REQUEST_VPN) else start()
    }

    private fun disconnect() {
        startService(Intent(this, AteneaVpnService::class.java).setAction(AteneaVpnService.ACTION_STOP))
        label.text = "Atenea spike: parado"
    }

    private fun start() {
        startService(Intent(this, AteneaVpnService::class.java))
        label.text = "Atenea spike: arrancando (mira logcat -s atenea)"
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == REQUEST_VPN && resultCode == RESULT_OK) start()
    }

    private companion object {
        const val REQUEST_VPN = 1
    }
}
