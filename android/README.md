# Localisation Maison (Android)

Application Android qui envoie la position du téléphone au tableau de bord
Smart Home : latitude, longitude, altitude, vitesse, cap, précision, charge de
la batterie et instant de chaque relevé. Les positions s'affichent sur la page
**Localisation** du tableau de bord.

- Service de suivi au premier plan (notification permanente), position fusionnée
  des services Google Play à la fréquence choisie : **Automatique** (par
  défaut, voir ci-dessous), **Précis** (GPS, 10 s), **Normal** (GPS, 1 min) ou
  **Économe** (Wi-Fi et réseau mobile, 5 min).
- Mode **Automatique** : le tableau de bord renvoie, à chaque envoi, les zones
  des scénarios de position qui concernent ce téléphone (arrivée, départ,
  présence). Loin de toute zone, un relevé toutes les 5 min par le Wi-Fi et le
  réseau mobile ; à l'approche, l'intervalle est le temps qu'il faudrait pour
  atteindre la limite la plus proche (à 108 km/h au moins, ou à la vitesse
  mesurée, incertitude du relevé déduite), arrondi à 2 min, 1 min, 30 s, 20 s
  ou 10 s, au GPS en dessous d'une minute ; dans une zone, chaque minute pour
  voir le départ. Sans scénario de position : toutes les 5 min. L'écran
  affiche le rythme du moment et sa raison.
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

## Téléchargement

Sur le téléphone, télécharger
[`localisation-maison.apk`](https://github.com/kosni68/smart-home-dashboard/releases/latest/download/localisation-maison.apk)
(dernière version publiée ; toutes dans les
[Releases](https://github.com/kosni68/smart-home-dashboard/releases)), puis
l'ouvrir : Android demande d'abord d'autoriser l'installation depuis le
navigateur. Chaque version publiée s'installe par-dessus la précédente, sans
effacer la configuration.

Un APK compilé soi-même (débogage, artefact de la CI) est signé par une autre
clé : pour passer de l'un à l'autre, désinstaller d'abord l'application, ce qui
efface sa configuration (la relier à nouveau avec **Nouveau jeton** dans le
tableau de bord).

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
`SIGNING_KEY_PASSWORD` (jamais dans le dépôt), et prend sa version des
propriétés `-Plocalisation.versionCode=…` et `-Plocalisation.versionName=…` :
c'est ce que fait la [publication](#publier-une-version).

## Installation et configuration

1. Télécharger l'APK publié sur le téléphone (voir
   [Téléchargement](#téléchargement)) et l'ouvrir, ou y copier un APK compilé,
   ou `adb install app-debug.apk`.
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

## Publier une version

Le workflow [`android-release.yml`](../.github/workflows/android-release.yml)
lance les tests, construit l'APK signé et vérifie son certificat (empreinte
inscrite dans le workflow), sa version et qu'il n'est pas débogable, puis le
publie dans les Releases du dépôt sous le nom `localisation-maison.apk`.

**Une seule fois : confier la clé à GitHub.** La clé de signature (fichier
PKCS12, alias `localisation`) et ses mots de passe sont gardés hors du dépôt ;
en garder une copie ailleurs que sur l'ordinateur : la perdre empêche toute mise
à jour en place des téléphones. Avec [GitHub CLI](https://cli.github.com), dans
PowerShell, depuis le dossier du dépôt :

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("chemin\vers\release.jks")) | gh secret set LOCALISATION_KEYSTORE_BASE64
gh secret set LOCALISATION_STORE_PASSWORD   # mot de passe du fichier
gh secret set LOCALISATION_KEY_ALIAS        # localisation
gh secret set LOCALISATION_KEY_PASSWORD     # mot de passe de la clé
```

Chaque `gh secret set` sans valeur demande de la coller, sans l'afficher. Ou sur
github.com : *Settings › Secrets and variables › Actions › New repository
secret*.

**Publier** : étiqueter le commit voulu et pousser l'étiquette.

```bash
git fetch origin
git tag localisation-v0.2.0 origin/dev-Nico
git push origin localisation-v0.2.0
```

Ou onglet *Actions › Android – publication › Run workflow*, avec la version
(bouton présent une fois le workflow sur la branche par défaut du dépôt).
L'APK apparaît dans les Releases quelques minutes plus tard.

**Numéros de version** : `X.Y.Z` (Y et Z de 0 à 99), soit le code de version
Android `X × 10000 + Y × 100 + Z`. Chaque version doit être plus récente que la
dernière publiée, sinon Android refuse la mise à jour : le workflow le vérifie
avant de construire.

## Organisation

```
core/   Kotlin pur, testé sur la JVM : lien de configuration, format JSON des
        envois et des réponses, suite donnée à chaque statut HTTP, reprises,
        modes de suivi et rythme du mode automatique (Cadence.kt)
app/    Application : service de suivi (LocationService), file d'attente
        (PointQueue), envoi (Uploader), redémarrage (BootReceiver), écran
        Compose (ui/MainScreen)
```

Contrat de l'API : routes `/api/location/report` et `/api/location/me` de la
[référence de l'API](../docs/api.md#suivi-de-position-des-téléphones).
