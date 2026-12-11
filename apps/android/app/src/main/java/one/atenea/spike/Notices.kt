// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
package one.atenea.spike

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context

/** Entrega al sistema los avisos que decide el núcleo (`Session.notices`). Sin permiso, no hace nada. */
object Notices {
    private const val CHANNEL = "avisos"

    /** El sistema permite avisos de esta app (en Android 13+, tras conceder `POST_NOTIFICATIONS`). */
    fun allowed(context: Context): Boolean =
        context.getSystemService(NotificationManager::class.java).areNotificationsEnabled()

    // La etiqueta es el texto y el id es fijo: el mismo aviso reemplaza al anterior (no se acumulan) y no depende de
    // un contador que, tras reiniciar el proceso, volvería a 0 y pisaría un aviso distinto.
    fun show(context: Context, text: String) {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (!manager.areNotificationsEnabled()) return
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "Avisos de la red", NotificationManager.IMPORTANCE_DEFAULT))
        val notification = Notification.Builder(context, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_error)
            .setContentTitle("Atenea One")
            .setContentText(text)
            .setAutoCancel(true)
            .build()
        manager.notify(text, 0, notification)
    }
}
