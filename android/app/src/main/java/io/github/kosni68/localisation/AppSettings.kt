package io.github.kosni68.localisation

import android.content.Context
import androidx.core.content.edit
import io.github.kosni68.localisation.core.SetupConfig
import io.github.kosni68.localisation.core.TrackingMode

/**
 * Réglages de l'application, dans son stockage privé : le jeton n'est lisible que
 * par elle (et la sauvegarde Android est désactivée, voir le manifeste).
 */
class AppSettings(context: Context) {
    private val prefs = context.getSharedPreferences("localisation", Context.MODE_PRIVATE)

    var config: SetupConfig?
        get() {
            val server = prefs.getString(KEY_SERVER, null) ?: return null
            val token = prefs.getString(KEY_TOKEN, null) ?: return null
            return SetupConfig(server, token, prefs.getString(KEY_NAME, null))
        }
        set(value) = prefs.edit {
            if (value == null) {
                remove(KEY_SERVER)
                remove(KEY_TOKEN)
                remove(KEY_NAME)
            } else {
                putString(KEY_SERVER, value.serverUrl)
                putString(KEY_TOKEN, value.token)
                putString(KEY_NAME, value.name)
            }
        }

    /** Nom du téléphone renvoyé par le tableau de bord (renommage pris en compte). */
    fun updateName(name: String) = prefs.edit { putString(KEY_NAME, name) }

    /** Suivi voulu par l'utilisateur : repris au redémarrage du téléphone. */
    var trackingEnabled: Boolean
        get() = prefs.getBoolean(KEY_TRACKING, false)
        set(value) = prefs.edit { putBoolean(KEY_TRACKING, value) }

    var mode: TrackingMode
        get() = TrackingMode.fromName(prefs.getString(KEY_MODE, null))
        set(value) = prefs.edit { putString(KEY_MODE, value.name) }

    private companion object {
        const val KEY_SERVER = "server_url"
        const val KEY_TOKEN = "token"
        const val KEY_NAME = "tracker_name"
        const val KEY_TRACKING = "tracking_enabled"
        const val KEY_MODE = "mode"
    }
}
