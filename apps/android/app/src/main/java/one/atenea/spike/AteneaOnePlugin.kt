// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.net.VpnService
import android.os.Build
import android.provider.Settings
import androidx.activity.result.ActivityResult
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.ActivityCallback
import com.getcapacitor.annotation.CapacitorPlugin
import com.getcapacitor.annotation.Permission
import com.getcapacitor.annotation.PermissionCallback
import com.getcapacitor.PermissionState
import uniffi.atenea_one_mobile.notificationsGet
import uniffi.atenea_one_mobile.notificationsSet
import uniffi.atenea_one_mobile.MobileException
import uniffi.atenea_one_mobile.adminApply
import uniffi.atenea_one_mobile.clientStatus
import uniffi.atenea_one_mobile.networkInspect
import uniffi.atenea_one_mobile.networkJoin
import uniffi.atenea_one_mobile.networkLeave
import uniffi.atenea_one_mobile.networkList
import uniffi.atenea_one_mobile.networkPanelUrl
import uniffi.atenea_one_mobile.networkServiceUrl
import uniffi.atenea_one_mobile.servicesPublishSet
import uniffi.atenea_one_mobile.networkStatus
import java.io.File
import java.util.concurrent.Executors

/**
 * Puente de la SPA (ADR-036): `call({cmd, args})` es la misma orden que el escritorio manda a Go y la
 * resuelve el núcleo Rust por UniFFI. Las respuestas son el texto JSON que la SPA ya valida; los errores,
 * el texto que se muestra al usuario. Nunca sale una clave privada: el núcleo no las devuelve.
 */
@CapacitorPlugin(
    name = "AteneaOne",
    permissions = [Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = "notifications")],
)
class AteneaOnePlugin : Plugin() {
    // Pool que reutiliza hilos sin tope: una llamada bloqueante (p. ej. `device_ping`, 5 s) no debe retrasar a las demás.
    // Hilos daemon, que no retienen el proceso.
    private val calls = Executors.newCachedThreadPool { r -> Thread(r, "atenea-one-call").apply { isDaemon = true } }

    private val root: String
        get() = File(context.filesDir, "atenea").apply { mkdirs() }.absolutePath

    @PluginMethod
    fun call(call: PluginCall) {
        val cmd = call.getString("cmd") ?: return call.reject("Operación desconocida.")
        val args = call.getObject("args") ?: JSObject()
        // El núcleo hace E/S y red: fuera del hilo principal.
        calls.execute {
            try {
                dispatch(call, cmd, args)
            } catch (e: MobileException) {
                call.reject(userText(e))
            } catch (e: Exception) {
                call.reject(e.message ?: "La operación falló.")
            }
        }
    }

    private fun dispatch(call: PluginCall, cmd: String, args: JSObject) {
        StorageKey.ensure(context, root)
        when (cmd) {
            // Como `ClientStatus` de Go, es un objeto y no un texto.
            "client_status" -> done(call, JSObject(clientStatus()))
            "network_list" -> done(call, networkList(root))
            "network_legacy" -> done(call, "{\"present\":false}") // no hay instalación heredada en el móvil
            "network_inspect" -> done(call, networkInspect(args.getString("code") ?: ""))
            "status" -> done(call, networkStatus(root, args.getString("network") ?: ""))
            "network_apply" -> apply(call, args)
            "notifications_get" -> done(call, notificationsGet(root) && Notices.allowed(context))
            "autostart_get" -> done(call, JSObject.NULL)
            "open_panel" -> openUrl(call, networkPanelUrl(root, args.getString("network") ?: "", args.getString("deviceId")))
            "open_service" -> openUrl(
                call,
                networkServiceUrl(root, args.getString("network") ?: "", args.getString("deviceId") ?: "", args.optInt("port", 0).toUInt()),
            )
            // Publicar (o dejar de publicar) los servicios de este dispositivo en la red (ADR-024).
            "services_publish_set" -> {
                servicesPublishSet(root, args.getString("network") ?: "", args.optBoolean("on", false))
                done(call, JSObject.NULL)
            }
            "device_ping" -> done(call, AteneaOneVpnService.ping(args.getString("address") ?: ""))
            "admin_apply" -> done(
                call,
                adminApply(root, args.getString("network") ?: "", args.getString("op") ?: "", args.optJSONObject("params")?.toString() ?: "{}"),
            )
            "notifications_set" -> setNotifications(call, args.optBoolean("on", false))
            // No existe «abrir al iniciar sesión» en el móvil: `autostart_get` es null y la SPA oculta el interruptor.
            "autostart_set" -> call.reject("No disponible en el móvil.")
            else -> call.reject("Operación desconocida.")
        }
    }

    /** Abre una URL que ya validó el núcleo en el navegador del sistema. */
    private fun openUrl(call: PluginCall, url: String) {
        try {
            context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            done(call, JSObject.NULL)
        } catch (e: ActivityNotFoundException) {
            call.reject("No hay ningún navegador para abrir el enlace.")
        }
    }

    /** Activar pide el permiso de avisos si falta (Android 13+); sin él la preferencia no se enciende. */
    private fun setNotifications(call: PluginCall, on: Boolean) {
        if (!on) {
            notificationsSet(root, false)
            return done(call, JSObject.NULL)
        }
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || getPermissionState("notifications") == PermissionState.GRANTED) {
            return enableNotifications(call)
        }
        activity.runOnUiThread { requestPermissionForAlias("notifications", call, "notificationsPermission") }
    }

    @PermissionCallback
    private fun notificationsPermission(call: PluginCall) {
        if (getPermissionState("notifications") == PermissionState.GRANTED) enableNotifications(call)
        else call.reject("Permite las notificaciones de Atenea One en los ajustes del sistema.")
    }

    private fun enableNotifications(call: PluginCall) {
        if (!Notices.allowed(context)) return call.reject("Las notificaciones de Atenea One están desactivadas en los ajustes del sistema.")
        notificationsSet(root, true)
        done(call, JSObject.NULL)
    }

    private fun apply(call: PluginCall, args: JSObject) {
        val network = args.getString("network") ?: ""
        when (args.getString("op")) {
            "join" -> {
                val out = networkJoin(root, args.getString("code") ?: "", deviceName())
                done(call, out)
            }
            "leave" -> done(call, networkLeave(root, network, false))
            "up" -> up(call, network)
            "down" -> {
                context.startService(Intent(context, AteneaOneVpnService::class.java).setAction(AteneaOneVpnService.ACTION_STOP))
                done(call, "")
            }
            else -> call.reject("Operación desconocida.")
        }
    }

    /** Pide el permiso de VPN si falta y arranca el servicio con la red elegida. */
    private fun up(call: PluginCall, network: String) {
        val consent = VpnService.prepare(activity)
        if (consent == null) {
            launch(call, network)
        } else {
            // El diálogo del sistema se abre desde el hilo principal.
            activity.runOnUiThread { startActivityForResult(call, consent, "vpnConsent") }
        }
    }

    @ActivityCallback
    private fun vpnConsent(call: PluginCall?, result: ActivityResult) {
        if (call == null) return
        if (result.resultCode == Activity.RESULT_OK) {
            launch(call, call.getObject("args")?.getString("network") ?: "")
        } else {
            call.reject("Cancelado: no se ha concedido el permiso de VPN.")
        }
    }

    /** Resuelve cuando el túnel está establecido y rechaza con el motivo real si el servicio no consigue levantarlo. */
    private fun launch(call: PluginCall, network: String) {
        AteneaOneVpnService.start(context, network) { error ->
            if (error == null) done(call, "") else call.reject(error)
        }
    }

    private fun done(call: PluginCall, value: Any) {
        call.resolve(JSObject().put("value", value))
    }

    /** El nombre que verá el administrador al aprobar; `names::system_name` no existe en este sistema. */
    private fun deviceName(): String =
        Settings.Global.getString(context.contentResolver, "device_name")?.takeIf { it.isNotBlank() } ?: Build.MODEL

}

/** El texto de un error del núcleo tal como se lo mostramos al usuario (lo usa también el servicio de VPN). */
internal fun userText(e: MobileException): String = when (e) {
    is MobileException.Operation -> e.reason
    is MobileException.InvalidConfig -> "configuración inválida: ${e.reason}"
    else -> e.message ?: "La operación falló."
}
