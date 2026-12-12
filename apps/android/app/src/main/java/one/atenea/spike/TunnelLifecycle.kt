// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

/**
 * Qué arranque está vivo y qué recursos le pertenecen. No toca Android ni el motor (`S` es la sesión, `T` el
 * descriptor del TUN), así que se prueba con JUnit sin emulador.
 *
 * Cada arranque es una [Run]: una parada solo marca la suya, y un arranque nuevo no hereda la parada del anterior.
 * Quien crea un recurso lo entrega con [adoptSession] o [adoptTunnel]; si devuelve `false` ya hubo una parada y el
 * recurso es suyo para cerrarlo (nadie más lo conoce).
 * Cada lectura o escritura toma el descriptor vigente con [acquireTunnel] y lo suelta con [releaseTunnel]. Un cambio de
 * red lo sustituye con [replaceTunnel]: los usos siguientes toman el nuevo, y el viejo se entrega para cerrarlo cuando
 * nadie lo usa. Tras una parada, quien lo suelte en último lugar lo cierra; nunca se cierra con un hilo leyendo o escribiendo.
 * Quien pide un arranque deja su respuesta en el [Run] ([request]) y la recibe al terminar ([finish]), una sola vez.
 */
class TunnelLifecycle<S : Any, T : Any> {
    private val lock = Any()
    private var current: Run<S, T>? = null

    class Run<S : Any, T : Any> internal constructor(val network: String) {
        @Volatile var stopped = false
            internal set
        @Volatile internal var session: S? = null
        @Volatile internal var tunnel: T? = null
        /** Usos en curso de cada descriptor, incluidos los sustituidos; solo se toca con el lock del ciclo de vida. */
        internal val uses = java.util.IdentityHashMap<T, Int>()
        /** Quienes esperan el resultado de este arranque; solo se tocan con el lock del ciclo de vida. */
        internal val waiters = mutableListOf<(String?) -> Unit>()

        /** El descriptor ya está establecido. */
        val connected: Boolean get() = tunnel != null
    }

    /**
     * Lo que hay que cerrar tras una parada; cada recurso se entrega una sola vez. [idle] dice si ya no queda ningún
     * arranque: solo entonces el servicio quita su notificación y se para (una parada tardía de otro no lo toca).
     */
    class Resources<S : Any, T : Any>(val session: S?, val tunnel: T?, val idle: Boolean)

    /** Resultado de [replaceTunnel]: [close] es un descriptor que ya nadie usa y hay que cerrar ahora. */
    class Replacement<T : Any>(val accepted: Boolean, val close: T?)

    sealed interface Decision<S : Any, T : Any> {
        /** No había arranque: este es el nuevo y quien lo recibe debe ejecutarlo. */
        class Start<S : Any, T : Any>(val run: Run<S, T>) : Decision<S, T>
        /** Hay otra red en marcha o conectando: un solo túnel a la vez. */
        class OtherNetwork<S : Any, T : Any>(val running: String) : Decision<S, T>
        /** La misma red ya está establecida. */
        class Connected<S : Any, T : Any> : Decision<S, T>
        /** La misma red aún conecta: el resultado llega al terminar el arranque. */
        class Connecting<S : Any, T : Any> : Decision<S, T>
    }

    /** Quien pide la red espera su resultado en el arranque que la produce; si la red ya conecta o hay otra, responde al momento el llamador. */
    fun request(network: String, onResult: (String?) -> Unit): Decision<S, T> = synchronized(lock) {
        val run = current
        when {
            run == null -> Decision.Start(Run<S, T>(network).also { it.waiters += onResult; current = it })
            run.network != network -> Decision.OtherNetwork(run.network)
            run.connected -> Decision.Connected()
            else -> {
                run.waiters += onResult
                Decision.Connecting()
            }
        }
    }

    /** El arranque termina: devuelve a quien esperaba su resultado y lo olvida, así cada respuesta sale una sola vez. */
    fun finish(run: Run<S, T>): List<(String?) -> Unit> = synchronized(lock) {
        run.waiters.toList().also { run.waiters.clear() }
    }

    fun adoptSession(run: Run<S, T>, session: S): Boolean = synchronized(lock) {
        if (run.stopped) false else { run.session = session; true }
    }

    fun adoptTunnel(run: Run<S, T>, tunnel: T): Boolean = synchronized(lock) {
        if (run.stopped) false else { run.tunnel = tunnel; true }
    }

    /** Toma el descriptor vigente para una lectura o escritura; `null` si ya hubo parada. */
    fun acquireTunnel(run: Run<S, T>): T? = synchronized(lock) {
        val tunnel = run.tunnel
        if (run.stopped || tunnel == null) null else tunnel.also { run.uses[it] = (run.uses[it] ?: 0) + 1 }
    }

    /** Suelta un uso. Devuelve el descriptor si ya no es el vigente (sustitución o parada) y era su último uso. */
    fun releaseTunnel(run: Run<S, T>, tunnel: T): T? = synchronized(lock) {
        val left = (run.uses[tunnel] ?: error("descriptor sin uso registrado")) - 1
        if (left > 0) {
            run.uses[tunnel] = left
            return@synchronized null
        }
        run.uses.remove(tunnel)
        when {
            tunnel !== run.tunnel -> tunnel
            run.stopped -> tunnel.also { run.tunnel = null }
            else -> null
        }
    }

    /** Pone [tunnel] como vigente tras un cambio de red. Si ya hubo parada no se adopta y [Replacement.close] es él. */
    fun replaceTunnel(run: Run<S, T>, tunnel: T): Replacement<T> = synchronized(lock) {
        if (run.stopped) return@synchronized Replacement(false, tunnel)
        val old = run.tunnel
        run.tunnel = tunnel
        Replacement(true, old?.takeIf { run.uses[it] == null })
    }

    /** Para el arranque en curso, sea el que sea (parada del usuario, `onRevoke`, `onDestroy`). */
    fun stopCurrent(): Resources<S, T> = synchronized(lock) { current?.let { stop(it) } ?: Resources(null, null, true) }

    /** Para solo [run]: si ya hay otro arranque, ese no se toca. */
    fun stop(run: Run<S, T>): Resources<S, T> = synchronized(lock) {
        run.stopped = true
        val session = run.session
        run.session = null
        // Con hilos aún usando el descriptor, lo entrega el último que lo suelte (`releaseTunnel`): nunca se cierra bajo ellos.
        val tunnel = run.tunnel?.takeIf { run.uses[it] == null }?.also { run.tunnel = null }
        if (current === run) current = null
        Resources(session, tunnel, current == null)
    }
}
