package io.github.kosni68.localisation

import android.content.Context
import androidx.core.content.edit
import io.github.kosni68.localisation.core.ReportJson
import io.github.kosni68.localisation.core.SetupConfig
import io.github.kosni68.localisation.core.TrackingMode
import io.github.kosni68.localisation.core.WatchZone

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
                remove(KEY_ZONES)
            } else {
                // Autre téléphone ou autre tableau de bord : zones à recevoir.
                if (value.token != prefs.getString(KEY_TOKEN, null)) remove(KEY_ZONES)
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

    /**
     * Zones des scénarios renvoyées par le tableau de bord (mode automatique) ;
     * `null` tant qu'aucune réponse ne les a données.
     */
    val zones: List<WatchZone>?
        get() = prefs.getString(KEY_ZONES, null)?.let(ReportJson::parseZones)

    /** Enregistre les zones reçues ; renvoie vrai si elles ont changé. */
    fun updateZones(zones: List<WatchZone>): Boolean {
        val encoded = ReportJson.encodeZones(zones)
        if (encoded == prefs.getString(KEY_ZONES, null)) return false
        prefs.edit { putString(KEY_ZONES, encoded) }
        return true
    }

    private companion object {
        const val KEY_SERVER = "server_url"
        const val KEY_TOKEN = "token"
        const val KEY_NAME = "tracker_name"
        const val KEY_TRACKING = "tracking_enabled"
        const val KEY_MODE = "mode"
        const val KEY_ZONES = "zones"
    }
}
