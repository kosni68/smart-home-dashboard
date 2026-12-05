package io.github.kosni68.localisation.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull

class ReportTest {
    @Test
    fun `encode les relevés au format attendu par le tableau de bord`() {
        val body = ReportJson.encode(
            listOf(
                Fix(1_764_936_000_123, 47.7508, 7.3359, altitude = 268.5, speed = 1.25, bearing = 90.0, accuracy = 8.0, battery = 81),
                Fix(1_764_936_060_000, 47.7512, 7.3371, speed = Double.NaN),
            ),
            appVersion = "0.1.0",
        )
        val json = Json.parseToJsonElement(body).jsonObject
        assertEquals("0.1.0", json["app_version"]!!.jsonPrimitive.content)
        val points = json["points"]!!.jsonArray
        val first = points[0].jsonObject
        assertEquals("2025-12-05T12:00:00.123Z", first["recorded_at"]!!.jsonPrimitive.content)
        assertEquals("47.7508", first["latitude"]!!.jsonPrimitive.content)
        assertEquals("81", first["battery"]!!.jsonPrimitive.content)
        val second = points[1].jsonObject
        assertEquals("2025-12-05T12:01:00Z", second["recorded_at"]!!.jsonPrimitive.content)
        assertFalse("speed" in second, "valeur non finie omise")
        assertFalse("altitude" in second)
    }

    @Test
    fun `lit la réponse du tableau de bord`() {
        val outcome = ReportJson.parseOutcome(
            """{"accepted":2,"duplicates":1,"rejected":0,"tracker":{"id":"x","name":"Téléphone de Léa"}}""",
        )
        assertEquals(ReportOutcome(2, 1, 0, "Téléphone de Léa"), outcome)
        assertNull(ReportJson.parseOutcome("<html>proxy</html>"))
        assertEquals("Téléphone", ReportJson.parseTrackerName("""{"id":"x","name":"Téléphone"}"""))
        assertEquals(
            "suivi désactivé",
            ReportJson.parseErrorMessage("""{"error":{"code":"forbidden","message":"suivi désactivé","fields":[]}}"""),
        )
        assertNull(ReportJson.parseErrorMessage("oups"))
    }

    @Test
    fun `classe les réponses et espace les reprises`() {
        assertEquals(UploadDecision.SENT, UploadPolicy.decide(200))
        assertEquals(UploadDecision.DROP, UploadPolicy.decide(422))
        assertEquals(UploadDecision.UNAUTHORIZED, UploadPolicy.decide(401))
        assertEquals(UploadDecision.DISABLED, UploadPolicy.decide(403))
        assertEquals(UploadDecision.RETRY, UploadPolicy.decide(502))
        assertEquals(UploadDecision.RETRY, UploadPolicy.decide(404))
        assertEquals(0L, UploadPolicy.retryDelayMillis(0))
        assertEquals(15_000L, UploadPolicy.retryDelayMillis(1))
        assertEquals(60_000L, UploadPolicy.retryDelayMillis(3))
        assertEquals(15 * 60_000L, UploadPolicy.retryDelayMillis(40))
        assertEquals(TrackingMode.NORMAL, TrackingMode.fromName("inconnu"))
    }
}
