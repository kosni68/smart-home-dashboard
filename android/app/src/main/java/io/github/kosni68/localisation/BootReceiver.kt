package io.github.kosni68.localisation

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Reprise du suivi au redémarrage du téléphone et après une mise à jour de l'application. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        val settings = context.app.settings
        // Sans « Toujours autoriser », Android refuse la localisation à un service démarré ici.
        if (settings.trackingEnabled && settings.config != null && Permissions.hasLocation(context) && Permissions.hasBackgroundLocation(context)) {
            LocationService.start(context)
        }
    }
}
