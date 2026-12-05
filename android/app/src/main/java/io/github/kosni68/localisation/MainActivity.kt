package io.github.kosni68.localisation

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.mutableStateOf
import io.github.kosni68.localisation.core.SetupConfig
import io.github.kosni68.localisation.core.SetupLink
import io.github.kosni68.localisation.ui.LocalisationTheme
import io.github.kosni68.localisation.ui.MainScreen

class MainActivity : ComponentActivity() {
    /** Configuration reçue par un lien `shd-localisation://setup`, en attente de confirmation. */
    private val incoming = mutableStateOf<SetupConfig?>(null)
    private val linkError = mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) handle(intent)
        setContent {
            LocalisationTheme {
                MainScreen(
                    activity = this,
                    incoming = incoming.value,
                    linkError = linkError.value,
                    onIncomingHandled = {
                        incoming.value = null
                        linkError.value = null
                    },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent?) {
        val data = intent?.takeIf { it.action == Intent.ACTION_VIEW }?.dataString ?: return
        val config = SetupLink.parse(data)
        incoming.value = config
        linkError.value = if (config == null) "Lien de configuration illisible : générez un nouveau QR code dans le tableau de bord." else null
    }
}
