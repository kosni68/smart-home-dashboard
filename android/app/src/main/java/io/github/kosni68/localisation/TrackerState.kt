package io.github.kosni68.localisation

import io.github.kosni68.localisation.core.CadencePlan
import io.github.kosni68.localisation.core.Fix
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update

/** Problème bloquant les envois, affiché à l'écran. */
sealed interface UploadProblem {
    /** Jeton refusé : téléphone supprimé ou jeton renouvelé dans le tableau de bord. */
    data object Unauthorized : UploadProblem

    /** Suivi désactivé pour ce téléphone dans le tableau de bord. */
    data class Disabled(val message: String?) : UploadProblem

    /** Réseau ou serveur indisponible : nouvel essai automatique. */
    data class Unreachable(val message: String) : UploadProblem
}

/** État du suivi, partagé entre le service et l'écran (même processus). */
data class TrackerStatus(
    val running: Boolean = false,
    val lastFix: Fix? = null,
    val lastUploadAtMillis: Long? = null,
    val lastUploadSummary: String? = null,
    val problem: UploadProblem? = null,
    val pending: Long = 0,
    /** Rythme des relevés en cours (suivi actif). */
    val plan: CadencePlan? = null,
)

object TrackerState {
    private val state = MutableStateFlow(TrackerStatus())
    val status: StateFlow<TrackerStatus> = state

    fun update(change: (TrackerStatus) -> TrackerStatus) = state.update(change)
}
