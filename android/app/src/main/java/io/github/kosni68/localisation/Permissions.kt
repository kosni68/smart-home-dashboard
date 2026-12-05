package io.github.kosni68.localisation

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.PowerManager
import androidx.core.content.ContextCompat

/** Autorisations nécessaires au suivi écran éteint. */
object Permissions {
    private fun granted(context: Context, permission: String) =
        ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

    /** Position précise (GPS) : sans elle, Android ne fournit qu'une position approximative. */
    fun hasPreciseLocation(context: Context) = granted(context, Manifest.permission.ACCESS_FINE_LOCATION)

    fun hasLocation(context: Context) =
        hasPreciseLocation(context) || granted(context, Manifest.permission.ACCESS_COARSE_LOCATION)

    /** « Toujours autoriser » : indispensable pour reprendre le suivi au redémarrage. */
    fun hasBackgroundLocation(context: Context) =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.Q || granted(context, Manifest.permission.ACCESS_BACKGROUND_LOCATION)

    /** Notification du service de suivi (Android 13 et suivants). */
    fun hasNotifications(context: Context) =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || granted(context, Manifest.permission.POST_NOTIFICATIONS)

    fun ignoresBatteryOptimizations(context: Context) =
        context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)
}
