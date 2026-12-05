package io.github.kosni68.localisation.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class SetupLinkTest {
    private val token = "ab".repeat(32)

    @Test
    fun `lit le lien produit par le tableau de bord`() {
        // Même encodage que backend/src/location.rs (setup_link).
        val link = "shd-localisation://setup?server=http%3A%2F%2F192%2E168%2E1%2E20%3A8080&token=$token&name=T%C3%A9l%C3%A9phone%20de%20L%C3%A9a"
        assertEquals(SetupConfig("http://192.168.1.20:8080", token, "Téléphone de Léa"), SetupLink.parse(link))
    }

    @Test
    fun `refuse les liens incomplets ou d'un autre schéma`() {
        assertNull(SetupLink.parse("https://setup?server=http%3A%2F%2Fmaison&token=$token"))
        assertNull(SetupLink.parse("shd-localisation://autre?server=http%3A%2F%2Fmaison&token=$token"))
        assertNull(SetupLink.parse("shd-localisation://setup?server=http%3A%2F%2Fmaison&token=court"))
        assertNull(SetupLink.parse("shd-localisation://setup?token=$token"))
        assertNull(SetupLink.parse("shd-localisation://setup?server=ftp%3A%2F%2Fmaison&token=$token"))
        assertNull(SetupLink.parse("pas un lien"))
    }

    @Test
    fun `réduit l'adresse saisie à son origine`() {
        assertEquals("http://192.168.1.20:8080", SetupLink.normalizeServerUrl(" 192.168.1.20:8080 "))
        assertEquals("https://maison.local", SetupLink.normalizeServerUrl("https://Maison.local/"))
        assertNull(SetupLink.normalizeServerUrl("https://maison.local/location"))
        assertNull(SetupLink.normalizeServerUrl("https://admin:secret@maison.local"))
        assertNull(SetupLink.normalizeServerUrl("ftp://maison.local"))
        assertNull(SetupLink.normalizeServerUrl(""))
    }
}
