package io.github.kosni68.localisation.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import java.time.Instant

/** Relevé GPS en attente d'envoi. */
data class Fix(
    /** Instant du relevé, en millisecondes depuis l'époque Unix (UTC). */
    val recordedAtMillis: Long,
    val latitude: Double,
    val longitude: Double,
    /** Mètres au-dessus de l'ellipsoïde WGS 84. */
    val altitude: Double? = null,
    /** Mètres par seconde. */
    val speed: Double? = null,
    /** Cap en degrés (0 = nord). */
    val bearing: Double? = null,
    /** Rayon d'incertitude horizontale, en mètres. */
    val accuracy: Double? = null,
    /** Charge de la batterie, en pourcentage. */
    val battery: Int? = null,
)

/** Réponse du tableau de bord à un envoi accepté. */
data class ReportOutcome(
    val accepted: Long,
    val duplicates: Long,
    val rejected: Long,
    /** Nom du téléphone dans le tableau de bord. */
    val trackerName: String?,
)

/** Format des échanges avec l'API du tableau de bord (routes `/api/location/…`). */
object ReportJson {
    private val json = Json { ignoreUnknownKeys = true }

    /** Corps de `POST /api/location/report`. */
    fun encode(fixes: List<Fix>, appVersion: String): String =
        buildJsonObject {
            put("app_version", appVersion)
            put(
                "points",
                buildJsonArray {
                    for (f in fixes) {
                        add(
                            buildJsonObject {
                                put("recorded_at", Instant.ofEpochMilli(f.recordedAtMillis).toString())
                                put("latitude", f.latitude)
                                put("longitude", f.longitude)
                                f.altitude?.takeIf { it.isFinite() }?.let { put("altitude", it) }
                                f.speed?.takeIf { it.isFinite() }?.let { put("speed", it) }
                                f.bearing?.takeIf { it.isFinite() }?.let { put("bearing", it) }
                                f.accuracy?.takeIf { it.isFinite() }?.let { put("accuracy", it) }
                                f.battery?.let { put("battery", it) }
                            },
                        )
                    }
                },
            )
        }.toString()

    /** Réponse de `POST /api/location/report`, ou `null` si elle est illisible. */
    fun parseOutcome(body: String): ReportOutcome? {
        val obj = parseObject(body) ?: return null
        fun count(key: String) = obj[key]?.jsonPrimitive?.longOrNull
        return ReportOutcome(
            accepted = count("accepted") ?: return null,
            duplicates = count("duplicates") ?: 0,
            rejected = count("rejected") ?: 0,
            trackerName = runCatching { obj["tracker"]?.jsonObject?.get("name")?.jsonPrimitive?.contentOrNull }.getOrNull(),
        )
    }

    /**
     * Zones à surveiller (`zones`) renvoyées par `POST /api/location/report` et
     * `GET /api/location/me` ; `null` si le champ est absent (tableau de bord
     * plus ancien, scénarios illisibles) : garder alors les zones connues.
     */
    fun parseZones(body: String): List<WatchZone>? {
        val zones = parseObject(body)?.get("zones") as? JsonArray ?: return null
        return zones.mapNotNull { element ->
            runCatching {
                val zone = element.jsonObject
                WatchZone(
                    latitude = zone["latitude"]!!.jsonPrimitive.double,
                    longitude = zone["longitude"]!!.jsonPrimitive.double,
                    radiusMeters = zone["radius_meters"]!!.jsonPrimitive.double,
                )
            }.getOrNull()?.takeIf { it.isValid }
        }
    }

    /** Zones au format de la réponse, pour les garder sur le téléphone ([parseZones]). */
    fun encodeZones(zones: List<WatchZone>): String =
        buildJsonObject {
            put(
                "zones",
                buildJsonArray {
                    for (z in zones) {
                        add(
                            buildJsonObject {
                                put("latitude", z.latitude)
                                put("longitude", z.longitude)
                                put("radius_meters", z.radiusMeters)
                            },
                        )
                    }
                },
            )
        }.toString()

    /** Nom du téléphone renvoyé par `GET /api/location/me`. */
    fun parseTrackerName(body: String): String? =
        parseObject(body)?.get("name")?.let { (it as? JsonPrimitive)?.contentOrNull }

    /** Message d'une erreur de l'API (`{"error": {"message": …}}`). */
    fun parseErrorMessage(body: String): String? =
        runCatching { parseObject(body)?.get("error")?.jsonObject?.get("message")?.jsonPrimitive?.contentOrNull }.getOrNull()

    private fun parseObject(body: String): JsonObject? =
        runCatching { json.parseToJsonElement(body) as? JsonObject }.getOrNull()
}
