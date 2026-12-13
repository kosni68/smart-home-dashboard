package io.github.kosni68.localisation

import android.Manifest
import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.location.Location
import android.os.BatteryManager
import android.os.Build
import android.os.IBinder
import android.os.Looper
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import com.google.android.gms.location.FusedLocationProviderClient
import com.google.android.gms.location.LocationCallback
import com.google.android.gms.location.LocationRequest
import com.google.android.gms.location.LocationResult
import com.google.android.gms.location.LocationServices
import com.google.android.gms.location.Priority
import io.github.kosni68.localisation.core.Cadence
import io.github.kosni68.localisation.core.Fix
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

/**
 * Service de suivi au premier plan (notification permanente) : relevés de la
 * position fusionnée des services Google Play à la fréquence choisie, mis en
 * file d'attente puis envoyés au tableau de bord. En mode automatique, le
 * rythme est revu après chaque relevé et chaque envoi (zones des scénarios
 * renvoyées par le tableau de bord).
 */
class LocationService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private lateinit var client: FusedLocationProviderClient

    /** Dernier relevé de ce suivi : base du rythme du mode automatique. */
    private var lastFix: Fix? = null

    /** Rythme demandé aux services de localisation (`null` : à redemander). */
    private var requested: Cadence? = null

    private val callback = object : LocationCallback() {
        override fun onLocationResult(result: LocationResult) {
            result.locations.forEach(::record)
            updateCadence()
            scope.launch {
                app.uploader.flush()
                // La réponse a pu changer les zones des scénarios.
                withContext(Dispatchers.Main) { updateCadence() }
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        client = LocationServices.getFusedLocationProviderClient(this)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            app.settings.trackingEnabled = false
            stop()
            return START_NOT_STICKY
        }
        if (app.settings.config == null || !enterForeground()) {
            stop()
            return START_NOT_STICKY
        }
        // Démarrage ou autre mode choisi : relevés redemandés.
        requested = null
        updateCadence()
        TrackerState.update { it.copy(running = true, pending = app.queue.count()) }
        return START_STICKY
    }

    override fun onDestroy() {
        client.removeLocationUpdates(callback)
        scope.cancel()
        TrackerState.update { it.copy(running = false, plan = null) }
        super.onDestroy()
    }

    /** Passage au premier plan ; impossible sans autorisation de localisation. */
    private fun enterForeground(): Boolean = try {
        ServiceCompat.startForeground(
            this,
            NOTIFICATION_ID,
            notification(null),
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION else 0,
        )
        true
    } catch (e: SecurityException) {
        Log.w(TAG, "suivi impossible sans autorisation de localisation", e)
        false
    } catch (e: IllegalStateException) {
        // Android 12+ : démarrage au premier plan refusé depuis l'arrière-plan.
        Log.w(TAG, "démarrage du suivi refusé par Android", e)
        false
    }

    /** Demande les relevés au rythme du mode choisi, s'il a changé (thread principal). */
    private fun updateCadence() {
        val plan = app.settings.mode.plan(lastFix, app.settings.zones)
        TrackerState.update { it.copy(plan = plan) }
        val cadence = plan.cadence
        if (cadence == requested) return
        val fine = ContextCompat.checkSelfPermission(this, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
        val coarse = ContextCompat.checkSelfPermission(this, Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED
        if (!fine && !coarse) {
            stop()
            return
        }
        val priority = if (cadence.highAccuracy) Priority.PRIORITY_HIGH_ACCURACY else Priority.PRIORITY_BALANCED_POWER_ACCURACY
        val request = LocationRequest.Builder(priority, cadence.intervalMillis)
            .setMinUpdateIntervalMillis(cadence.intervalMillis / 2)
            .build()
        // Remplace la demande précédente faite avec le même rappel.
        client.requestLocationUpdates(request, callback, Looper.getMainLooper())
        requested = cadence
    }

    private fun record(location: Location) {
        val fix = Fix(
            recordedAtMillis = location.time,
            latitude = location.latitude,
            longitude = location.longitude,
            altitude = if (location.hasAltitude()) location.altitude else null,
            speed = if (location.hasSpeed()) location.speed.toDouble() else null,
            bearing = if (location.hasBearing()) location.bearing.toDouble() else null,
            accuracy = if (location.hasAccuracy()) location.accuracy.toDouble() else null,
            battery = batteryLevel(),
        )
        app.queue.add(fix)
        lastFix = fix
        TrackerState.update { it.copy(lastFix = fix, pending = app.queue.count()) }
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED ||
            Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU
        ) {
            NotificationManagerCompat.from(this).notify(NOTIFICATION_ID, notification(fix))
        }
    }

    private fun batteryLevel(): Int? =
        getSystemService(BatteryManager::class.java)
            ?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
            ?.takeIf { it in 0..100 }

    private fun notification(fix: Fix?): Notification {
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val stop = PendingIntent.getService(
            this,
            1,
            Intent(this, LocationService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val text = fix?.let {
            val time = TIME.format(Instant.ofEpochMilli(it.recordedAtMillis))
            val accuracy = it.accuracy?.let { a -> " (± ${a.toInt()} m)" }.orEmpty()
            "Dernier relevé à $time$accuracy"
        } ?: "En attente du premier relevé GPS"
        return NotificationCompat.Builder(this, LocalisationApp.CHANNEL_TRACKING)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(getString(R.string.notification_title))
            .setContentText(text)
            .setContentIntent(open)
            .addAction(0, getString(R.string.notification_stop), stop)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .build()
    }

    private fun stop() {
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    companion object {
        private const val TAG = "LocationService"
        private const val NOTIFICATION_ID = 1
        private const val ACTION_STOP = "io.github.kosni68.localisation.STOP"
        private val TIME = DateTimeFormatter.ofPattern("HH:mm").withZone(ZoneId.systemDefault())

        /** Démarre le suivi, ou applique une nouvelle fréquence s'il tourne déjà. */
        fun start(context: Context) {
            ContextCompat.startForegroundService(context, Intent(context, LocationService::class.java))
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, LocationService::class.java))
        }
    }
}
