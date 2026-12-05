# Localisation Maison (Android)

Application Android qui envoie la position du téléphone au tableau de bord
Smart Home : latitude, longitude, altitude, vitesse, cap, précision, charge de
la batterie et instant de chaque relevé. Les positions s'affichent sur la page
**Localisation** du tableau de bord.

- Service de suivi au premier plan (notification permanente), position fusionnée
  des services Google Play à la fréquence choisie : **Précis** (GPS, 10 s),
  **Normal** (GPS, 1 min) ou **Économe** (Wi-Fi et réseau mobile, 5 min).
- Relevés gardés sur le téléphone (base SQLite, 50 000 au plus) tant qu'ils
  n'ont pas été acceptés : rien n'est perdu hors réseau, l'envoi reprend seul,
  avec des essais espacés de 15 s à 15 min.
- Suivi repris au redémarrage du téléphone (position « Toujours autoriser »
  requise).
- Configuration par le **QR code** du tableau de bord (lecteur des services
  Google Play, sans autorisation de l'appareil photo), par le lien de
  configuration ouvert sur le téléphone, ou par saisie. Toute nouvelle
  configuration est confirmée à l'écran, avec l'adresse à laquelle les
  positions seront envoyées.

Android 8.0 (API 26) ou plus récent, avec les services Google Play.

## Compilation

JDK 17 ou plus récent et SDK Android (plateforme 37.2), par exemple ceux
d'Android Studio :

```bash
cd android
./gradlew :core:test :app:lintDebug :app:assembleDebug
```

Sous Windows : `gradlew.bat`, ou `ANDROID_HOME` pointant vers le SDK
(`%LOCALAPPDATA%\Android\Sdk`) si `local.properties` n'existe pas.

L'APK est produit dans `app/build/outputs/apk/debug/app-debug.apk`. La CI
([`.github/workflows/android.yml`](../.github/workflows/android.yml)) le joint
aussi en artefact à chaque modification du dossier `android/`.

Une mise à jour en place exige la même clé de signature que la version
installée : un APK compilé sur un autre ordinateur (ou par la CI) demande de
désinstaller l'application d'abord, ce qui efface sa configuration. Pour des
versions publiées, `assembleRelease` signe avec la clé désignée par les
variables `SIGNING_KEYSTORE`, `SIGNING_STORE_PASSWORD`, `SIGNING_KEY_ALIAS` et
`SIGNING_KEY_PASSWORD` (jamais dans le dépôt).

## Installation et configuration

1. Copier l'APK sur le téléphone et l'ouvrir (autoriser l'installation
   d'applications de cette source), ou `adb install app-debug.apk`.
2. Dans le tableau de bord, **Configuration › Localisation** : ajouter le
   téléphone. Le QR code de configuration n'est affiché qu'une fois.
3. Dans l'application : **Scanner le QR code**, vérifier l'adresse affichée,
   puis **Relier**. Le test de connexion affiche le nom du téléphone.
4. Accorder les autorisations listées à l'écran : position précise, « Toujours
   autoriser », notification de suivi et batterie sans restriction (sans quoi
   certains fabricants arrêtent le suivi en veille).
5. Activer **Suivi actif**.

Le téléphone doit joindre l'adresse contenue dans le QR code : celle du
navigateur qui l'a affiché. Hors du domicile, passer par un VPN (WireGuard,
Tailscale) plutôt que d'ouvrir un port. En HTTPS avec l'autorité locale de
Caddy, installer d'abord son certificat (`/ca.crt` du tableau de bord) dans
les paramètres d'Android.

## Organisation

```
core/   Kotlin pur, testé sur la JVM : lien de configuration, format JSON des
        envois et des réponses, suite donnée à chaque statut HTTP, reprises,
        modes de suivi
app/    Application : service de suivi (LocationService), file d'attente
        (PointQueue), envoi (Uploader), redémarrage (BootReceiver), écran
        Compose (ui/MainScreen)
```

Contrat de l'API : routes `/api/location/report` et `/api/location/me` de la
[référence de l'API](../docs/api.md#suivi-de-position-des-téléphones).
