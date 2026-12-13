package io.github.kosni68.localisation.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class CadenceTest {
    private val home = WatchZone(47.75, 7.34, 300.0)

    /** Relevé à `north` mètres au nord du centre de la maison. */
    private fun fix(north: Double, accuracy: Double? = 10.0, speed: Double? = null) =
        Fix(0, home.latitude + north / 111_195.0, home.longitude, accuracy = accuracy, speed = speed)

    private fun auto(fix: Fix?, zones: List<WatchZone>? = listOf(home)) = AutoCadence.plan(fix, zones)

    @Test
    fun `espace les relevés loin des zones et les resserre à l'approche`() {
        // Limite de la zone à 300 m du centre ; 30 m/s au moins.
        assertEquals(Cadence(300_000, false), auto(fix(20_000.0)).cadence)
        assertEquals(Cadence(300_000, false), auto(fix(9_400.0)).cadence)
        assertEquals(Cadence(120_000, false), auto(fix(5_000.0)).cadence)
        assertEquals(Cadence(60_000, false), auto(fix(2_500.0)).cadence)
        assertEquals(Cadence(30_000, true), auto(fix(1_500.0)).cadence)
        assertEquals(Cadence(20_000, true), auto(fix(1_100.0)).cadence)
        assertEquals(Cadence(10_000, true), auto(fix(700.0)).cadence)
        assertEquals(Cadence(10_000, true), auto(fix(310.0)).cadence)
        val away = auto(fix(5_300.0)).reason as CadenceReason.Away
        assertEquals(5_000.0, away.meters, 1.0)
    }

    @Test
    fun `tient compte de la vitesse et de l'imprécision du relevé`() {
        // 5 km de la limite : 2 min à l'arrêt, 1 min à 50 m/s (TGV).
        assertEquals(120_000, auto(fix(5_300.0, speed = 0.0)).cadence.intervalMillis)
        assertEquals(60_000, auto(fix(5_300.0, speed = 50.0)).cadence.intervalMillis)
        // Relevé du réseau mobile à ± 3 km : la limite est peut-être à 2 km.
        assertEquals(60_000, auto(fix(5_300.0, accuracy = 3_000.0)).cadence.intervalMillis)
        // Imprécision plus grande que la distance : GPS au plus vite.
        assertEquals(Cadence(10_000, true), auto(fix(800.0, accuracy = 2_000.0)).cadence)
        assertEquals(120_000, auto(fix(5_300.0, accuracy = Double.NaN, speed = Double.NaN)).cadence.intervalMillis)
    }

    @Test
    fun `surveille le départ depuis une zone et la plus proche des zones`() {
        val inside = auto(fix(100.0))
        assertEquals(CadencePlan(Cadence(60_000, false), CadenceReason.Inside), inside)
        // Dans la grande zone, mais à 400 m de la limite d'une petite : GPS.
        val city = WatchZone(47.75, 7.34, 10_000.0)
        val bakery = WatchZone(47.75 + 1_000 / 111_195.0, 7.34, 100.0)
        val near = auto(fix(500.0), listOf(city, bakery))
        assertEquals(Cadence(10_000, true), near.cadence)
        assertEquals(400.0, (near.reason as CadenceReason.Away).meters, 1.0)
    }

    @Test
    fun `sans zone, sans relevé ou zones inconnues`() {
        assertEquals(CadencePlan(Cadence(300_000, false), CadenceReason.NoZone), auto(fix(100.0), emptyList()))
        assertEquals(CadencePlan(Cadence(10_000, true), CadenceReason.NoFix), auto(null))
        assertEquals(CadencePlan(Cadence(60_000, true), CadenceReason.ZonesUnknown), auto(fix(100.0), null))
    }

    @Test
    fun `les modes fixes ignorent les zones`() {
        assertEquals(CadencePlan(Cadence(10_000, true), CadenceReason.Fixed), TrackingMode.PRECISE.plan(fix(100.0), listOf(home)))
        assertEquals(Cadence(300_000, false), TrackingMode.SAVER.plan(null, null).cadence)
        assertEquals(auto(fix(5_000.0)), TrackingMode.AUTO.plan(fix(5_000.0), listOf(home)))
        assertEquals(TrackingMode.AUTO, TrackingMode.fromName(null))
        assertEquals(TrackingMode.NORMAL, TrackingMode.fromName("NORMAL"))
    }

    @Test
    fun `décrit le rythme du moment`() {
        assertEquals("10 s", CadenceText.interval(10_000))
        assertEquals("2 min", CadenceText.interval(120_000))
        assertEquals("850 m", CadenceText.distance(847.0))
        assertEquals("4,2 km", CadenceText.distance(4_230.0))
        assertEquals("12 km", CadenceText.distance(12_400.0))
        assertEquals(
            "À 5,0 km de la zone la plus proche : relevé toutes les 2 min (Wi-Fi et réseau mobile).",
            CadenceText.describe(auto(fix(5_300.0))),
        )
        assertEquals("Dans une zone des scénarios : relevé chaque minute (Wi-Fi et réseau mobile).", CadenceText.describe(auto(fix(0.0))))
        assertNull(CadenceText.describe(TrackingMode.NORMAL.plan(null, null)))
    }

    @Test
    fun `lit et garde les zones renvoyées par le tableau de bord`() {
        val body = """{"accepted":1,"duplicates":0,"rejected":0,"tracker":{"id":"x","name":"Léa"},
            "zones":[{"latitude":47.75,"longitude":7.34,"radius_meters":300},
                     {"latitude":95,"longitude":7.34,"radius_meters":300},
                     {"latitude":"x"},
                     {"latitude":47.8,"longitude":7.3,"radius_meters":1000}]}"""
        val zones = ReportJson.parseZones(body)
        assertEquals(listOf(home, WatchZone(47.8, 7.3, 1000.0)), zones)
        assertEquals(zones, ReportJson.parseZones(ReportJson.encodeZones(zones!!)))
        assertEquals(emptyList<WatchZone>(), ReportJson.parseZones("""{"id":"x","name":"Léa","zones":[]}"""))
        assertNull(ReportJson.parseZones("""{"accepted":1}"""), "champ absent : zones connues gardées")
        assertNull(ReportJson.parseZones("<html>proxy</html>"))
        assertTrue(AutoCadence.distanceMeters(48.8566, 2.3522, 45.764, 4.8357) in 391_000.0..392_000.0)
    }
}
