package io.github.kosni68.localisation.core

import java.util.Locale
import kotlin.math.asin
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToLong
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Zone d'un scénario du tableau de bord (arrivée, départ ou présence) que le
 * téléphone surveille : cercle de [radiusMeters] autour d'un point.
 */
data class WatchZone(val latitude: Double, val longitude: Double, val radiusMeters: Double) {
    val isValid: Boolean
        get() = latitude in -90.0..90.0 && longitude in -180.0..180.0 && radiusMeters.isFinite() && radiusMeters > 0
}

/** Rythme des relevés : intervalle souhaité, GPS ou Wi-Fi et réseau mobile. */
data class Cadence(val intervalMillis: Long, val highAccuracy: Boolean)

/** Ce qui fixe le rythme du moment, pour l'affichage. */
sealed interface CadenceReason {
    /** Mode à fréquence fixe. */
    data object Fixed : CadenceReason

    /** Zones des scénarios pas encore reçues du tableau de bord. */
    data object ZonesUnknown : CadenceReason

    /** Aucun scénario de position ne concerne ce téléphone. */
    data object NoZone : CadenceReason

    /** Pas encore de relevé : position à établir. */
    data object NoFix : CadenceReason

    /** Dans une zone : départ à surveiller. */
    data object Inside : CadenceReason

    /** Dehors, à [meters] de la limite de la zone la plus proche. */
    data class Away(val meters: Double) : CadenceReason
}

data class CadencePlan(val cadence: Cadence, val reason: CadenceReason)

/**
 * Mode automatique : relevés espacés loin des zones des scénarios, de plus en
 * plus serrés à leur approche, pour qu'une arrivée soit vue à temps sans
 * vider la batterie le reste du temps.
 *
 * Dehors, l'intervalle est le temps qu'il faudrait pour atteindre la limite la
 * plus proche à la vitesse du téléphone, au moins [MIN_SPEED_MPS] (on peut
 * démarrer juste après un relevé), incertitude du relevé déduite. Il est
 * arrondi au palier inférieur de [STEPS_MILLIS] : 5 min à plus de 9 km,
 * 10 s à moins de 600 m.
 */
object AutoCadence {
    /** Vitesse supposée au minimum pour rejoindre une zone : 108 km/h. */
    const val MIN_SPEED_MPS = 30.0

    /** Paliers d'intervalle, du plus court au plus long. */
    val STEPS_MILLIS = listOf(10_000L, 20_000L, 30_000L, 60_000L, 120_000L, 300_000L)

    /** GPS en dessous de cet intervalle ; au-delà, le Wi-Fi et le réseau mobile suffisent. */
    const val GPS_BELOW_MILLIS = 60_000L

    /** Dans une zone : toutes les minutes, pour voir partir le téléphone. */
    const val INSIDE_MILLIS = 60_000L

    /** Zones inconnues : comme le mode Normal. */
    private val UNKNOWN = Cadence(60_000, true)

    fun plan(fix: Fix?, zones: List<WatchZone>?): CadencePlan {
        if (zones == null) return CadencePlan(UNKNOWN, CadenceReason.ZonesUnknown)
        if (zones.isEmpty()) return CadencePlan(cadence(STEPS_MILLIS.last()), CadenceReason.NoZone)
        if (fix == null) return CadencePlan(cadence(STEPS_MILLIS.first()), CadenceReason.NoFix)

        val accuracy = fix.accuracy?.takeIf { it.isFinite() && it > 0 } ?: 0.0
        val speed = max(MIN_SPEED_MPS, fix.speed?.takeIf { it.isFinite() } ?: 0.0)
        var inside = false
        var nearest = Double.POSITIVE_INFINITY
        var interval = STEPS_MILLIS.last()
        for (zone in zones) {
            val gap = distanceMeters(fix.latitude, fix.longitude, zone.latitude, zone.longitude) - zone.radiusMeters
            if (gap <= 0) {
                inside = true
                interval = min(interval, INSIDE_MILLIS)
            } else {
                nearest = min(nearest, gap)
                interval = min(interval, step((gap - accuracy) / speed * 1000))
            }
        }
        val reason = if (inside && interval >= INSIDE_MILLIS) CadenceReason.Inside else CadenceReason.Away(nearest)
        return CadencePlan(cadence(interval), reason)
    }

    private fun cadence(intervalMillis: Long) = Cadence(intervalMillis, intervalMillis < GPS_BELOW_MILLIS)

    /** Palier le plus long qui ne dépasse pas `millis`. */
    private fun step(millis: Double): Long = STEPS_MILLIS.lastOrNull { it <= millis } ?: STEPS_MILLIS.first()

    /** Distance à vol d'oiseau en mètres (haversine, comme le tableau de bord). */
    fun distanceMeters(lat1: Double, lon1: Double, lat2: Double, lon2: Double): Double {
        val p1 = Math.toRadians(lat1)
        val p2 = Math.toRadians(lat2)
        val h = sin((p2 - p1) / 2).pow(2) + cos(p1) * cos(p2) * sin(Math.toRadians(lon2 - lon1) / 2).pow(2)
        return 2 * EARTH_RADIUS_M * asin(min(1.0, sqrt(h)))
    }

    private const val EARTH_RADIUS_M = 6_371_008.8
}

/** Textes du rythme des relevés, pour l'écran de l'application. */
object CadenceText {
    /** « 10 s », « 1 min »… */
    fun interval(millis: Long): String {
        val seconds = millis / 1000
        return if (seconds < 60 || seconds % 60 != 0L) "$seconds s" else "${seconds / 60} min"
    }

    /** « 850 m », « 4,2 km », « 12 km ». */
    fun distance(meters: Double): String = when {
        meters < 1000 -> "${(meters / 10).roundToLong() * 10} m"
        meters < 10_000 -> String.format(Locale.ROOT, "%.1f km", meters / 1000).replace('.', ',')
        else -> "${(meters / 1000).roundToLong()} km"
    }

    /** Rythme du moment en mode automatique ; `null` pour un mode à fréquence fixe. */
    fun describe(plan: CadencePlan): String? {
        val ms = plan.cadence.intervalMillis
        val every = (if (ms == 60_000L) "relevé chaque minute" else "relevé toutes les ${interval(ms)}") +
            if (plan.cadence.highAccuracy) " (GPS)" else " (Wi-Fi et réseau mobile)"
        return when (val r = plan.reason) {
            CadenceReason.Fixed -> null
            CadenceReason.ZonesUnknown -> "Zones des scénarios pas encore reçues : $every."
            CadenceReason.NoZone -> "Aucun scénario de position pour ce téléphone : $every."
            CadenceReason.NoFix -> "En attente d'un relevé : $every."
            CadenceReason.Inside -> "Dans une zone des scénarios : $every."
            is CadenceReason.Away -> "À ${distance(r.meters)} de la zone la plus proche : $every."
        }
    }
}
