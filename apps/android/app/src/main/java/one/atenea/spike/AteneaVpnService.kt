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
import uniffi.atenea_mobile.MobileException
import uniffi.atenea_mobile.Session
import uniffi.atenea_mobile.StatusSnapshot
import uniffi.atenea_mobile.TunChannels
import uniffi.atenea_mobile.networkStartConfig
import uniffi.atenea_mobile.notificationsGet
import uniffi.atenea_mobile.start
import java.io.File
import kotlin.concurrent.thread

/**
 * Spike del ADR-035: el motor de `atenea-mobile` corre en este proceso con un TUN por canales y
 * esta clase hace de puente entre el descriptor de `VpnService` y esos canales.
 *
 * La configuración la deja el alta de la SPA (`network_join`) en `files/atenea/<red>/`.
 */
class AteneaVpnService : VpnService() {
    // El motor, el descriptor y el hilo de arranque los tocan el hilo principal (`onStartCommand`, `onRevoke`,
    // `onDestroy`) y el de arranque: `lifecycle` hace atómico «¿se paró ya?» + «guardar lo creado», y `@Volatile`
    // da visibilidad a las lecturas sueltas.
    private val lifecycle = Any()
    @Volatile private var session: Session? = null
    @Volatile private var channels: TunChannels? = null
    @Volatile private var tunnel: ParcelFileDescriptor? = null
    @Volatile private var worker: Thread? = null

    @Volatile private var stopping = false
    @Volatile private var network: String? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            shutdown()
            report("Se desconectó antes de terminar de conectar.") // sin efecto si nadie espera
            stopSelf()
        } else {
            val requested = intent?.getStringExtra(EXTRA_NETWORK)
            val running = network
            if (requested == null) {
                report("Falta la red que arrancar.")
            } else if (worker != null) {
                // Un solo túnel a la vez: pedir otra red mientras hay una en marcha no se ignora en silencio.
                if (running != requested) {
                    report("Ya hay otra red conectada: desconéctala antes de conectar esta.")
                } else if (tunnel != null) {
                    report(null)
                } // Si aún conecta, el resultado llega a todos los que lo pidieron al terminar el arranque.
            } else {
                network = requested
                worker = thread(name = "atenea-start") {
                    val error = try {
                        bringUp(requested)
                    } catch (e: MobileException) {
                        userText(e)
                    } catch (e: Exception) {
                        Log.e(TAG, "arranque", e)
                        e.message ?: "No se pudo levantar el túnel."
                    }
                    if (error != null) {
                        shutdown()
                        stopSelf()
                    }
                    report(error)
                }
            }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        shutdown()
        super.onDestroy()
    }

    // Otra VPN (o el usuario) quitó el permiso: el descriptor ya está muerto y el servicio no debe quedar «conectado».
    override fun onRevoke() {
        shutdown()
        super.onRevoke()
    }

    // Se ejecuta fuera del hilo principal: espera al motor y al primer estado de red. Devuelve el motivo si no
    // consigue levantar el túnel (`null` = establecido); el llamador limpia el motor a medio arrancar.
    private fun bringUp(network: String): String? {
        val root = File(filesDir, "atenea")
        StorageKey.ensure(this, root.absolutePath)
        // La configuración la deja el alta de la SPA (`network_join`).
        val config = networkStartConfig(root.absolutePath, network)
        val tun = TunChannels()
        val s = start(config, tun)
        synchronized(lifecycle) {
            // Una parada que llegó durante el arranque no encontró sesión que parar: la paramos aquí.
            if (stopping) {
                runCatching { s.stop() }.onFailure { Log.w(TAG, "stop", it) }
                return "Se desconectó antes de terminar de conectar."
            }
            channels = tun
            session = s
            live = s
        }
        Log.i(TAG, "motor arrancado: ${s.status()}")

        // El motor aplica la configuración firmada y deja en `network_state` lo que hay que montar.
        val deadline = System.currentTimeMillis() + 30_000
        var net = s.networkState()
        while (net.addrs.isEmpty() && System.currentTimeMillis() < deadline && !stopping) {
            val st = s.status()
            if (st is StatusSnapshot.Failed) {
                Log.e(TAG, "motor fallido: ${st.reason}")
                return "El motor ha fallado: ${st.reason}"
            }
            Thread.sleep(100)
            net = s.networkState()
        }
        if (stopping) return "Se desconectó antes de terminar de conectar."
        if (net.addrs.isEmpty()) {
            Log.e(TAG, "sin configuración vigente tras 30 s: ${s.status()}")
            return "El servidor no ha dado una configuración vigente en 30 s: ¿está aprobado este dispositivo?"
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
            return "Android no ha concedido el permiso de VPN."
        }
        synchronized(lifecycle) {
            if (stopping) {
                runCatching { pfd.close() }
                return "Se desconectó antes de terminar de conectar."
            }
            tunnel = pfd
        }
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
            var tick = 0
            while (!stopping) {
                val st = s.status()
                if (st != last) { Log.i(TAG, "estado: $st"); last = st }
                if (st is StatusSnapshot.Failed) {
                    // El motor terminó (p. ej. el descriptor murió): sin esto el servicio seguía «conectado» y bloqueaba otro arranque.
                    Log.e(TAG, "motor fallido: ${st.reason}")
                    shutdown()
                    stopSelf()
                    break
                }
                // Cada 5 s: las redes locales (el núcleo cede ante ellas) y `notices`, que siempre avanza su estado
                // y solo se muestra si el usuario lo activó.
                if (tick++ % 5 == 0) {
                    runCatching { s.setLocalPrefixes(LocalNetworks.prefixes(this)) }.onFailure { Log.w(TAG, "redes locales", it) }
                    runCatching {
                        val texts = s.notices()
                        if (notificationsGet(root.absolutePath)) texts.forEach { Notices.show(this, it) }
                    }.onFailure { Log.w(TAG, "avisos", it) }
                }
                Thread.sleep(1000)
            }
        }
        return null
    }

    private fun shutdown() {
        val s: Session?
        val t: ParcelFileDescriptor?
        synchronized(lifecycle) {
            stopping = true
            s = session
            t = tunnel
            session = null
            channels = null
            tunnel = null
            live = null
            worker = null
            network = null
        }
        runCatching { s?.stop() }.onFailure { Log.w(TAG, "stop", it) }
        runCatching { t?.close() }
    }

    companion object {
        const val TAG = "atenea"
        const val ACTION_STOP = "one.atenea.spike.STOP"
        private const val EXTRA_NETWORK = "network"

        /** Quien espera el resultado del último arranque; `null` = túnel establecido, texto = por qué no. */
        @Volatile private var pending: ((String?) -> Unit)? = null

        /** Sesión del túnel en marcha, para `device_ping` desde el plugin (mismo proceso). */
        @Volatile private var live: Session? = null

        /** Cinco ecos al par por el túnel en marcha; el texto de error es el que ve el usuario. */
        fun ping(address: String): String =
            (live ?: throw IllegalStateException("Conecta la red para probar la conexión.")).ping(address)

        /** Arranca la red elegida (id, prefijo o nombre) y avisa una sola vez del resultado. */
        fun start(context: Context, network: String, onResult: (String?) -> Unit) {
            // Una segunda petición mientras la primera conecta no debe quitarle su respuesta.
            val previous = pending
            pending = if (previous == null) onResult else ({ error: String? -> previous(error); onResult(error) })
            context.startService(Intent(context, AteneaVpnService::class.java).putExtra(EXTRA_NETWORK, network))
        }

        private fun report(error: String?) {
            val callback = pending
            pending = null
            callback?.invoke(error)
        }
    }
}
