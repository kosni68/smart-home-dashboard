package io.github.kosni68.localisation.ui

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import io.github.kosni68.localisation.BuildConfig
import io.github.kosni68.localisation.LocationService
import io.github.kosni68.localisation.Permissions
import io.github.kosni68.localisation.TrackerState
import io.github.kosni68.localisation.TrackerStatus
import io.github.kosni68.localisation.UploadProblem
import io.github.kosni68.localisation.app
import io.github.kosni68.localisation.core.CadenceText
import io.github.kosni68.localisation.core.SetupConfig
import io.github.kosni68.localisation.core.SetupLink
import io.github.kosni68.localisation.core.TrackingMode
import kotlinx.coroutines.launch
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private val TIME = DateTimeFormatter.ofPattern("HH:mm:ss").withZone(ZoneId.systemDefault())

private fun formatTime(millis: Long) = TIME.format(Instant.ofEpochMilli(millis))

/** Autorisations relues à chaque retour sur l'écran (elles changent dans les paramètres). */
private data class PermissionState(
    val location: Boolean,
    val precise: Boolean,
    val background: Boolean,
    val notifications: Boolean,
    val battery: Boolean,
) {
    companion object {
        fun read(context: Context) = PermissionState(
            location = Permissions.hasLocation(context),
            precise = Permissions.hasPreciseLocation(context),
            background = Permissions.hasBackgroundLocation(context),
            notifications = Permissions.hasNotifications(context),
            battery = Permissions.ignoresBatteryOptimizations(context),
        )
    }
}

private val TrackingMode.label
    get() = when (this) {
        TrackingMode.AUTO -> "Automatique"
        TrackingMode.PRECISE -> "Précis"
        TrackingMode.NORMAL -> "Normal"
        TrackingMode.SAVER -> "Économe"
    }

private val TrackingMode.description
    get() = when (this) {
        TrackingMode.AUTO ->
            "Selon les scénarios de position du tableau de bord : toutes les 5 min loin de leurs zones, " +
                "de plus en plus souvent à l'approche (GPS, jusqu'à toutes les 10 s)."
        TrackingMode.PRECISE -> "GPS toutes les 10 s : trajets détaillés, batterie sollicitée."
        TrackingMode.NORMAL -> "GPS toutes les minutes."
        TrackingMode.SAVER -> "Toutes les 5 min, par le Wi-Fi et le réseau mobile (± 100 m)."
    }

@Composable
fun MainScreen(activity: Activity, incoming: SetupConfig?, linkError: String?, onIncomingHandled: () -> Unit) {
    val context = LocalContext.current
    val app = context.app
    val scope = rememberCoroutineScope()
    var config by remember { mutableStateOf(app.settings.config) }
    var tracking by remember { mutableStateOf(app.settings.trackingEnabled) }
    var mode by remember { mutableStateOf(app.settings.mode) }
    var perms by remember { mutableStateOf(PermissionState.read(context)) }
    var pending by remember { mutableStateOf<SetupConfig?>(null) }
    var manual by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var checking by remember { mutableStateOf(false) }
    val status by TrackerState.status.collectAsStateWithLifecycle()

    LifecycleResumeEffect(Unit) {
        perms = PermissionState.read(context)
        config = app.settings.config
        onPauseOrDispose {}
    }
    // Lien de configuration reçu : toujours confirmé (un site pourrait en ouvrir un).
    LaunchedEffect(incoming, linkError) {
        if (incoming != null) pending = incoming
        if (linkError != null) message = linkError
        if (incoming != null || linkError != null) onIncomingHandled()
    }

    fun check(cfg: SetupConfig) {
        checking = true
        scope.launch {
            message = app.uploader.check(cfg).fold(
                onSuccess = { name ->
                    config = app.settings.config
                    "Connexion réussie : ce téléphone est « $name »."
                },
                onFailure = { e -> "Connexion impossible : ${e.message}" },
            )
            checking = false
        }
    }

    fun apply(cfg: SetupConfig) {
        app.settings.config = cfg
        config = cfg
        pending = null
        manual = false
        check(cfg)
    }

    fun scan() {
        val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(activity, options).startScan()
            .addOnSuccessListener { barcode ->
                val cfg = barcode.rawValue?.let(SetupLink::parse)
                if (cfg != null) pending = cfg else message = "Ce QR code n'est pas celui du tableau de bord (Configuration › Localisation)."
            }
            .addOnFailureListener { e -> message = "Lecteur de QR code indisponible : ${e.message}" }
    }

    fun setTracking(on: Boolean) {
        tracking = on
        app.settings.trackingEnabled = on
        if (on) LocationService.start(context) else LocationService.stop(context)
    }

    val refresh = { perms = PermissionState.read(context) }
    val locationLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { refresh() }
    val singleLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        refresh()
        if (!granted) message = "Autorisation refusée : accordez-la dans les paramètres de l'application."
    }

    Surface(modifier = Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Column(
            modifier = Modifier
                .safeDrawingPadding()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text("Localisation Maison", style = MaterialTheme.typography.headlineSmall)
            message?.let {
                Card(modifier = Modifier.fillMaxWidth()) {
                    Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(it, modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                        TextButton(onClick = { message = null }) { Text("OK") }
                    }
                }
            }

            Section("Tableau de bord") {
                val cfg = config
                if (cfg == null) {
                    Text("Ce téléphone n'est pas encore relié au tableau de bord. Ajoutez-le dans Configuration › Localisation, puis scannez le QR code affiché.")
                } else {
                    Text("Téléphone : ${cfg.name ?: "nom inconnu"}", style = MaterialTheme.typography.bodyLarge)
                    Text("Adresse : ${cfg.serverUrl}", style = MaterialTheme.typography.bodyMedium)
                    if (cfg.serverUrl.startsWith("http://")) {
                        Text(
                            "Connexion non chiffrée : à réserver au réseau local ou à un VPN.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = ::scan) { Text(if (cfg == null) "Scanner le QR code" else "Scanner un nouveau QR code") }
                    OutlinedButton(onClick = { manual = true }) { Text("Saisir") }
                }
                if (cfg != null) {
                    OutlinedButton(onClick = { check(cfg) }, enabled = !checking) {
                        Text(if (checking) "Vérification…" else "Tester la connexion")
                    }
                }
            }

            Section("Autorisations") {
                PermissionRow(
                    title = "Position précise",
                    granted = perms.precise,
                    detail = if (perms.location && !perms.precise) "Seule la position approximative est accordée." else null,
                    action = "Autoriser",
                ) {
                    locationLauncher.launch(arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION))
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    PermissionRow(
                        title = "Toujours autoriser",
                        granted = perms.background,
                        detail = "Suivi écran éteint et reprise au redémarrage : choisissez « Toujours autoriser » dans les paramètres.",
                        action = "Ouvrir",
                        enabled = perms.location,
                    ) { singleLauncher.launch(Manifest.permission.ACCESS_BACKGROUND_LOCATION) }
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    PermissionRow(
                        title = "Notification de suivi",
                        granted = perms.notifications,
                        detail = null,
                        action = "Autoriser",
                    ) { singleLauncher.launch(Manifest.permission.POST_NOTIFICATIONS) }
                }
                PermissionRow(
                    title = "Batterie sans restriction",
                    granted = perms.battery,
                    detail = "Sans quoi Android peut arrêter le suivi en veille.",
                    action = "Régler",
                ) { requestBatteryExemption(context) }
                TextButton(onClick = { openAppSettings(context) }) { Text("Paramètres de l'application") }
            }

            Section("Suivi") {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("Suivi actif", style = MaterialTheme.typography.bodyLarge)
                        Text(
                            when {
                                config == null -> "Reliez d'abord le téléphone au tableau de bord."
                                !perms.location -> "Autorisez d'abord la position."
                                status.running -> "Notification permanente tant que le suivi tourne."
                                tracking -> "Démarrage…"
                                else -> "Arrêté."
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(
                        checked = tracking,
                        onCheckedChange = ::setTracking,
                        enabled = tracking || (config != null && perms.location),
                    )
                }
                TrackingMode.entries.forEach { m ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .selectable(
                                selected = m == mode,
                                role = Role.RadioButton,
                                onClick = {
                                    mode = m
                                    app.settings.mode = m
                                    if (tracking) LocationService.start(context)
                                },
                            ),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = m == mode, onClick = null)
                        Spacer(Modifier.width(8.dp))
                        Column {
                            Text(m.label, style = MaterialTheme.typography.bodyLarge)
                            Text(m.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                StatusLines(status)
                OutlinedButton(
                    onClick = { scope.launch { app.uploader.flush(force = true) } },
                    enabled = config != null && status.pending > 0,
                ) { Text("Envoyer maintenant") }
            }

            Text(
                "Version ${BuildConfig.VERSION_NAME}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }

    pending?.let { cfg ->
        AlertDialog(
            onDismissRequest = { pending = null },
            title = { Text("Relier ce téléphone ?") },
            text = {
                Text(
                    "Les positions de ce téléphone seront envoyées à :\n${cfg.serverUrl}\n\n" +
                        (cfg.name?.let { "Nom dans le tableau de bord : $it\n\n" } ?: "") +
                        "N'acceptez que si ce QR code ou ce lien vient de votre propre tableau de bord.",
                )
            },
            confirmButton = { TextButton(onClick = { apply(cfg) }) { Text("Relier") } },
            dismissButton = { TextButton(onClick = { pending = null }) { Text("Annuler") } },
        )
    }
    if (manual) {
        ManualDialog(initial = config, onDismiss = { manual = false }, onConfirm = ::apply)
    }
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Card(modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium)
            content()
        }
    }
}

@Composable
private fun PermissionRow(title: String, granted: Boolean, detail: String?, action: String, enabled: Boolean = true, onRequest: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text("${if (granted) "✓" else "✗"} $title", style = MaterialTheme.typography.bodyLarge)
            if (!granted && detail != null) {
                Text(detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        if (!granted) {
            OutlinedButton(onClick = onRequest, enabled = enabled) { Text(action) }
        }
    }
}

@Composable
private fun StatusLines(status: TrackerStatus) {
    val small = MaterialTheme.typography.bodySmall
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        val fix = status.lastFix
        Text(
            if (fix == null) {
                "Aucun relevé depuis l'ouverture de l'application."
            } else {
                "Dernier relevé : ${formatTime(fix.recordedAtMillis)}" + (fix.accuracy?.let { " (± ${it.toInt()} m)" } ?: "")
            },
            style = small,
        )
        status.lastUploadAtMillis?.let {
            Text("Dernier envoi : ${formatTime(it)}" + (status.lastUploadSummary?.let { s -> " — $s" } ?: ""), style = small)
        }
        if (status.running) status.plan?.let(CadenceText::describe)?.let { Text(it, style = small) }
        Text("En attente d'envoi : ${status.pending} relevé${if (status.pending > 1) "s" else ""}", style = small)
        when (val p = status.problem) {
            null -> Unit
            UploadProblem.Unauthorized -> ProblemText("Jeton refusé : téléphone supprimé ou nouveau jeton généré. Scannez le nouveau QR code.")
            is UploadProblem.Disabled -> ProblemText(p.message ?: "Suivi désactivé dans le tableau de bord.")
            is UploadProblem.Unreachable -> ProblemText("Envoi en attente : ${p.message}. Nouvel essai automatique.")
        }
    }
}

@Composable
private fun ProblemText(text: String) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
}

@Composable
private fun ManualDialog(initial: SetupConfig?, onDismiss: () -> Unit, onConfirm: (SetupConfig) -> Unit) {
    var server by remember { mutableStateOf(initial?.serverUrl.orEmpty()) }
    var token by remember { mutableStateOf("") }
    val serverUrl = SetupLink.normalizeServerUrl(server)
    val tokenOk = SetupLink.isValidToken(token.trim())
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Saisie manuelle") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = server,
                    onValueChange = { server = it },
                    label = { Text("Adresse du tableau de bord") },
                    placeholder = { Text("http://192.168.1.20:8080") },
                    singleLine = true,
                    isError = server.isNotBlank() && serverUrl == null,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                )
                OutlinedTextField(
                    value = token,
                    onValueChange = { token = it },
                    label = { Text("Jeton (64 caractères)") },
                    singleLine = true,
                    isError = token.isNotBlank() && !tokenOk,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = { onConfirm(SetupConfig(serverUrl!!, token.trim().lowercase(), initial?.name)) },
                enabled = serverUrl != null && tokenOk,
            ) { Text("Enregistrer") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Annuler") } },
    )
}

private fun requestBatteryExemption(context: Context) {
    val request = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, "package:${context.packageName}".toUri())
    try {
        context.startActivity(request)
    } catch (_: ActivityNotFoundException) {
        context.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
    }
}

private fun openAppSettings(context: Context) {
    context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, "package:${context.packageName}".toUri()))
}
