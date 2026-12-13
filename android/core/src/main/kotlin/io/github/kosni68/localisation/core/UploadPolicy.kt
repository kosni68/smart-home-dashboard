package io.github.kosni68.localisation.core

/** Suite à donner à un envoi selon le statut HTTP de la réponse. */
enum class UploadDecision {
    /** Lot accepté : l'oublier et envoyer le suivant. */
    SENT,

    /** Lot refusé pour son contenu (400, 413, 422) : l'oublier, il ne passerait jamais. */
    DROP,

    /** Jeton inconnu (401) : garder les relevés et attendre une nouvelle configuration. */
    UNAUTHORIZED,

    /** Suivi désactivé dans le tableau de bord (403) : garder les relevés. */
    DISABLED,

    /** Serveur ou réseau indisponible : réessayer plus tard. */
    RETRY,
}

object UploadPolicy {
    /** Relevés par envoi (le serveur en accepte 250). */
    const val BATCH_SIZE = 200

    /** Relevés gardés au plus hors réseau (les plus anciens sont oubliés au-delà). */
    const val MAX_QUEUE = 50_000

    private const val BASE_DELAY_MS = 15_000L
    private const val MAX_DELAY_MS = 15 * 60_000L

    fun decide(status: Int): UploadDecision = when (status) {
        in 200..299 -> UploadDecision.SENT
        400, 413, 422 -> UploadDecision.DROP
        401 -> UploadDecision.UNAUTHORIZED
        403 -> UploadDecision.DISABLED
        else -> UploadDecision.RETRY
    }

    /**
     * Attente avant la tentative suivante après `failures` échecs consécutifs :
     * 15 s, 30 s, 1 min... jusqu'à 15 min.
     */
    fun retryDelayMillis(failures: Int): Long {
        if (failures <= 0) return 0
        val shift = (failures - 1).coerceAtMost(10)
        return (BASE_DELAY_MS shl shift).coerceAtMost(MAX_DELAY_MS)
    }
}

/** Fréquence des relevés, au choix de l'utilisateur. */
enum class TrackingMode(
    /**
     * Rythme fixe : intervalle souhaité entre deux relevés, GPS (précis) ou
     * réseau Wi-Fi et mobile (économe, ~100 m) ; `null` pour le mode automatique.
     */
    private val fixed: Cadence?,
) {
    /** Selon la distance aux zones des scénarios ([AutoCadence]). */
    AUTO(null),
    PRECISE(Cadence(10_000, true)),
    NORMAL(Cadence(60_000, true)),
    SAVER(Cadence(300_000, false)),
    ;

    /** Rythme à appliquer après le relevé `fix`, d'après les zones connues. */
    fun plan(fix: Fix?, zones: List<WatchZone>?): CadencePlan =
        fixed?.let { CadencePlan(it, CadenceReason.Fixed) } ?: AutoCadence.plan(fix, zones)

    companion object {
        /** Mode enregistré ; automatique par défaut. */
        fun fromName(name: String?): TrackingMode = entries.firstOrNull { it.name == name } ?: AUTO
    }
}
