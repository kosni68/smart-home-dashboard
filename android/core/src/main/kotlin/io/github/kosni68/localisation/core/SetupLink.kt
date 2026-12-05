package io.github.kosni68.localisation.core

import java.net.URI
import java.net.URLDecoder
import java.nio.charset.StandardCharsets

/** Configuration du téléphone : tableau de bord à joindre et jeton propre au téléphone. */
data class SetupConfig(
    /** Origine du tableau de bord, sans barre finale (`http://192.168.1.20:8080`). */
    val serverUrl: String,
    /** Jeton du téléphone : 64 chiffres hexadécimaux. */
    val token: String,
    /** Nom du téléphone dans le tableau de bord, s'il est connu. */
    val name: String? = null,
)

/**
 * Lien de configuration affiché par le tableau de bord (QR code ou lien direct) :
 * `shd-localisation://setup?server=…&token=…&name=…`.
 */
object SetupLink {
    const val SCHEME = "shd-localisation"
    private const val HOST = "setup"
    private val TOKEN = Regex("^[0-9a-fA-F]{64}$")

    /** Configuration contenue dans le lien, ou `null` si le lien n'en est pas un valide. */
    fun parse(link: String): SetupConfig? {
        val uri = runCatching { URI(link.trim()) }.getOrNull() ?: return null
        if (!uri.scheme.equals(SCHEME, ignoreCase = true) || uri.host != HOST) return null
        val params = parseQuery(uri.rawQuery ?: return null)
        val server = params["server"]?.let(::normalizeServerUrl) ?: return null
        val token = params["token"]?.takeIf(::isValidToken) ?: return null
        val name = params["name"]?.trim()?.takeIf { it.isNotEmpty() }?.take(80)
        return SetupConfig(server, token.lowercase(), name)
    }

    fun isValidToken(token: String): Boolean = TOKEN.matches(token)

    /**
     * Adresse saisie ou lue réduite à son origine ; `http://` est ajouté si le
     * schéma manque (« 192.168.1.20:8080 »). `null` si l'adresse est inutilisable.
     */
    fun normalizeServerUrl(raw: String): String? {
        val text = raw.trim().let { if ("://" in it) it else "http://$it" }
        val uri = runCatching { URI(text) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase() ?: return null
        if (scheme != "http" && scheme != "https") return null
        val host = uri.host?.takeIf { it.isNotBlank() } ?: return null
        if (uri.rawUserInfo != null) return null
        if (!(uri.rawPath.isNullOrEmpty() || uri.rawPath == "/") || uri.rawQuery != null || uri.rawFragment != null) return null
        val port = if (uri.port == -1) "" else ":${uri.port}"
        return "$scheme://${host.lowercase()}$port"
    }

    private fun parseQuery(query: String): Map<String, String> =
        query.split('&')
            .filter { it.isNotEmpty() }
            .associate { part ->
                val key = part.substringBefore('=')
                val value = part.substringAfter('=', "")
                decode(key) to decode(value)
            }

    // Variante à nom de jeu de caractères : celle qui prend un Charset n'existe qu'à partir d'Android 13.
    private fun decode(s: String): String = URLDecoder.decode(s, StandardCharsets.UTF_8.name())
}
