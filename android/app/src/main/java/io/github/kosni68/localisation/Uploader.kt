package io.github.kosni68.localisation

import io.github.kosni68.localisation.core.ReportJson
import io.github.kosni68.localisation.core.SetupConfig
import io.github.kosni68.localisation.core.UploadDecision
import io.github.kosni68.localisation.core.UploadPolicy
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/** Réponse HTTP brute. */
private data class HttpResult(val status: Int, val body: String)

/**
 * Envoi des relevés en attente au tableau de bord, par lots, du plus ancien au
 * plus récent. Un seul envoi à la fois ; après un échec, les tentatives sont
 * espacées ([UploadPolicy.retryDelayMillis]) sauf envoi demandé à l'écran.
 */
class Uploader(private val settings: AppSettings, private val queue: PointQueue) {
    private val mutex = Mutex()

    // Remis à zéro aussi par check(), hors du verrou des envois.
    @Volatile private var failures = 0

    @Volatile private var notBeforeMillis = 0L

    suspend fun flush(force: Boolean = false) = mutex.withLock {
        withContext(Dispatchers.IO) { flushLocked(force) }
    }

    /** Vérifie la configuration auprès du tableau de bord ; renvoie le nom du téléphone. */
    suspend fun check(config: SetupConfig): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            val response = request("GET", "${config.serverUrl}/api/location/me", config.token, null)
            when (UploadPolicy.decide(response.status)) {
                UploadDecision.SENT -> {
                    ReportJson.parseZones(response.body)?.let(settings::updateZones)
                    ReportJson.parseTrackerName(response.body) ?: error("réponse inattendue du serveur")
                }
                UploadDecision.UNAUTHORIZED -> error("jeton refusé : générez un nouveau QR code dans le tableau de bord")
                else -> error(ReportJson.parseErrorMessage(response.body) ?: "erreur HTTP ${response.status}")
            }
        }.onSuccess { name ->
            settings.updateName(name)
            failures = 0
            notBeforeMillis = 0
            TrackerState.update { it.copy(problem = null) }
        }
    }

    private fun flushLocked(force: Boolean) {
        val config = settings.config ?: return
        if (!force && System.currentTimeMillis() < notBeforeMillis) return
        while (true) {
            val batch = queue.oldest(UploadPolicy.BATCH_SIZE)
            if (batch.isEmpty()) break
            val response = try {
                request("POST", "${config.serverUrl}/api/location/report", config.token, ReportJson.encode(batch.map { it.second }, BuildConfig.VERSION_NAME))
            } catch (e: IOException) {
                fail(UploadProblem.Unreachable("tableau de bord injoignable (${e.javaClass.simpleName})"))
                return
            }
            when (UploadPolicy.decide(response.status)) {
                UploadDecision.SENT -> {
                    queue.remove(batch.map { it.first })
                    val outcome = ReportJson.parseOutcome(response.body)
                    outcome?.trackerName?.let(settings::updateName)
                    // Zones des scénarios : rythme du mode automatique.
                    ReportJson.parseZones(response.body)?.let(settings::updateZones)
                    failures = 0
                    notBeforeMillis = 0
                    TrackerState.update {
                        it.copy(
                            lastUploadAtMillis = System.currentTimeMillis(),
                            lastUploadSummary = outcome?.let { o -> summary(o.accepted, o.duplicates, o.rejected) },
                            problem = null,
                        )
                    }
                }
                // Lot refusé pour son contenu : le renvoyer bloquerait la file pour toujours.
                UploadDecision.DROP -> queue.remove(batch.map { it.first })
                UploadDecision.UNAUTHORIZED -> {
                    fail(UploadProblem.Unauthorized)
                    return
                }
                UploadDecision.DISABLED -> {
                    fail(UploadProblem.Disabled(ReportJson.parseErrorMessage(response.body)))
                    return
                }
                UploadDecision.RETRY -> {
                    fail(UploadProblem.Unreachable(ReportJson.parseErrorMessage(response.body) ?: "erreur HTTP ${response.status}"))
                    return
                }
            }
        }
        TrackerState.update { it.copy(pending = queue.count()) }
    }

    private fun fail(problem: UploadProblem) {
        failures++
        notBeforeMillis = System.currentTimeMillis() + UploadPolicy.retryDelayMillis(failures)
        TrackerState.update { it.copy(problem = problem, pending = queue.count()) }
    }

    private fun summary(accepted: Long, duplicates: Long, rejected: Long): String = buildList {
        add("$accepted relevé${if (accepted > 1) "s" else ""} enregistré${if (accepted > 1) "s" else ""}")
        if (duplicates > 0) add("$duplicates déjà reçu${if (duplicates > 1) "s" else ""}")
        if (rejected > 0) add("$rejected écarté${if (rejected > 1) "s" else ""}")
    }.joinToString(", ")

    private fun request(method: String, url: String, token: String, body: String?): HttpResult {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.requestMethod = method
            connection.connectTimeout = 10_000
            connection.readTimeout = 20_000
            connection.instanceFollowRedirects = false
            connection.setRequestProperty("Authorization", "Bearer $token")
            connection.setRequestProperty("Accept", "application/json")
            connection.setRequestProperty("User-Agent", "LocalisationMaison/${BuildConfig.VERSION_NAME} (Android)")
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                connection.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            }
            val status = connection.responseCode
            val stream = if (status >= 400) connection.errorStream else connection.inputStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            return HttpResult(status, text)
        } finally {
            connection.disconnect()
        }
    }
}
