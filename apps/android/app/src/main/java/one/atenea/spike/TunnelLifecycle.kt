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
 * Los hilos que usan el descriptor se registran con [addUsers] y lo sueltan con [releaseUser]: si la parada llega antes,
 * el último en soltarlo es quien lo cierra, así que nunca se cierra con un hilo aún leyendo o escribiendo.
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
        /** Hilos que usan el descriptor y aún no lo han soltado; solo se toca con el lock del ciclo de vida. */
        internal var users = 0
        /** Quienes esperan el resultado de este arranque; solo se tocan con el lock del ciclo de vida. */
        internal val waiters = mutableListOf<(String?) -> Unit>()

        /** El descriptor ya está establecido. */
        val connected: Boolean get() = tunnel != null
    }

    /** Lo que hay que cerrar tras una parada; cada recurso se entrega una sola vez. */
    class Resources<S : Any, T : Any>(val session: S?, val tunnel: T?)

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

    /** Registra los hilos que van a usar el descriptor antes de arrancarlos; `false` si ya hubo parada: no deben arrancar. */
    fun addUsers(run: Run<S, T>, count: Int): Boolean = synchronized(lock) {
        if (run.stopped) false else { run.users += count; true }
    }

    /** Un hilo del túnel suelta el descriptor. Devuelve el descriptor solo si era el último y la parada ya pasó. */
    fun releaseUser(run: Run<S, T>): T? = synchronized(lock) {
        run.users -= 1
        if (run.users == 0 && run.stopped) run.tunnel.also { run.tunnel = null } else null
    }

    /** Para el arranque en curso, sea el que sea (parada del usuario, `onRevoke`, `onDestroy`). */
    fun stopCurrent(): Resources<S, T> = synchronized(lock) { current?.let { stop(it) } ?: Resources(null, null) }

    /** Para solo [run]: si ya hay otro arranque, ese no se toca. */
    fun stop(run: Run<S, T>): Resources<S, T> = synchronized(lock) {
        run.stopped = true
        val session = run.session
        run.session = null
        // Con hilos aún usando el descriptor, lo entrega el último que lo suelte (`releaseUser`): nunca se cierra bajo ellos.
        val tunnel = if (run.users == 0) run.tunnel.also { run.tunnel = null } else null
        if (current === run) current = null
        Resources(session, tunnel)
    }
}
