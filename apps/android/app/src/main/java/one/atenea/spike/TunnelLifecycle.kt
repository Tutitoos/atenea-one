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
 */
class TunnelLifecycle<S : Any, T : Any> {
    private val lock = Any()
    private var current: Run<S, T>? = null

    class Run<S : Any, T : Any> internal constructor(val network: String) {
        @Volatile var stopped = false
            internal set
        @Volatile internal var session: S? = null
        @Volatile internal var tunnel: T? = null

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

    fun request(network: String): Decision<S, T> = synchronized(lock) {
        val run = current
        when {
            run == null -> Decision.Start(Run<S, T>(network).also { current = it })
            run.network != network -> Decision.OtherNetwork(run.network)
            run.connected -> Decision.Connected()
            else -> Decision.Connecting()
        }
    }

    fun adoptSession(run: Run<S, T>, session: S): Boolean = synchronized(lock) {
        if (run.stopped) false else { run.session = session; true }
    }

    fun adoptTunnel(run: Run<S, T>, tunnel: T): Boolean = synchronized(lock) {
        if (run.stopped) false else { run.tunnel = tunnel; true }
    }

    /** Para el arranque en curso, sea el que sea (parada del usuario, `onRevoke`, `onDestroy`). */
    fun stopCurrent(): Resources<S, T> = synchronized(lock) { current?.let { stop(it) } ?: Resources(null, null) }

    /** Para solo [run]: si ya hay otro arranque, ese no se toca. */
    fun stop(run: Run<S, T>): Resources<S, T> = synchronized(lock) {
        run.stopped = true
        val resources = Resources(run.session, run.tunnel)
        run.session = null
        run.tunnel = null
        if (current === run) current = null
        resources
    }
}

/** Quién espera el resultado del último arranque (`null` = establecido, texto = por qué no); se avisa una sola vez. */
class StartResults {
    private var pending: ((String?) -> Unit)? = null

    /** Una segunda petición mientras la primera conecta no debe quitarle su respuesta. */
    @Synchronized
    fun add(onResult: (String?) -> Unit) {
        val previous = pending
        pending = if (previous == null) onResult else ({ error: String? -> previous(error); onResult(error) })
    }

    fun report(error: String?) {
        val callback = synchronized(this) { pending.also { pending = null } }
        callback?.invoke(error)
    }
}
