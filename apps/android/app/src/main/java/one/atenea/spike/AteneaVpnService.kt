// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.os.ParcelFileDescriptor
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import android.util.Log
import uniffi.atenea_mobile.MobileConfig
import uniffi.atenea_mobile.Session
import uniffi.atenea_mobile.StatusSnapshot
import uniffi.atenea_mobile.TunChannels
import uniffi.atenea_mobile.networkStartConfig
import uniffi.atenea_mobile.start
import java.io.File
import kotlin.concurrent.thread

/**
 * Spike del ADR-035: el motor de `atenea-mobile` corre en este proceso con un TUN por canales y
 * esta clase hace de puente entre el descriptor de `VpnService` y esos canales.
 *
 * La configuración (claves, `config.bin` y `mobile.toml`) se deja en `files/atenea/` con
 * `scripts/mobile/android-lab.sh`; la app no sabe darse de alta todavía (fase 4).
 */
class AteneaVpnService : VpnService() {
    private var session: Session? = null
    private var channels: TunChannels? = null
    private var tunnel: ParcelFileDescriptor? = null
    private var worker: Thread? = null

    @Volatile private var stopping = false

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            shutdown()
            stopSelf()
        } else if (worker == null) {
            val network = intent?.getStringExtra(EXTRA_NETWORK)
            worker = thread(name = "atenea-start") { runCatching { bringUp(network) }.onFailure { Log.e(TAG, "arranque", it) } }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        shutdown()
        super.onDestroy()
    }

    // Se ejecuta fuera del hilo principal: espera al motor y al primer estado de red.
    private fun bringUp(network: String?) {
        val root = File(filesDir, "atenea")
        // Con red, la configuración la deja el alta de la SPA (`network_join`); sin ella, el laboratorio del spike
        // (scripts/mobile/android-lab.sh) copia `mobile.toml` y las claves a `files/atenea/`.
        val config = if (network != null) {
            networkStartConfig(root.absolutePath, network)
        } else {
            MobileConfig(root.absolutePath, File(root, "mobile.toml").readText())
        }
        val tun = TunChannels()
        channels = tun
        val s = start(config, tun)
        session = s
        Log.i(TAG, "motor arrancado: ${s.status()}")

        // El motor aplica la configuración firmada y deja en `network_state` lo que hay que montar.
        val deadline = System.currentTimeMillis() + 30_000
        var net = s.networkState()
        while (net.addrs.isEmpty() && System.currentTimeMillis() < deadline && !stopping) {
            val st = s.status()
            if (st is StatusSnapshot.Failed) {
                Log.e(TAG, "motor fallido: ${st.reason}")
                return
            }
            Thread.sleep(100)
            net = s.networkState()
        }
        if (net.addrs.isEmpty()) {
            Log.e(TAG, "sin configuración vigente tras 30 s: ${s.status()}")
            return
        }
        Log.i(TAG, "red pedida: $net")

        val builder = Builder().setSession("Atenea").setMtu(net.mtu.toInt())
        for (a in net.addrs) {
            val (ip, len) = a.split("/")
            builder.addAddress(ip, len.toInt())
        }
        for (r in net.routes) {
            val (ip, len) = r.split("/")
            builder.addRoute(ip, len.toInt())
        }
        for (d in net.dnsServers) builder.addDnsServer(d)
        for (d in net.dnsDomains) builder.addSearchDomain(d)
        // Opción A del spike: el propio proceso queda fuera de la VPN, así sus sockets (UDP al par,
        // HTTPS al coordinador) no se meten en el túnel que ellos mismos sostienen.
        builder.addDisallowedApplication(packageName)

        val pfd = builder.establish() ?: run {
            Log.e(TAG, "establish() devolvió null: falta el permiso de VPN")
            return
        }
        tunnel = pfd
        Log.i(TAG, "VPN establecida")

        // `Os.read` y `Os.write` en vez de FileInputStream: el descriptor del TUN puede ser no
        // bloqueante, y `FileInputStream` lo tomó por fin de fichero (devolvió 0 al instante).
        val fd = pfd.fileDescriptor
        thread(name = "atenea-tun-in") {
            val buf = ByteArray(65_535)
            try {
                while (!stopping) {
                    try {
                        val n = Os.read(fd, buf, 0, buf.size)
                        if (n <= 0) { Log.w(TAG, "lectura del túnel devolvió $n"); break }
                        tun.pushPacket(buf.copyOf(n))
                    } catch (e: ErrnoException) {
                        if (e.errno != OsConstants.EAGAIN) throw e
                        // Plazo finito: cerrar el descriptor no despierta un `poll` ya bloqueado, y así el bucle vuelve a mirar `stopping`.
                        Os.poll(arrayOf(StructPollfd().apply { this.fd = fd; events = OsConstants.POLLIN.toShort() }), 500)
                    }
                }
            } catch (e: Exception) {
                if (!stopping) Log.w(TAG, "lectura del túnel", e)
            }
            if (!stopping) tun.endInput() // el descriptor murió: el motor pasa a Failed
        }
        thread(name = "atenea-tun-out") {
            try {
                while (true) {
                    val p = tun.nextOutbound() ?: break
                    try {
                        Os.write(fd, p, 0, p.size)
                    } catch (e: ErrnoException) {
                        // Cola del TUN llena: se descarta, como en el motor.
                        if (e.errno != OsConstants.EAGAIN) throw e
                    }
                }
            } catch (e: Exception) {
                if (!stopping) Log.w(TAG, "escritura del túnel", e)
            }
        }
        thread(name = "atenea-status") {
            var last: Any? = null
            while (!stopping) {
                val st = s.status()
                if (st != last) { Log.i(TAG, "estado: $st"); last = st }
                Thread.sleep(1000)
            }
        }
    }

    private fun shutdown() {
        stopping = true
        runCatching { session?.stop() }.onFailure { Log.w(TAG, "stop", it) }
        runCatching { tunnel?.close() }
        session = null
        tunnel = null
        worker = null
    }

    companion object {
        const val TAG = "atenea"
        const val ACTION_STOP = "one.atenea.spike.STOP"
        private const val EXTRA_NETWORK = "network"

        /** Arranca la red elegida (id, prefijo o nombre); sin red, la del laboratorio del spike. */
        fun start(context: Context, network: String?) {
            val intent = Intent(context, AteneaVpnService::class.java)
            if (network != null) intent.putExtra(EXTRA_NETWORK, network)
            context.startService(intent)
        }
    }
}
