package io.github.kosni68.localisation

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context

/** Objets partagés par l'écran, le service de suivi et le redémarrage automatique. */
class LocalisationApp : Application() {
    val settings by lazy { AppSettings(this) }
    val queue by lazy { PointQueue(this) }
    val uploader by lazy { Uploader(settings, queue) }

    override fun onCreate() {
        super.onCreate()
        val channel = NotificationChannel(
            CHANNEL_TRACKING,
            getString(R.string.channel_tracking),
            NotificationManager.IMPORTANCE_LOW,
        ).apply { description = getString(R.string.channel_tracking_description) }
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }

    companion object {
        const val CHANNEL_TRACKING = "suivi"
    }
}

val Context.app: LocalisationApp get() = applicationContext as LocalisationApp
