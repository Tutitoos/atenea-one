// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import android.util.Log
import uniffi.atenea_one_mobile.MobileException
import uniffi.atenea_one_mobile.NetworkSnapshot
import uniffi.atenea_one_mobile.Session
import uniffi.atenea_one_mobile.StatusSnapshot
import uniffi.atenea_one_mobile.TunChannels
import uniffi.atenea_one_mobile.networkStartConfig
import uniffi.atenea_one_mobile.notificationsGet
import uniffi.atenea_one_mobile.start
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/**
 * Spike del ADR-035: el motor de `atenea-one-mobile` corre en este proceso con un TUN por canales y
 * esta clase hace de puente entre el descriptor de `VpnService` y esos canales.
 *
 * La configuración la deja el alta de la SPA (`network_join`) en `files/atenea/<red>/`.
 */
class AteneaOneVpnService : VpnService() {
    // El estado de «qué arranque vive y qué recursos tiene» está en `TunnelLifecycle` (con tests de JVM): aquí solo se
    // ejecuta lo que decide.
    private val lifecycle = TunnelLifecycle<Session, ParcelFileDescriptor>()

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            shutdown()
            stopSelf()
        } else {
            // Quien pidió este arranque espera su respuesta; un intent sin petición no tiene a quién avisar.
            val onResult = pendingResults.remove(intent?.getIntExtra(EXTRA_REQUEST, 0) ?: 0) ?: nobody
            val requested = intent?.getStringExtra(EXTRA_NETWORK)
            if (requested == null) {
                onResult("Falta la red que arrancar.")
            } else {
                when (val decision = lifecycle.request(requested, onResult)) {
                    // Un solo túnel a la vez: pedir otra red mientras hay una en marcha no se ignora en silencio.
                    is TunnelLifecycle.Decision.OtherNetwork ->
                        onResult("Ya hay otra red conectada: desconéctala antes de conectar esta.")
                    is TunnelLifecycle.Decision.Connected -> onResult(null)
                    // Si aún conecta, el resultado llega a quien lo pidió al terminar el arranque.
                    is TunnelLifecycle.Decision.Connecting -> {}
                    is TunnelLifecycle.Decision.Start -> {
                        enterForeground()
                        launch(decision.run)
                    }
                }
            }
        }
        return START_NOT_STICKY
    }

    private fun launch(run: TunnelLifecycle.Run<Session, ParcelFileDescriptor>) {
        thread(name = "atenea-one-start") {
            val error = try {
                bringUp(run)
            } catch (e: MobileException) {
                userText(e)
            } catch (e: Exception) {
                Log.e(TAG, "arranque", e)
                e.message ?: "No se pudo levantar el túnel."
            }
            if (error != null) {
                close(lifecycle.stop(run))
            }
            lifecycle.finish(run).forEach { it(error) }
        }
    }

    override fun onDestroy() {
        shutdown()
        super.onDestroy()
    }

    // Otra VPN (o el usuario) quitó el permiso: el descriptor ya está muerto y el servicio no debe quedar «conectado».
    override fun onRevoke() {
        shutdown()
        stopSelf()
        super.onRevoke()
    }

    /** Ejecuta [body] con el descriptor vigente y lo suelta; `false` si ya hubo parada. Cierra el que ya nadie usa. */
    private fun withTunnel(run: TunnelLifecycle.Run<Session, ParcelFileDescriptor>, body: (ParcelFileDescriptor) -> Unit): Boolean {
        val pfd = lifecycle.acquireTunnel(run) ?: return false
        try {
            body(pfd)
        } finally {
            runCatching { lifecycle.releaseTunnel(run, pfd)?.close() }
        }
        return true
    }

    /** Configuración de la VPN que pide el motor. Se monta al conectar y de nuevo cuando la red cambia. */
    private fun vpnBuilder(net: NetworkSnapshot): Builder {
        val builder = Builder().setSession("Atenea").setMtu(net.mtu.toInt())
        for (a in net.addrs) {
            val (ip, len) = a.split("/")
            builder.addAddress(ip, len.toInt())
        }
        for (r in net.routes) {
            val (ip, len) = r.split("/")
            builder.addRoute(ip, len.toInt())
        }
        // Sin dominios de enrutamiento (la API no los ofrece): los servidores de la red resuelven todo mientras el
        // túnel está activo (ADR-041).
        for (d in net.dnsServers) builder.addDnsServer(d)
        for (d in net.dnsDomains) builder.addSearchDomain(d)
        // Opción A del spike: el propio proceso queda fuera de la VPN, así sus sockets (UDP al par,
        // HTTPS al coordinador) no se meten en el túnel que ellos mismos sostienen.
        builder.addDisallowedApplication(packageName)
        return builder
    }

    /** Monta otra vez la VPN si el motor pide otra red; devuelve la red montada. Si Android la rechaza, sigue la vieja. */
    private fun refreshNetwork(
        run: TunnelLifecycle.Run<Session, ParcelFileDescriptor>,
        applied: NetworkSnapshot,
        wanted: NetworkSnapshot,
    ): NetworkSnapshot {
        if (wanted == applied || wanted.addrs.isEmpty()) return applied
        val pfd = try {
            vpnBuilder(wanted).establish()
        } catch (e: Exception) {
            Log.w(TAG, "reaplicar la red", e)
            null
        } ?: return applied
        val replaced = lifecycle.replaceTunnel(run, pfd)
        runCatching { replaced.close?.close() }
        if (!replaced.accepted) return applied
        Log.i(TAG, "red cambiada: ${wanted.addrs.size} direcciones, ${wanted.routes.size} rutas, ${wanted.dnsServers.size} DNS, MTU ${wanted.mtu}")
        return wanted
    }

    // El túnel debe sobrevivir con la app en segundo plano: servicio en primer plano de tipo `specialUse` (el subtipo
    // está en el manifiesto). Se llama antes de lanzar el arranque; `close` lo deja al parar.
    private fun enterForeground() {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(FOREGROUND_CHANNEL, "Conexión VPN", NotificationManager.IMPORTANCE_LOW))
        val notification = Notification.Builder(this, FOREGROUND_CHANNEL)
            .setSmallIcon(android.R.drawable.ic_lock_lock)
            .setContentTitle("Atenea One")
            .setContentText("VPN en marcha")
            .setOngoing(true)
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(FOREGROUND_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(FOREGROUND_ID, notification)
        }
    }

    // Se ejecuta fuera del hilo principal: espera al motor y al primer estado de red. Devuelve el motivo si no
    // consigue levantar el túnel (`null` = establecido); el llamador limpia el motor a medio arrancar.
    private fun bringUp(run: TunnelLifecycle.Run<Session, ParcelFileDescriptor>): String? {
        val root = File(filesDir, "atenea")
        StorageKey.ensure(this, root.absolutePath)
        // La configuración la deja el alta de la SPA (`network_join`).
        val config = networkStartConfig(root.absolutePath, run.network)
        val tun = TunChannels()
        // Una parada anterior puede seguir liberando el motor, cuya plaza es única por proceso.
        stops.drain()
        val s = start(config, tun)
        // Una parada que llegó durante el arranque no encontró sesión que parar: la paramos aquí.
        if (!lifecycle.adoptSession(run, s)) {
            runCatching { s.stop() }.onFailure { Log.w(TAG, "stop", it) }
            return "Se desconectó antes de terminar de conectar."
        }
        live = s
        // Antes de montar la VPN: una ruta aprobada que solape la LAN actual no debe llegar a instalarse.
        runCatching { s.setLocalPrefixes(LocalNetworks.prefixes(this)) }.onFailure { Log.w(TAG, "redes locales", it) }
        if (BuildConfig.DEBUG) Log.d(TAG, "motor arrancado: ${s.status()}")

        // El motor aplica la configuración firmada y deja en `network_state` lo que hay que montar.
        val deadline = System.currentTimeMillis() + 30_000
        var net = s.networkState()
        while (net.addrs.isEmpty() && System.currentTimeMillis() < deadline && !run.stopped) {
            val st = s.status()
            if (st is StatusSnapshot.Failed) {
                Log.e(TAG, "motor fallido: ${st.reason}")
                return "El motor ha fallado: ${st.reason}"
            }
            Thread.sleep(100)
            net = s.networkState()
        }
        if (run.stopped) return "Se desconectó antes de terminar de conectar."
        if (net.addrs.isEmpty()) {
            Log.e(TAG, "sin configuración vigente tras 30 s")
            return "El servidor no ha dado una configuración vigente en 30 s: ¿está aprobado este dispositivo?"
        }
        Log.i(TAG, "red pedida: ${net.addrs.size} direcciones, ${net.routes.size} rutas, ${net.dnsServers.size} DNS, MTU ${net.mtu}")

        val pfd = vpnBuilder(net).establish() ?: kotlin.run {
            Log.e(TAG, "establish() devolvió null: falta el permiso de VPN")
            return "Android no ha concedido el permiso de VPN."
        }
        if (!lifecycle.adoptTunnel(run, pfd)) {
            runCatching { pfd.close() }
            return "Se desconectó antes de terminar de conectar."
        }
        Log.i(TAG, "VPN establecida")

        // `Os.read` y `Os.write` en vez de FileInputStream: el descriptor del TUN puede ser no
        // bloqueante, y `FileInputStream` lo tomó por fin de fichero (devolvió 0 al instante).
        thread(name = "atenea-one-tun-in") {
            val buf = ByteArray(65_535)
            var ended = false
            try {
                // Cada vuelta toma el descriptor vigente. Tras un cambio de red se lee el viejo hasta que no le llega nada
                // durante una espera; después se suelta y se cierra.
                while (!ended) {
                    val used = withTunnel(run) { pfd ->
                        val fd = pfd.fileDescriptor
                        while (!run.stopped) {
                            try {
                                val n = Os.read(fd, buf, 0, buf.size)
                                if (n <= 0) { Log.w(TAG, "lectura del túnel devolvió $n"); ended = true; break }
                                tun.pushPacket(buf.copyOf(n))
                            } catch (e: ErrnoException) {
                                if (e.errno != OsConstants.EAGAIN) throw e
                                // Plazo finito: así se ve pronto una parada o un descriptor nuevo.
                                val ready = Os.poll(arrayOf(StructPollfd().apply { this.fd = fd; events = OsConstants.POLLIN.toShort() }), 500)
                                if (ready == 0) break
                            }
                        }
                    }
                    if (!used) break
                }
            } catch (e: Exception) {
                if (!run.stopped) Log.w(TAG, "lectura del túnel", e)
            }
            if (!run.stopped) tun.endInput() // el descriptor murió: el motor pasa a Failed
        }
        thread(name = "atenea-one-tun-out") {
            pumpOutbound(
                next = { tun.nextOutbound() },
                write = { p ->
                    withTunnel(run) { pfd ->
                        try {
                            Os.write(pfd.fileDescriptor, p, 0, p.size)
                        } catch (e: ErrnoException) {
                            // Cola del TUN llena: se descarta, como en el motor.
                            if (e.errno != OsConstants.EAGAIN) throw e
                        }
                    }
                },
                stopped = { run.stopped },
                fail = { e ->
                    Log.w(TAG, "escritura del túnel", e)
                    tun.endInput() // el motor pasa a Failed y el hilo de estado cierra el servicio
                },
            )
        }
        thread(name = "atenea-one-status") {
            var last: Any? = null
            var tick = 0
            var applied = net
            while (!run.stopped) {
                val st = s.status()
                if (st != last) { if (BuildConfig.DEBUG) Log.d(TAG, "estado: $st"); last = st }
                if (st is StatusSnapshot.Failed) {
                    // El motor terminó (p. ej. el descriptor murió): sin esto el servicio seguía «conectado» y bloqueaba otro arranque.
                    Log.e(TAG, "motor fallido: ${st.reason}")
                    // Última muestra: el motor ya no contesta y `notices` avisa una vez si la red estaba conectada.
                    showNotices(s, root)
                    close(lifecycle.stop(run))
                    break
                }
                applied = refreshNetwork(run, applied, s.networkState())
                // Cada 5 s: las redes locales (el núcleo cede ante ellas) y `notices`, que siempre avanza su estado
                // y solo se muestra si el usuario lo activó.
                if (tick++ % 5 == 0) {
                    runCatching { s.setLocalPrefixes(LocalNetworks.prefixes(this)) }.onFailure { Log.w(TAG, "redes locales", it) }
                    showNotices(s, root)
                }
                Thread.sleep(1000)
            }
        }
        return null
    }

    /** Avanza `notices` siempre y entrega los textos solo si el usuario activó los avisos. */
    private fun showNotices(s: Session, root: File) {
        runCatching {
            val texts = s.notices()
            if (notificationsGet(root.absolutePath)) texts.forEach { Notices.show(this, it) }
        }.onFailure { Log.w(TAG, "avisos", it) }
    }

    private fun shutdown() = close(lifecycle.stopCurrent(), stopService = false)

    /** Cierra lo entregado por una parada. `stopService = false` cuando quien llama ya para o destruye el servicio. */
    private fun close(resources: TunnelLifecycle.Resources<Session, ParcelFileDescriptor>, stopService: Boolean = true) {
        val s = resources.session
        if (s != null && live === s) live = null
        // Parar el motor espera hasta 5 s: no en el hilo que llama, que puede ser el principal.
        stops.submit {
            runCatching { s?.stop() }.onFailure { Log.w(TAG, "stop", it) }
            runCatching { resources.tunnel?.close() }
        }
        // Otro arranque ya está en marcha: su notificación y el servicio siguen siendo suyos.
        if (!resources.idle) return
        stopForeground(STOP_FOREGROUND_REMOVE)
        if (stopService) stopSelf()
    }

    companion object {
        const val TAG = "atenea-one"
        const val ACTION_STOP = "one.atenea.spike.STOP"
        private const val FOREGROUND_CHANNEL = "vpn"

        /** Del proceso y no del servicio: una instancia nueva espera también a las paradas de la anterior. */
        private val stops = StopQueue()

        // Los avisos de `Notices` van con etiqueta (su texto) y sin este id; el de primer plano no colisiona con ellos.
        private const val FOREGROUND_ID = 100_000
        private const val EXTRA_NETWORK = "network"
        private const val EXTRA_REQUEST = "request"

        /** Callbacks de las peticiones de arranque aún no atendidas; el intent lleva solo el id de la suya. */
        private val pendingResults = ConcurrentHashMap<Int, (String?) -> Unit>()
        private val nextRequest = AtomicInteger()
        private val nobody: (String?) -> Unit = {}

        /** Sesión del túnel en marcha, para `device_ping` desde el plugin (mismo proceso). */
        @Volatile private var live: Session? = null

        /** Cinco ecos al par por el túnel en marcha; el texto de error es el que ve el usuario. */
        fun ping(address: String): String =
            (live ?: throw IllegalStateException("Conecta la red para probar la conexión.")).ping(address)

        /** Arranca la red elegida (id, prefijo o nombre) y avisa una sola vez del resultado. */
        fun start(context: Context, network: String, onResult: (String?) -> Unit) {
            val request = nextRequest.incrementAndGet()
            pendingResults[request] = onResult
            context.startService(
                Intent(context, AteneaOneVpnService::class.java).putExtra(EXTRA_NETWORK, network).putExtra(EXTRA_REQUEST, request)
            )
        }
    }
}
