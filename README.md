# Smart Home Dashboard

Tableau de bord domotique centralisé, auto-hébergé sur le réseau local : vidéosurveillance RTSP dans le navigateur, températures MQTT avec historique, pièces et équipements, préparation des volets roulants, porte de garage et portail, météo, photovoltaïque, alertes, journal d'événements et scénarios.

- **Backend** : Rust (Tokio, Axum 0.8, SQLx/PostgreSQL, rumqttc)
- **Frontend** : React 19 + TypeScript strict, Vite, Tailwind CSS 4, Radix UI, Recharts, TanStack Query
- **Passerelle vidéo** : MediaMTX (WebRTC faible latence, HLS en secours, FFmpeg uniquement si un transcodage est demandé)
- **Déploiement** : Docker Compose (6 services dont la sauvegarde automatique, plus Caddy pour le HTTPS local et Tailscale pour l'accès à distance, tous deux optionnels), caméras **externes** ; broker MQTT existant du réseau local, intégré (Mosquitto) ou les deux reliés, au choix dans l'interface

---

## Sommaire

1. [Fonctionnalités](#fonctionnalités)
2. [Architecture](#architecture)
3. [Prérequis](#prérequis)
4. [Installation et premier démarrage](#installation-et-premier-démarrage)
5. [Configuration du fichier `.env`](#configuration-du-fichier-env)
6. [Broker MQTT et topics](#broker-mqtt-et-topics)
7. [Caméras RTSP](#caméras-rtsp)
8. [Ports et pare-feu](#ports-et-pare-feu)
9. [Commande vocale (Alexa, Google Home, Apple Maison)](#commande-vocale-alexa-google-home-apple-maison)
10. [Suivi de position des téléphones](#suivi-de-position-des-téléphones)
11. [Exploitation : commandes courantes](#exploitation--commandes-courantes)
12. [Sauvegarde, restauration, mise à jour](#sauvegarde-restauration-mise-à-jour)
13. [Tests et qualité](#tests-et-qualité)
14. [Sécurité](#sécurité)
15. [Problèmes courants](#problèmes-courants)
16. [Limitations et fonctionnalités en attente de matériel](#limitations-et-fonctionnalités-en-attente-de-matériel)
17. [Structure du dépôt](#structure-du-dépôt)

Documentation complémentaire : [référence de l'API](docs/api.md) · [guide de développement](docs/developpement.md).

---

## Fonctionnalités

### Opérationnelles

| Module | Contenu |
|---|---|
| Navigation | Menu rangé par rubriques : pages de consultation et de commande en haut (vues générales, Surveillance, Climat et énergie, Pilotage), puis, sous un séparateur, **Réglages** (scénarios, pièces et équipements, configuration) et **Diagnostic** (santé, scanner réseau, explorateur MQTT) ; sur un écran bas, le menu défile jusqu'à la page affichée |
| Vue d'ensemble | Températures des pièces et extérieure (min/max du jour), conseil d'aération, aperçu caméras, disponibilité des capteurs, état MQTT, météo, pollens, énergie, alertes actives, derniers événements, date d'actualisation ; disposition personnalisable sur chaque appareil (ordre par glisser-déposer, souris, tactile ou clavier ; largeur de 1/6 à toute la largeur ; hauteur sur 1 à 4 lignes pour empiler des blocs à côté d'un bloc haut ; blocs masqués) |
| Mode de la maison | Présent, Absent ou Vacances : choisi depuis l'en-tête de chaque page ou le kiosque, conservé au redémarrage, journalisé ; déclencheur, condition et action des scénarios (par exemple : photo et enregistrement sur détection de personne uniquement en mode Absent) |
| Volets Shelly 2.5 | Pilotage **en HTTP, sans broker MQTT** (le cloud et l'application Shelly restent actifs) : ouvrir, fermer, arrêter, position en % si le volet est calibré ; « Interroger le module » remplit la configuration (modèle, MAC, calibrage) ; état relevé sur le module toutes les quelques secondes, manœuvres au bouton mural comprises ; module reconnu par sa **MAC** (aucune commande vers une adresse redonnée à un autre appareil) et retrouvé seul s'il change d'adresse IP ; module injoignable signalé ([détails](#volets-shelly-25-en-http-sans-mqtt)) |
| Prises et interrupteurs | Commande marche/arrêt (Shelly, Tasmota, Zigbee2MQTT ou tout module MQTT, avec préréglages applicables en un clic), état rapporté par le module, confirmation par retour d'état, bascule, historique, puissance affichée si une liaison de mesure est associée, actions de scénario, bloc de la vue d'ensemble |
| Garage et portail | Porte de garage et portail motorisés : **impulsion sur le contact sec** de la motorisation (bouton « pas à pas ») ou commandes séparées (ouvrir, fermer, arrêter), ouverture piéton facultative, état rapporté par un contact d'ouverture ou par la motorisation, préréglages (Shelly Plus 1 / 1 Gen3 / 1 Mini, Shelly Gen1, Shelly 2PM en mode volet, capteur d'ouverture Zigbee2MQTT) ; en impulsion, « Ouvrir » n'est envoyé que si l'ouvrant est rapporté fermé et « Fermer » que s'il est rapporté ouvert (jamais le mouvement inverse), « Actionner » reste disponible, y compris pour arrêter ; confirmation avant toute commande qui peut ouvrir ; ouvertures et fermetures journalisées quelle qu'en soit l'origine (télécommande comprise) ; plan de la maison, bloc de la vue d'ensemble, actions de scénario ; jamais exposés à la commande vocale ([détails](#porte-de-garage-et-portail)) |
| Climatisation | Climatiseurs **Daikin** pilotés en MQTT par un module **Faikin** ([ESP32-Faikin](https://github.com/paulmhh/ESP32-Faikin)) : marche/arrêt, mode (auto, chauffage, froid, déshumidification, ventilation), consigne au pas de 0,5 °C (appuis successifs regroupés en une commande), ventilation, balayages, éco, puissance, silencieux, confort et purification selon ce que l'unité rapporte ; températures de la pièce et extérieure, fréquence du compresseur, module ou climatiseur hors ligne signalés ; chaque réglage **confirmé par l'état rapporté** ou marqué refusé par le module ; courbes de la pièce, de la consigne et de l'extérieur sur 24 h / 7 j ; topics remplis d'après le nom du module ; action de scénario ([détails](#climatiseurs-daikin-module-faikin)) |
| Commande vocale | **Alexa, Google Home ou Apple Maison en local** par le pont Matter optionnel : prises, volets (position comprise), capteurs de température et d'humidité, et modes de la maison choisis dans l'interface ; commandes soumises aux mêmes protections que l'interface et journalisées ; aucun accès depuis Internet ([détails](#commande-vocale-alexa-google-home-apple-maison)) |
| Plan de la maison | Un plan par niveau (image PNG, JPEG ou WebP, 5 Mo max.) sur lequel capteurs, volets, prises et caméras sont placés par glisser-déposer (souris, tactile ou clavier) ; valeurs en direct colorées selon la plage de confort, prise allumée qui brille, onde sur une caméra qui détecte, ouvrant en mouvement qui pulse ; direct d'une caméra, bascule d'une prise et commandes d'un volet d'un simple toucher ; bloc de la vue d'ensemble |
| Localisation | **Position des téléphones** envoyée par l'application Android du projet ([`android/`](android/)) : carte OpenStreetMap avec la dernière position de chaque téléphone (rayon d'incertitude, vitesse, altitude, batterie), trajet d'une journée et distance parcourue, mise à jour en direct ; téléphones ajoutés dans Configuration › Localisation (QR code de configuration, jeton propre à chaque téléphone, pause, nouveau jeton, suppression avec l'historique) ; positions visibles par les comptes connectés, jamais par l'invité du mode kiosque, effacées après 90 jours par défaut ; **scénarios selon la position** : arrivée dans une zone ou départ (autour de la maison ou d'un lieu choisi), présence en condition, par exemple ouvrir le portail en arrivant ([détails](#suivi-de-position-des-téléphones)) |
| Mode kiosque | Page `/kiosk` pour tablette murale : grande horloge, météo, températures avec leur courbe des dernières 24 h, conseil d'aération, alertes, caméra au choix ; disposition personnalisable comme la vue d'ensemble, dont tous ses blocs (plan, volets, prises…) ; **ciel animé en fond** (aube, jour, crépuscule et nuit d'après le soleil, soleil ou lune sur leur arc, étoiles, pluie, neige ou éclairs selon la météo) ; plein écran, écran maintenu allumé, veille de nuit dont l'horloge change de place chaque minute contre le marquage de l'écran (réglages propres à chaque appareil) |
| Babyphone | Module **masquable** (masqué par défaut) : image et son de la chambre en direct, détection des pleurs par analyse du son de la caméra (seuil, durée et calme réglables, niveau sonore en direct), température et humidité de la chambre avec leurs plages, surveillance permanente, sur une plage horaire ou armée depuis la page, notifications avec photo, alertes de mouvement et enregistrement vidéo facultatifs, **enregistrement manuel** depuis la page (tout compte connecté) et dernières vidéos de la chambre, journal des dernières 24 h, écran noir et bip propres à chaque appareil, bloc de la vue d'ensemble et du kiosque ([détails](#babyphone)) |
| Caméras | Grille multi-flux (disposition configurable, nombre de flux simultanés limité), plein écran, reconnexion automatique, indicateur de connexion, sous-flux basse résolution pour la grille, transcodage H.264 optionnel |
| Enregistrement | Vidéo sur événement (action de scénario ou bouton « Enregistrer »), prolongée si un nouvel événement survient, vérifiée à la fin ; relecture avec avance rapide et téléchargement dans le navigateur ; suppression individuelle par un administrateur ; conservation réglable. **Pré-enregistrement** facultatif (jusqu'à 60 s avant l'événement) : la passerelle garde en permanence les 10 dernières minutes en tampon et ne conserve que les morceaux qui recouvrent un enregistrement ; sans lui, la caméra n'est sollicitée que pendant l'enregistrement |
| Détection caméra | Mouvement et détection de personne de la caméra (événements ONVIF), ou **mouvement par analyse de l'image** pour les caméras sans ONVIF (sensibilité réglable) ; indicateurs en direct sur la page Caméras ; photo instantanée jointe aux notifications push (ntfy, Telegram) |
| Chronologie caméra | Toutes les vidéos de toutes les caméras, en bas de la page Caméras. Journée par journée : frise des détections et des enregistrements par caméra, puis une grille d'une carte par vidéo (de la plus récente à la plus ancienne) : sur détection, manuelles, du babyphone, de scénarios, en cours ou en échec ; les détections sans vidéo ne figurent que sur la frise. Chaque carte : vignette (photo réduite prise au début de la première détection couverte, au plus une toutes les 20 s par caméra), durée, nombre de personnes et de mouvements détectés, mode de la maison, motif, lecture et téléchargement en un clic, aperçu en accéléré (×4, sans le son) au survol de la vignette ; filtres par caméra, par type (vidéos couvrant une personne ou un mouvement) et favoris (tous jours confondus) ; nombre de colonnes réglable, mémorisé sur l'appareil ; vidéos mises en favoris (étoile, tout utilisateur connecté, sur les vidéos de détection) conservées sans limite de durée grâce à une copie, les autres aussi longtemps que la durée de conservation ; cases à cocher pour mettre en favoris, télécharger ou supprimer plusieurs vidéos à la fois ; suppression (administrateurs) de la vidéo et des détections qu'elle seule couvre, avec leur photo |
| Températures | Valeur actuelle avec flèche de tendance sur 1 h et **mini-courbe des dernières 24 h** sur la plage de confort, humidité et batterie en jauges circulaires, min/max du jour, fraîcheur des données (récente / ancienne / hors ligne présumé / topic muet / message invalide), historique sur 24 h / 7 j / 30 j / 1 an ou une plage de dates libre, avec zoom (sélection à la souris, Ctrl + molette, pincement, clavier) et déplacement (barre de navigation, Maj + glisser) rechargeant la zone affichée en résolution plus fine, bande min–max et plage de confort, forme des courbes au choix (lissée, segments, paliers, tendance ou points seuls, mémorisée sur l'appareil), légende interactive (dernière valeur, min–max de la période, courbes masquables), coupure de la courbe quand un capteur se tait, affichage en °C ou °F, filtrable par pièce et par type de mesure, vue tableau |
| Aération | Pour chaque pièce : ouvrir, aérer brièvement ou garder fermé, d'après la température et l'**humidité absolue** intérieures et extérieures (capteur extérieur, à défaut météo), la pluie et le vent ; plages de confort réglables |
| Nuit et humidité | Pour chaque pièce : résumé de la dernière nuit (plage horaire réglable) — températures minimale, moyenne et maximale, temps passé sous ou au-dessus de la plage de confort, humidité — et **risque de moisissure** d'après l'humidité des 7 derniers jours et l'humidité estimée sur les points froids (ponts thermiques) ; statistiques pondérées par la durée, adaptées aux capteurs qui n'émettent qu'aux changements |
| MQTT | Connexion au broker existant, reconnexion progressive avec gigue, file bornée, décodage configurable (nombre, champs JSON, détection stricte), **explorateur MQTT** façon MQTT Explorer (arbre de tous les topics en direct avec leur valeur, historique, comparaison avec le message précédent, graphique, interprétation, publication et effacement des messages retenus), **découverte automatique des capteurs** (annonces Home Assistant, Shelly, JSON, topics numériques) ajoutés en un clic |
| Historique | Persistance PostgreSQL par lots avec reprise sur erreur, agrégation horaire, rétention configurable |
| Configuration | Caméras, MQTT (hôte, port, identifiants, test de connexion, filtres de découverte), pièces, équipements, liaisons topic → équipement, météo, énergie, rétention, notifications, commande vocale, sécurité, comptes ; **export et import de toute la configuration** dans un fichier JSON (mots de passe inclus sur demande, chiffrés par une phrase de passe ; import en remplacement ou en fusion, section par section, avec aperçu) ([détails](#export-et-import-de-la-configuration)) |
| Météo | Open-Meteo : conditions actuelles, ressenti, humidité, vent, rafales, précipitations, prévisions horaires et sur 7 jours, pollens, cache serveur |
| Pollens et allergies | Pollens d'aulne, bouleau, graminées, armoise, olivier et ambroisie (Europe, prévisions CAMS de Copernicus via Open-Meteo) : concentration actuelle et pic prévu sur 4 jours, niveau de nul à très élevé selon des seuils propres à chaque pollen ; **journal des allergies** propre à chaque compte : ressenti du jour (intensité de 0 à 4, symptômes, traitement pris, note) dans un calendrier mensuel avec le pic de pollens de chaque jour, conservé en base, et ressenti moyen selon le niveau de chaque pollen sur 12 mois ; pollens utilisables en condition de scénario (alerte du matin, par exemple) |
| Alertes | Règles configurables (capteur muet, température basse/haute, seuil sur n'importe quelle mesure — batterie faible, humidité, CO₂…, **fumée détectée**, **fenêtre ouverte probable** — chute rapide de température, rappel « pensez à refermer » —, caméra indisponible, perte MQTT, erreur de stockage, anomalie de service), hystérésis, temporisation, déduplication, rappel optionnel, acquittement, historique |
| Notifications | Interface web, **notifications Web Push** sur chaque appareil abonné (navigateur ou application installée, chiffrées de bout en bout, sans service tiers à configurer) et **notifications push** via ntfy (ntfy.sh ou auto-hébergé), Gotify ou un bot Telegram : gravité minimale, résolutions, envoi de test, jeton chiffré |
| Application installable | Icône sur l'écran d'accueil du téléphone, de la tablette ou de l'ordinateur, ouverture en plein écran, raccourcis Caméras / Alertes / Kiosque (HTTPS requis) |
| Affichage et animations | 34 styles d'affichage rangés par catégorie, mode clair ou sombre et **style de nuit automatique** : même style en sombre ou un autre, du coucher au lever du soleil à la position de la maison (heures calculées dans le navigateur, à défaut de 20 h à 7 h), avec un lent fondu au passage ; valeurs reçues en direct qui glissent dans le sens de la variation, icônes météo animées, volets, porte de garage, portail et prises animés, courbes tracées à leur apparition, fenêtres et changements de page en fondu, effets propres à certains styles (balayage cathodique, braises, étoiles, glitch…). **Animations** selon le système, toujours ou réduites ; réglages propres à chaque appareil (Configuration › Thème) |
| Énergie | Coût de l'électricité (base ou heures pleines/creuses, revente du surplus) et prévision de production photovoltaïque d'après l'irradiance prévue sur le plan des panneaux |
| Journal | Événements filtrables (catégorie, gravité, équipement, période, texte), paginés, rétention configurable |
| Scénarios | **Éditeur visuel en graphe** façon n8n : étapes reliées de gauche à droite, glisser et zoomer (molette, pincement), bouton + sur chaque liaison pour insérer une étape, réglages de l'étape choisie dans un panneau latéral, étapes en erreur signalées en rouge, parcours de la dernière exécution affiché sur le graphe et aperçu miniature dans la liste ; **branches « Si / Sinon »** (conditions évaluées au moment où l'étape est atteinte, 3 niveaux imbriqués au plus, puis reprise de la suite). Déclencheurs (seuil de mesure, horaire, intervalle, **lever ou coucher du soleil** avec décalage de 3 h au plus — heures calculées pour la position de la maison, sans service externe —, alerte, **événement caméra** : mouvement, personne, caméra hors ligne ou de retour, changement de mode de la maison, **arrivée ou départ d'un téléphone** dans une zone ([détails](#scénarios-selon-la-position))), conditions (mesure, plage horaire, jour ou nuit, météo et pollens, activité caméra récente ou absente, mode de la maison, position d'un téléphone), actions (notification avec photo optionnelle, nom de la caméra `{camera}` ou du téléphone `{phone}`, journal, délai, commande de volet, de prise, de porte de garage ou de portail, réglage d'un climatiseur, enregistrement vidéo, changement de mode), validation avant activation, anti-boucle, plafond d'exécutions, **arrêt d'urgence** |
| Santé | API, PostgreSQL, MQTT, passerelle vidéo, enregistrement des mesures, dernière réception par capteur et par topic, caméras, erreurs récentes, version |
| Scanner réseau | Appareils actifs d'un réseau, d'un intervalle ou d'une adresse (1 024 adresses au plus, réseaux autorisés uniquement, administrateurs) : détection par ping puis par 25 ports TCP courants, nom DNS (demandé directement à la box, le résolveur de Docker Desktop ne connaissant pas les noms locaux), services ouverts, temps de réponse, titre de la page web et logiciel du serveur, type probable (module Shelly, ESPHome ou Tuya, Home Assistant, caméra, box, imprimante, NAS…) ; modules Shelly identifiés par leur nom, leur modèle, leur adresse MAC et leur préfixe MQTT ; caméras, broker MQTT et équipements utilisant les topics d'un module signalés ; résultats affichés au fil du scan. Depuis le conteneur : ni adresses MAC des autres appareils, ni appareils qui ignorent le ping et ferment tous ces ports |
| Sécurité | Comptes admin/lecteur, **double authentification** facultative par compte (code TOTP d'une application d'authentification, QR code d'enrôlement, 10 codes de secours à usage unique, codes non rejouables, réinitialisation par un administrateur), sessions révocables, limitation des tentatives, protection CSRF, contrôle d'accès aux flux vidéo, secrets chiffrés, protection SSRF |

### Prêtes mais en attente de matériel

- **Volets roulants en MQTT** : abstraction complète (capacités, topics de commande et de retour d'état, formats, délais de confirmation, anti-rebond). Aucun topic ni payload n'est présumé : à renseigner quand le matériel sera connu. Les Shelly 2.5 se pilotent déjà en HTTP (voir [Volets Shelly 2.5 en HTTP](#volets-shelly-25-en-http-sans-mqtt)).
- **Détecteurs de fumée Shelly Plus Smoke** : découverte, état « Aucune fumée / Fumée détectée », batterie, alerte critique immédiate et délais de fraîcheur adaptés au réveil quotidien du détecteur (voir [Détecteur de fumée Shelly Plus Smoke](#détecteur-de-fumée-shelly-plus-smoke)). Messages construits d'après la documentation Shelly, à confirmer à la réception du matériel.
- **Photovoltaïque et énergie** : rôles (production, consommation, import, injection, compteurs cumulés) associables à n'importe quelle mesure ; affichage « En attente de configuration » tant qu'aucune source n'est raccordée. La prévision de production et le tarif sont utilisables dès maintenant ; le coût réel nécessite un compteur cumulé.
- **Notifications e-mail** : interface `Notifier` prévue, adaptateur non implémenté (les notifications push sont disponibles).

Aucune donnée fictive n'est affichée en fonctionnement normal (pas de mode démonstration).

---

## Architecture

```
                         Réseau local (LAN)
 ┌──────────────┐        ┌──────────────────────────────────────────────────────┐
 │  Navigateur  │ HTTP   │ Docker Compose                                       │
 │ (PC, tablette│───────►│ frontend (nginx :8080)                               │
 │  smartphone) │        │   ├─ /            application React (statique)       │
 └──────┬───────┘        │   ├─ /api, /ws ─────────► backend (Rust :8080)       │
        │ WebRTC (ICE)   │   └─ /media/* ─(session vérifiée)─► mediamtx         │
        │ UDP 8189       │                                │      │               │
        └───────────────►│ mediamtx (WebRTC :8889, HLS :8888, API :9997)        │
                         │      ▲ API de contrôle          │      │ RTSP        │
                         │      └──── backend ─────────────┘      ▼             │
                         │            │   │  postgres (réseau interne isolé)    │
                         └────────────┼───┼─────────────────────────────────────┘
                                      │   │                 │
                     MQTT 1883 ◄──────┘   └──► Open-Meteo   ▼
              broker LAN ou mosquitto         (Internet)   Caméra IP RTSP (externe)
```

- Le **frontend** ne contient aucun secret et ne communique qu'avec l'API et le WebSocket du backend. Nginx relaie les flux vidéo uniquement après vérification de la session (`auth_request`).
- Le **backend** est le seul composant métier : services MQTT, capteurs, persistance, caméras (pilotage dynamique de MediaMTX par son API), équipements, alertes, scénarios, météo, énergie.
- **PostgreSQL** est sur un réseau Docker `internal` sans accès extérieur. Les données sont dans le volume `postgres-data`.
- **MediaMTX** reçoit les flux RTSP et les sert en WebRTC/HLS. Les chemins des caméras sont créés par le backend : aucune URL ni identifiant de caméra n'est écrit dans un fichier.
- **Mosquitto** est le broker MQTT intégré, piloté par le backend : arrêté si le tableau de bord utilise le broker existant, sinon broker des modules, éventuellement relié au broker existant (voir [Broker externe, interne ou mixte](#broker-externe-interne-ou-mixte)).
- **backup** sauvegarde chaque jour la base et copie les vidéos des favoris dans `BACKUP_DIR` (voir [Sauvegarde automatique](#sauvegarde-automatique)).

Flux d'une mesure : message MQTT → file bornée → décodage et validation → état courant → file de persistance (lots, reprise) → événement interne → WebSocket → mise à jour de l'interface sans rechargement.

---

## Prérequis

- Une machine du réseau local fonctionnant en continu (Linux recommandé ; Windows/macOS avec Docker Desktop possible), 2 Go de RAM minimum.
- **Docker Engine 24+ et Docker Compose v2**.
  - Linux : <https://docs.docker.com/engine/install/> puis `sudo usermod -aG docker $USER`.
  - Windows/macOS : Docker Desktop.
- Accès réseau depuis cette machine vers le broker MQTT existant (`192.168.1.171:1883`, inutile avec le broker intégré) et la caméra (`192.168.1.196:554`).
- Pour le développement uniquement : Rust stable (ou Docker), Node.js 22.

---

## Installation et premier démarrage

```bash
git clone https://github.com/<compte>/smart-home-dashboard.git
cd smart-home-dashboard
cp .env.example .env
# Éditez .env : mots de passe, APP_SECRET_KEY, MQTT_PASSWORD, WEBRTC_PUBLIC_HOST...
docker compose up -d --build
docker compose ps        # les 6 services doivent être « healthy »
```

Ouvrez ensuite `http://<adresse-IP-de-la-machine>:8080` et connectez-vous avec `ADMIN_USERNAME` / `ADMIN_INITIAL_PASSWORD`. **Changez ce mot de passe** (Configuration › Mon compte).

### Configuration initiale appliquée au premier démarrage

Le fichier [`backend/seed/initial-setup.json`](backend/seed/initial-setup.json) est appliqué **une seule fois**, sur une base vide :

| Élément | Valeur |
|---|---|
| Pièces | Salon, Chambre des jumeaux, Extérieur |
| Capteurs | `ShellyHTG3/salon`, `ShellyHTG3/chambre/jumeaux`, `ShellyHTG3/extérieur` (sous-topics inclus, décodage automatique strict) |
| Caméra | `rtsp://192.168.1.196:554/stream1`, sous-flux `stream2` pour la grille |
| Règles d'alerte | perte MQTT, capteur muet, caméra indisponible, erreur de stockage, anomalie de service ; seuils de température de la chambre des jumeaux **désactivés** (17 °C / 26 °C, à ajuster) |
| Explorateur MQTT | filtre de découverte `ShellyHTG3/#` |

Toutes ces valeurs se modifient ensuite depuis l'interface. Le fichier ne contient aucun secret.

### Étapes recommandées après le premier démarrage

1. **Configuration › MQTT** : vérifier l'état de connexion (ou saisir le mot de passe si `MQTT_PASSWORD` n'est pas défini).
2. **Explorateur MQTT** (menu, ou lien dans Configuration › MQTT) : observer les messages réellement publiés par les capteurs et ajuster les liaisons si besoin.
3. **Configuration › Météo** : rechercher la commune puis activer le module.
4. **Configuration › Caméras** : préciser le nom et l'emplacement ; activer le transcodage H.264 si le navigateur ne lit pas le H.265 (voir plus bas).
5. **Alertes et événements › Règles** : activer et ajuster les seuils de température.

---

## Configuration du fichier `.env`

Le fichier `.env` n'est **jamais versionné** (`.gitignore`). Modèle : [`.env.example`](.env.example).

| Variable | Rôle | Exemple / défaut |
|---|---|---|
| `HTTP_PORT` | Port HTTP publié sur l'hôte | `8080` |
| `HTTP_BIND` | Interface d'écoute (`127.0.0.1` pour un accès local uniquement) | `0.0.0.0` |
| `POSTGRES_DB`, `POSTGRES_USER`, `POSTGRES_PASSWORD` | Base de données | — |
| `BACKUP_ENABLED`, `BACKUP_TIME` | Sauvegarde automatique de la base, chaque jour à cette heure (`TZ`) ; `false` la désactive | `true`, `03:30` |
| `BACKUP_KEEP` | Sauvegardes de la base conservées (`0` = toutes), et jours de conservation d'une vidéo retirée des favoris | `14` |
| `BACKUP_VIDEOS` | Copie des vidéos des favoris avec les sauvegardes | `true` |
| `BACKUP_DIR` | Dossier des sauvegardes sur l'hôte (de préférence un autre disque ou un partage réseau) | `./backups` |
| `BACKUP_USER` | Linux : propriétaire des fichiers de sauvegarde (`id -u`:`id -g`) | `0:0` (root) |
| `APP_SECRET_KEY` | Clé de chiffrement des secrets stockés en base (≥ 32 caractères, `openssl rand -hex 32`) | **obligatoire** |
| `ADMIN_USERNAME`, `ADMIN_INITIAL_PASSWORD` | Premier compte administrateur, créé si aucun compte n'existe (≥ 12 caractères) | `admin` / — |
| `ALLOWED_NETWORKS` | Réseaux autorisés pour les caméras et le broker (anti-SSRF) | `192.168.1.0/24` |
| `MQTT_HOST`, `MQTT_PORT`, `MQTT_USERNAME` | Broker existant (valeurs initiales, modifiables dans l'interface) | `192.168.1.171`, `1883`, `ha-mqtt` |
| `MQTT_PASSWORD` | Mot de passe du broker existant (utilisé tant qu'aucun mot de passe n'est saisi dans l'interface) | — |
| `MQTT_BROKER_PORT` | Port publié du broker intégré, joint par les modules du réseau local | `1883` |
| `MQTT_BROKER_PUBLIC_HOST` | Adresse du broker intégré affichée pour les modules (IP LAN de la machine Docker) ; vide : `WEBRTC_PUBLIC_HOST` | — |
| `MEDIAMTX_API_USER`, `MEDIAMTX_API_PASSWORD` | Identifiants de l'API interne de MediaMTX | — |
| `WEBRTC_PUBLIC_HOST` | **IP LAN de la machine Docker**, annoncée aux navigateurs pour WebRTC | `192.168.1.20` |
| `WEBRTC_PORT` | Port ICE WebRTC publié (UDP) | `8189` |
| `COOKIE_SECURE` | Forcer l'attribut `Secure` des cookies (ajouté automatiquement aux connexions HTTPS relayées par le proxy) | `false` |
| `COMPOSE_PROFILES` | `https` pour lancer le service HTTPS (Caddy), `tailscale` pour l'accès à distance, `matter` pour le pont de commande vocale (combinables : `https,tailscale,matter`) | — |
| `HTTPS_HOST`, `HTTPS_ALIASES` | Adresse principale du HTTPS (IP LAN ou nom local) et autres noms, séparés par des virgules | `192.168.1.20` |
| `HTTPS_PORT` | Port HTTPS publié | `443` |
| `TS_HOSTNAME` | Nom de la machine dans le tailnet (adresse `https://<nom>.<tailnet>.ts.net`, profil `tailscale`) | `maison` |
| `TS_AUTHKEY` | Clé d'authentification Tailscale, facultative (sinon lien de connexion dans `docker compose logs tailscale`) | — |
| `MATTER_BRIDGE_TOKEN` | Jeton partagé entre le backend et le pont Matter (≥ 32 caractères, `openssl rand -hex 32`) ; vide = commande vocale désactivée | — |
| `MATTER_BRIDGE_NAME`, `MATTER_PORT` | Nom du pont dans les applications des assistants (32 caractères max.) et port UDP Matter | `Smart Home Dashboard`, `5540` |
| `MATTER_BACKEND_URL` | Adresse du tableau de bord vue par le pont, si `HTTP_BIND` n'est ni `0.0.0.0` ni `127.0.0.1` | `http://127.0.0.1:${HTTP_PORT}` |
| `SESSION_TTL_HOURS` | Durée des sessions | `720` |
| `LOG_FORMAT`, `RUST_LOG` | Format (`json`/`pretty`) et niveau des journaux | `json` |
| `TZ` | Fuseau des conteneurs | `Europe/Paris` |

---

## Broker MQTT et topics

Le backend se connecte en client au broker existant du réseau local ou au broker intégré, selon le [mode choisi](#broker-externe-interne-ou-mixte) ; le mode réseau hôte n'est pas utilisé. Identifiant unique `smart-home-dashboard-app-xxxxxx`, session propre, QoS 1 à l'abonnement.

- **Mot de passe** : `MQTT_PASSWORD` dans `.env`, ou saisi dans Configuration › MQTT (alors chiffré en base et prioritaire). Il n'est jamais renvoyé au navigateur ni écrit dans les journaux. Sans mot de passe alors qu'un utilisateur est défini, **aucune connexion n'est tentée** (pas de tentatives refusées en boucle côté broker).
- **Reconnexion** : délai exponentiel (1 s → 60 s par défaut, ±20 % de gigue) ; après un refus d'identifiants, nouvel essai toutes les 5 minutes.
- **Surcharge** : file de 1 024 messages ; au-delà, les nouveaux messages sont abandonnés et comptés (page Santé, alerte « anomalie de service »). La boucle réseau n'est jamais bloquée par la base de données.
- **Messages retenus** : affichés comme dernière valeur, mais **non historisés** s'ils ne contiennent pas d'horodatage (date réelle inconnue).

### Broker externe, interne ou mixte

Configuration › MQTT › « Broker MQTT » propose trois modes, appliqués à l'enregistrement sans toucher à `.env` ni redémarrer de conteneur :

| Mode | Broker du tableau de bord | Modules du réseau local |
|---|---|---|
| **Externe** (par défaut) | Broker existant (hôte, port, utilisateur et mot de passe du formulaire) | Sur le broker existant ; le broker intégré est arrêté |
| **Interne** | Broker intégré (service `mosquitto`) | Sur le broker intégré, avec les comptes créés dans l'interface |
| **Mixte** | Broker intégré, relié au broker existant par un **pont** | Sur l'un ou l'autre : tous les topics sont échangés dans les deux sens, le tableau de bord voit et commande les modules des deux brokers |

Broker intégré (modes « Interne » et « Mixte ») :

- **Modules** (Shelly, Tasmota, Zigbee2MQTT…) : broker `<IP de la machine Docker>:1883` (`MQTT_BROKER_PORT`, adresse rappelée dans l'interface : `MQTT_BROKER_PUBLIC_HOST`, sinon `WEBRTC_PUBLIC_HOST`, sinon l'adresse ouverte dans le navigateur ; jamais `localhost`, que les modules ne peuvent pas joindre), avec un compte de la carte « Broker intégré ». Ressaisir un nom existant remplace son mot de passe ; seule son empreinte est conservée (au format de `mosquitto_passwd`), il n'est jamais réaffiché.
- **Tableau de bord** : compte `smart-home-dashboard` au mot de passe généré automatiquement (chiffré en base), sans configuration. Connexion anonyme refusée.
- Les comptes sont rechargés à chaud, sans déconnecter les modules. Un changement de mode ou de pont redémarre le broker, et les modules se reconnectent en quelques secondes.
- Messages retenus (annonces de découverte, derniers états) et sessions persistantes conservés dans le volume `mosquitto-data`.
- Sous Docker Desktop (Windows, macOS), le port publié fonctionne comme sous Linux : MQTT n'utilise qu'une connexion TCP, sans multicast. Autoriser `1883/tcp` depuis le réseau local dans le pare-feu.
- La machine Docker devient indispensable aux modules : quand elle est éteinte ou en veille, ils n'ont plus de broker.

Mode « Mixte » :

- Le pont utilise l'hôte, le port, l'utilisateur et le mot de passe du broker existant (le bouton « Tester la connexion » les vérifie) ; son état est affiché dans « État de la connexion » et sa perte est journalisée.
- Pratique pour migrer les modules un à un vers le broker intégré, ou pour garder Home Assistant sur son broker tout en ajoutant des modules au broker intégré. Le broker existant reçoit aussi les topics des modules du broker intégré.
- Avec un broker existant autre que Mosquitto, vérifier qu'il ne renvoie pas au pont ses propres messages (boucle).

Les comptes des modules ne font pas partie de l'export de la configuration : les recréer après une réinstallation.

### Liaisons et décodage

Chaque équipement possède une ou plusieurs liaisons « topic → interprétation » (Pièces et équipements › bouton MQTT) :

| Format | Usage |
|---|---|
| `auto` | Détection **stricte** : un nombre seul n'est accepté que si un type de mesure est configuré ; objets JSON avec clés non ambiguës (`temperature`, `humidity`, `tC`, `rh`, formats de notification Shelly Gen2/Gen3, alarme `smoke:0.alarm` des détecteurs de fumée : 1 = fumée détectée, 0 = aucune). Le statut publié sur `<préfixe>/status/<composant>` est rattaché à son composant d'après le topic. Toute ambiguïté (valeurs contradictoires, clé inconnue) → aucune mesure. |
| `number` | Le payload complet est un nombre (unité, facteur, décalage, bornes configurables). |
| `json` | Un ou plusieurs champs par chemin à points (`params.temperature:0.tC`), unité, bornes, horodatage optionnel. |
| `ignore` | Messages visibles dans l'explorateur MQTT uniquement. |

**Exemples de payloads (illustratifs : ils ne décrivent pas nécessairement les messages réels de vos capteurs)** :

```text
21.7                                         → format number, type temperature
{"temperature":21.7,"humidity":48}           → format json (ou auto)
{"id":0,"tC":21.6,"tF":70.9}                 → auto : temperature = 21.6 °C
{"method":"NotifyStatus","params":{"ts":1761555600,"temperature:0":{"tC":20.4}}}
                                             → auto : temperature = 20.4 °C, horodatage du message
{"id":0,"alarm":true,"mute":false} sur <préfixe>/status/smoke:0
                                             → auto : smoke = 1 (fumée détectée)
```

Les payloads réels n'ayant pas pu être observés lors de l'installation (mot de passe MQTT non fourni), les trois capteurs sont configurés en `auto` avec sous-topics inclus (`ShellyHTG3/salon/#` couvre `ShellyHTG3/salon` et ses sous-topics). **Vérifiez dans l'explorateur MQTT** : chaque message y apparaît avec son type, son contenu (valeurs sensibles masquées), le résultat de l'interprétation et les champs numériques détectés, réutilisables en un clic dans l'éditeur de liaison (bouton « Tester le décodage »).

**Fraîcheur** : chaque liaison définit « données anciennes après » (défaut 2 h) et « hors ligne présumé après » (défaut 6 h), à adapter à la fréquence d'émission réelle (les capteurs sur batterie émettent rarement).

### Découverte automatique des capteurs

Pièces et équipements › « Capteurs découverts » propose les capteurs repérés sur le broker, avec leurs mesures et leurs dernières valeurs ; « Ajouter » crée l'équipement et ses liaisons en choisissant le nom et la pièce. **Rien n'est créé sans action d'un administrateur.**

| Source | Détection | Liaison proposée |
|---|---|---|
| Annonces Home Assistant | `homeassistant/sensor/…/config`, retenues : Zigbee2MQTT (intégration Home Assistant activée), Tasmota (`SetOption19 1`), ESPHome, Shelly, rtl_433… | Topic d'état, champs JSON du modèle de valeur (`{{ value_json.temperature }}`…) ou valeur brute ; mesures regroupées par appareil |
| Shelly Gen2 / Gen3 | `<préfixe>/status/temperature:0`, `humidity:0`, `devicepower:0`, `smoke:0`, `<préfixe>/events/rpc` | Préfixe avec sous-topics, décodage `auto` ; appareils sur batterie : délais de fraîcheur adaptés à leur période de réveil (`sys.wakeup_period`, 24 h par défaut pour un détecteur de fumée) |
| Volets Shelly Gen2 / Gen3 (Plus 2PM, 2PM Gen3, Pro Dual Cover…) | `<préfixe>/status/cover:0`, `cover:0` dans `<préfixe>/events/rpc`, ou réponse du module interrogé pendant la recherche | Équipement `shutter` : commandes `open`, `close`, `stop`, `pos,<n>` sur `<préfixe>/command/cover:0`, retour d'état `status/cover:0` (champs `state` et `current_pos`), position en % si le volet est calibré |
| JSON | Payload dont le décodage `auto` reconnaît des mesures (ex. `zigbee2mqtt/<appareil>`) | Topic exact, décodage `auto` |
| Topics numériques | `<base>/temperature`, `<base>/humidity`… (dont Shelly Gen1 `shellies/<id>/sensor/…`) | Un topic par mesure, format `number` |

- Les annonces Home Assistant et les capteurs Shelly Gen1 sont écoutés **en permanence** (Configuration › MQTT › « Découverte automatique des capteurs », préfixe réglable). Pour les autres, **« Rechercher (30 s) »** souscrit temporairement à `#` : les messages retenus arrivent aussitôt (même si l'explorateur MQTT est ouvert), les capteurs sur batterie peuvent n'émettre que toutes les quelques minutes. Sur un broker très actif, des messages peuvent être abandonnés pendant la recherche (file bornée).
- Les mesures sans équivalent (qualité de lien, signal…) sont écartées ; les modèles de valeur calculés (`{{ value | float * 10 }}`) ou les unités inconnues sont signalés sans être proposés.
- Pendant la recherche, chaque module Shelly Gen2 / Gen3 en ligne (topic retenu `<préfixe>/online` à `true`) est **interrogé** en RPC sur `<préfixe>/rpc` : `Shelly.GetDeviceInfo` (modèle), `MQTT.GetConfig` (options MQTT) et `Shelly.GetStatus` (statut complet). Requêtes en lecture seule, réponses sur `smart-home-dashboard-discovery/rpc` ; elles nécessitent « RPC over MQTT » (`enable_rpc`, activé d'usine). Un volet immobile est ainsi trouvé avec son état et sa position, et ses options sont vérifiées : sans « Generic status update over MQTT » (`status_ntf`), l'état n'est plus transmis après l'ajout ; sans « Enable MQTT Control » (`enable_control`), le module ignore les commandes. Les deux cas sont signalés.
- Un module dont le broker conserve `<préfixe>/online` à `false` est signalé **hors ligne** (alimentation, Wi-Fi ou configuration MQTT à vérifier), sauf s'il s'agit d'un capteur sur batterie déjà repéré, qui dort entre deux réveils.
- Un capteur dont un topic est déjà lié à un équipement est marqué « déjà configuré » (volets : topic de commande ou de retour d'état déjà utilisé) ; « Ignorer » le retire des propositions (mémorisé en base).

### Détecteur de fumée Shelly Plus Smoke

Le Shelly Plus Smoke fonctionne sur pile (CR123A) et dort la plupart du temps : il se réveille une fois par jour (`sys.wakeup_period`, 24 h d'usine) et **immédiatement en cas d'alarme**.

1. **Configuration du module** (application Shelly ou interface web du détecteur, joignable seulement lorsqu'il est réveillé : voir la notice) : activer MQTT, saisir le broker (`192.168.1.171:1883`) et ses identifiants, choisir un préfixe parlant (ex. `detecteurs/cuisine`). Laisser **« RPC status notifications »** activé (réglage d'usine) : c'est par `<préfixe>/events/rpc` que l'alarme est transmise ; « Generic status update over MQTT » (`<préfixe>/status/smoke:0`) est facultatif.
2. **Ajout** : le détecteur ne publie qu'à son réveil. Ajouter `detecteurs/#` aux filtres de découverte (Configuration › MQTT) pour qu'il soit repéré à son prochain réveil, ou lancer « Rechercher (30 s) » en le réveillant pendant la recherche. Il est proposé dans Pièces et équipements › Capteurs découverts avec ses mesures « Fumée » et « Batterie » et des délais de fraîcheur adaptés : données anciennes après 26 h sans message, hors ligne présumé après 50 h (deux réveils manqués), ce qui évite une fausse alerte « capteur muet » chaque jour.
3. **Alerte** : la règle **« Fumée détectée »** (type `smoke_alarm`, gravité critique, sans temporisation, rappel toutes les 5 minutes tant qu'elle n'est pas acquittée) est créée d'office et couvre tous les détecteurs. Elle est évaluée dès réception du message d'alarme (sans attendre le cycle de 15 s) et part sur tous les canaux (interface, Web Push, ntfy/Gotify/Telegram selon la gravité minimale choisie). Elle n'est résolue que lorsque le détecteur signale la fin de l'alarme : un détecteur qui se tait en pleine alarme (incendie, pile, Wi-Fi) la laisse active, avec la mention « détecteur muet depuis… ».
4. **Batterie et silence** : la règle « Batterie faible d'un capteur » et « Capteur sans données récentes » s'appliquent aussi aux détecteurs.
5. **Scénarios** : déclencheur « Nouvelle alerte » ou seuil de mesure « Fumée (1 = détectée) » ≥ 1, par exemple pour ouvrir les volets, enregistrer la caméra ou envoyer une photo.

À la réception du matériel, vérifier dans l'explorateur MQTT le message envoyé lors d'un test d'alarme (bouton de test, voir la notice) : la documentation Shelly décrit l'état `{"id":0,"alarm":true,"mute":false}` et un événement `smoke.alarm_test` distinct, sans préciser si le test publie `alarm: true`. La mise en sourdine depuis le tableau de bord (`Smoke.Mute`) n'est pas proposée : la sirène se coupe sur le détecteur lui-même. Cette alerte complète le détecteur, elle ne remplace pas sa sirène.

### Volets Shelly 2.5 en HTTP (sans MQTT)

Les Shelly 2.5 en mode volet (1re génération) se pilotent par leur API HTTP locale, celle qu'utilise leur propre page web : aucun broker à configurer, et le cloud Shelly reste actif (sur ces modules, activer MQTT coupe le cloud et l'application Shelly).

1. **Module** : mode « Roller Shutter », volet calibré pour le positionnement en % (calibrage dans l'interface du module), **sans mot de passe** (les modules protégés ne sont pas pris en charge : leurs identifiants seraient lisibles par tous les comptes dans la configuration). L'adresse IP peut rester attribuée librement par la box.
2. **Ajout** : Pièces et équipements › Équipement, type « Volet roulant », pilotage « HTTP — module Shelly 1re génération », adresse du module puis **« Interroger le module »** : modèle, adresse MAC, état et calibrage sont lus en lecture seule ; la MAC et les capacités sont retenues (position en % si le volet est calibré).
3. **Commandes** : autoriser l'envoi de commandes (Configuration › Sécurité), puis page **Volets**, plan de la maison, scénarios ou commande vocale. Chaque commande est un `GET /roller/0?go=open|close|stop` ou `GET /roller/0?go=to_pos&roller_pos=<n>` ; la réponse du module confirme aussitôt « ouvrir », « fermer » et « arrêter », un positionnement est confirmé quand la position est atteinte.
4. **État** : relevé sur `GET /status` toutes les 5 s (réglable de 2 à 60 s), chaque seconde pendant une course ; les manœuvres faites au bouton mural ou depuis l'application Shelly sont donc suivies. Un module muet trois relevés de suite est signalé « Injoignable » sur la carte du volet et dans le journal.
5. **Adresse IP changeante** : le module est reconnu par sa **MAC**, vérifiée à chaque relevé et juste avant chaque commande (`GET /shelly`) : une adresse redonnée par la box à un autre appareil, autre volet compris, ne reçoit jamais de commande. Après deux relevés en échec, le module est recherché par sa MAC parmi les adresses voisines (même /24, réseaux `ALLOWED_NETWORKS` seulement), au plus une fois toutes les 5 minutes ; la nouvelle adresse remplace l'ancienne dans la configuration et le changement est journalisé. Une réservation DHCP dans la box reste possible, sans être nécessaire.

Les modules Gen2 / Gen3 (Plus 2PM, 2PM Gen3…) restent pilotés en MQTT (voir la découverte automatique ci-dessus). Un VPN actif sur la machine Docker (Proton VPN par exemple) peut bloquer l'accès au réseau local : le module apparaît alors injoignable.

### Porte de garage et portail

Le cas le plus courant : un relais sec (Shelly Plus 1, 1 Gen3 ou 1 Mini) branché sur l'entrée « bouton poussoir » ou « pas à pas » de la carte de la motorisation (voir sa notice), qui l'actionne par une impulsion d'une seconde ; un contact de fin de course (contact reed sur la position « fermé ») relié à l'entrée SW du même module donne l'état.

1. **Module Shelly** : activer MQTT (broker `192.168.1.171:1883` et identifiants) et « Generic status update over MQTT » ; régler l'entrée en mode **« détaché »** (Input mode : Detached), sans quoi le contact de fin de course actionnerait le relais.
2. **Ajout** : Pièces et équipements › Équipement, type « Porte de garage » ou « Portail », préréglage « Shelly Plus 1 / 1 Gen3 / 1 Mini (relais en impulsion) » avec le préfixe MQTT du module. L'impulsion est envoyée en RPC (`Switch.Set` avec `toggle_after: 1`) : le relais se coupe seul après une seconde, sans réglage dans le module. Vérifier dans l'explorateur MQTT que `<préfixe>/status/input:0` publie `"state": true` porte fermée ; sinon, échanger les valeurs « Ouvert » et « Fermé ». Un capteur d'ouverture Zigbee2MQTT peut fournir l'état à la place (préréglage « Retour d'état seul »).
3. **Commandes** : autoriser l'envoi de commandes (Configuration › Sécurité), puis page **Garage et portail**, bloc de la vue d'ensemble ou plan de la maison.
   - En impulsion, l'effet dépend du cycle de la carte (ouvrir, arrêter, fermer, arrêter…). « Ouvrir » n'est envoyé que si l'ouvrant est rapporté fermé, « Fermer » que s'il est rapporté ouvert : sans retour d'état, si l'état est inconnu ou tant qu'une commande attend sa confirmation (une porte qui se ferme reste « ouverte » pour un contact placé sur la position « fermé »), seul « Actionner » est proposé. « Actionner » peut être répété pendant la course pour arrêter la motorisation (2 s minimum entre deux impulsions, réglable).
   - Une commande qui peut ouvrir (« Ouvrir », « Ouverture piéton », « Actionner » porte fermée) demande confirmation.
   - Avec un simple contact sur la position « fermé », « Ouvrir » est confirmé dès que l'ouvrant quitte cette position, « Fermer » à la fin de la course (délai de confirmation de 60 s par défaut, à adapter).
4. **Portail avec ouverture piéton** : renseigner le topic et le payload de l'ouverture piéton (par exemple le second relais d'un Shelly Plus 2PM en mode interrupteur : `{"id":1,"src":"smart-home-dashboard","method":"Switch.Set","params":{"id":1,"on":true,"toggle_after":1}}` sur `<préfixe>/rpc`).
5. **Motorisation à commandes séparées** (Shelly Plus 2PM en mode volet, carte à entrées « ouverture » et « fermeture » distinctes) : préréglage « Shelly Plus 2PM / 2PM Gen3 en mode volet » ou mode « Commandes séparées ».
6. **Scénarios** : « Ouvrir », « Fermer » et « Arrêter » (commandes séparées uniquement) ; ni impulsion ni ouverture piéton, dont l'effet dépend de l'état de la motorisation. Un ouvrant déjà dans l'état demandé est laissé tel quel, sans échec (par exemple « Fermer le garage » chaque soir à 22 h).

Les portes de garage et portails ne sont **jamais exposés à la commande vocale** : le pont Matter n'exige aucun code, et une ouverture à la voix ouvrirait la maison à quiconque se fait entendre de l'enceinte. Le tableau de bord complète la télécommande et les sécurités de la motorisation (cellules, détection d'obstacle), il ne les remplace pas.

### Climatiseurs Daikin (module Faikin)

Le module [Faikin](https://github.com/paulmhh/ESP32-Faikin) (ESP32) se branche sur le connecteur S21 (ou X50A) de l'unité intérieure Daikin et la pilote en MQTT, sans passer par le cloud Daikin.

1. **Module** : sur sa page web (`http://<nom>.local`), saisir le broker MQTT du tableau de bord (hôte, identifiants) et noter son nom d'hôte (ex. `ClimSalon`). Laisser le réglage `prefixapp` désactivé (réglage d'usine) : les topics sont alors `command/<nom>`, `state/<nom>`, `state/<nom>/status`, `Faikin/<nom>` et `error/<nom>/control`.
2. **Ajout** : Pièces et équipements › Équipement, type « Climatiseur (Faikin) », saisir le nom du module puis « Remplir les topics ». Plage et pas de la consigne (0,5 °C avec le connecteur S21, 1 °C avec X50A), délai de confirmation et historique des températures sont réglables.
3. **Commandes** : autoriser l'envoi de commandes (Configuration › Sécurité), puis page **Climatisation** (rubrique Pilotage). Chaque réglage est publié en JSON sur `command/<nom>` (par exemple `{"power":true,"mode":"C","temp":24}`), suivi d'une demande d'état sur `command/<nom>/status` : la commande est confirmée quand l'état complet rapporté correspond, refusée si le module publie une erreur (fonction absente de l'unité), en échec au-delà du délai. Seules les options rapportées par l'unité sont proposées.
4. **Historique** : température de la pièce et extérieure, consigne (climatiseur en marche) et fréquence du compresseur, enregistrées au plus une fois par minute d'après le relevé périodique `Faikin/<nom>` ; bouton « Courbes » de chaque climatiseur.
5. **Scénarios** : action « Climatisation » (marche, mode, consigne, ventilation…), soumise à l'arrêt d'urgence et à l'autorisation des commandes ; par exemple, passer en froid à 25 °C quand la pièce dépasse 28 °C l'après-midi.

Les climatiseurs ne sont pas exposés à la commande vocale.

---

## Caméras RTSP

- L'URL RTSP n'est **jamais** transmise au navigateur. Les identifiants éventuels (`rtsp://user:pass@...` ou champs dédiés) sont extraits, chiffrés en base et transmis uniquement à MediaMTX.
- Destinations validées : schéma `rtsp`/`rtsps`, résolution DNS, adresse dans `ALLOWED_NETWORKS` ; boucle locale, link-local (dont `169.254.169.254`) et multicast toujours refusés.
- Flux **à la demande** par défaut (démarré à l'ouverture, arrêté 20 s après le dernier lecteur) ; option « flux permanent ».
- **Sous-flux** : utilisé dans la grille (charge réduite). Le bouton plein écran d'un lecteur passe toujours au flux principal (y compris en kiosque et sur la page babyphone) : le sous-flux reste affiché, son compris, jusqu'à la première image du flux principal, puis revient de la même façon à la sortie du plein écran. Le délai dépend de l'intervalle entre images clés de la caméra (4 s pour la caméra installée). La définition lue est indiquée en haut à droite (« 480p », « 2160p »).

### Codec H.265 de la caméra installée

La caméra `192.168.1.196` diffuse en **H.265** (4K 20 i/s sur `stream1`, 640×480 sur `stream2`) avec audio G.711. Le H.265 n'est pas lisible par tous les navigateurs :

| Navigateur | H.265 |
|---|---|
| Safari (macOS / iOS) | oui |
| Chrome / Edge | seulement avec décodage matériel H.265 (selon GPU et système) |
| Firefox | non |

Le lecteur tente WebRTC puis HLS. Si aucun ne peut décoder le codec, il l'indique clairement. Il suffit alors d'activer **Transcodage H.264** (720p ou 1080p) dans Configuration › Caméras : MediaMTX lance FFmpeg **uniquement pendant la lecture**. Coût : environ un cœur CPU par flux 4K décodé. Le sous-flux est transcodé à sa résolution d'origine (léger).

### WebRTC en Docker

WebRTC a besoin que le navigateur joigne MediaMTX directement en UDP : définissez `WEBRTC_PUBLIC_HOST` avec l'IP LAN de la machine Docker et ouvrez le port `8189` en UDP. Il n'est pas publié en TCP : sous Windows, Hyper-V réserve au démarrage des plages de ports TCP (8189 compris), et une publication TCP refusée empêche Docker Desktop de publier le moindre port de MediaMTX. Si WebRTC échoue, le lecteur bascule automatiquement sur HLS (latence de 1 à 3 s). Par l'[accès à distance Tailscale](#accès-à-distance-avec-tailscale-optionnel) (adresse en `.ts.net`), le média WebRTC ne passe pas : le lecteur commence directement par HLS, sauf pour une caméra réglée sur WebRTC.

### Détection de mouvement et scénarios caméra

Deux sources de détection, au choix pour chaque caméra :

- **Événements ONVIF** : la détection de la caméra elle-même (zones et sensibilité réglées dans son application), mouvement et personne ; le tableau de bord s'abonne à ses événements.
- **Analyse de l'image**, pour les caméras sans ONVIF : le backend lit le flux relayé par MediaMTX avec un FFmpeg minimal intégré à son image, à 2 images par seconde réduites à 640 pixels de large, et les compare à un modèle de l'arrière-plan qui s'adapte lentement. Mouvement uniquement, sans détection de personne. Les variations d'exposition et les bascules jour/nuit sont compensées, les zones isolées (pluie, neige, bruit du capteur) ignorées. La détection commence après 2 images consécutives en mouvement et se termine après 10 s de calme. Le flux secondaire est analysé s'il existe (bien moins coûteux à décoder qu'un flux 4K), et la source d'origine plutôt que le flux transcodé ; ce flux reste ouvert en permanence. La dernière image analysée sert de photo aux notifications et à la chronologie.

1. **Configuration › Caméras › Modifier** :
   - ONVIF : activer « Écouter les événements ONVIF de la caméra » et indiquer le port ONVIF (80 pour la caméra installée ; souvent 2020 sur Tapo, 8000 sur Reolink). Les identifiants du flux RTSP sont réutilisés (jeton WS-Security ; Digest ou Basic pour la photo) ;
   - sans ONVIF : activer « Détecter les mouvements par analyse de l'image » et régler la sensibilité (1 à 100, 50 par défaut ; à baisser en cas d'alertes dues au feuillage, aux ombres ou à la pluie). Les deux sources sont exclusives.
2. **Tester** affiche les détections ONVIF annoncées (mouvement, personne) et la taille d'une photo obtenue. Pour l'analyse de l'image, l'indicateur « Mouvement » de la page Caméras et la chronologie permettent d'ajuster la sensibilité.
3. **Scénarios** : déclencheur « Événement caméra ». Exemples :
   - *Mouvement la nuit* : événement « Mouvement détecté », condition plage horaire 23:00–07:00, notification « Mouvement : {camera} » avec la photo de la caméra du déclencheur, puis « Enregistrer la caméra » 60 s ;
   - *Caméra hors ligne* : événement « Caméra hors ligne », notification ;
   - *Pas de mouvement depuis 2 h* : déclencheur horaire, condition « Aucun mouvement depuis 120 min ».

La caméra `192.168.1.196` (Vatilon H80) annonce le mouvement (`CellMotionDetector`) et la détection de personne (`HumanShapeDetect`) sur le port 80. Elle répond aux requêtes ONVIF et fournit sa photo **sans authentification** : à protéger par un mot de passe ONVIF dans son application si elle le permet, ou en isolant les caméras sur un réseau dédié.

Un scénario se déclenche au **début** de chaque détection ; l'intervalle minimal du scénario (5 min proposé) évite les rafales. L'état de détection est conservé en mémoire : une condition « aucun mouvement depuis N min » n'est évaluable qu'après N minutes d'écoute.

### Babyphone

Module de surveillance de la chambre d'un enfant par une caméra, **masqué par défaut** : tant qu'il est masqué, ni page, ni entrée de menu, ni bloc (vue d'ensemble, kiosque) n'apparaissent, pour aucun utilisateur, et le son n'est pas écouté. Il s'affiche ou se masque dans **Configuration › Babyphone** (interrupteur « Afficher le module Babyphone ») ; un administrateur peut aussi le masquer depuis la page du babyphone. Les réglages sont conservés quand il est masqué.

- **Page Babyphone** : image et son en direct (bouton « Son activé / coupé », volume, « Écran noir » pour une écoute seule la nuit), état de la chambre (« Calme » ou « Pleurs ou bruit depuis… »), niveau sonore en direct avec le seuil, température et humidité colorées selon leur plage, journal des dernières 24 h (pleurs, retour au calme et durée, mouvements, écarts de température, armement, enregistrements). Réglages propres à chaque appareil : écoute dès l'ouverture (le navigateur peut exiger un toucher avant le son), écran maintenu allumé (HTTPS), bip au début des pleurs.
- **Enregistrement manuel** : bouton « Enregistrer » sous l'image, pour 1, 5, 10 ou 30 minutes (durée mémorisée sur l'appareil), puis « Arrêter l'enregistrement » avec le temps restant. Ouvert à tout compte connecté, lecteurs compris (depuis la page Caméras, l'enregistrement reste réservé aux administrateurs). L'enregistrement doit être activé dans Configuration › Caméras. Le bloc **Vidéos de la chambre** liste les 10 dernières vidéos de la caméra (manuelles, sur pleurs, sur détection), à regarder ou télécharger sans quitter la page.
- **Détection des pleurs** : le backend lit la **seule piste audio** du flux relayé par MediaMTX (FFmpeg, `-allowed_media_types audio` : la vidéo n'est pas transmise), en mono 8 kHz, et mesure le niveau (dBFS) toutes les 250 ms. Un épisode commence quand le bruit dépasse le seuil pendant la durée choisie (3 s par défaut, courtes pauses de respiration comprises : une porte qui claque est ignorée) et se termine après une durée de calme (30 s par défaut). Le seuil se règle avec le niveau en direct affiché sous le curseur : un peu au-dessus du niveau de la chambre calme. Le flux secondaire est écouté s'il existe (moins coûteux à relayer) ; la caméra reste alors connectée en permanence.
- **Surveillance** : les alertes sont envoyées en permanence, sur une plage horaire (19:30–07:30 par défaut, peut passer minuit) ou après **armement manuel** depuis la page (tout compte connecté, lecteurs compris ; conservé au redémarrage). L'écoute et le journal restent actifs en dehors de la surveillance.
- **Alertes** : pleurs, mouvements signalés par la caméra (ONVIF ou analyse de l'image, en option), température ou humidité hors de la plage de la chambre (18–21 °C et 40–60 % par défaut, avec une marge de 0,3 avant le retour à la normale). Notifications par l'interface, Web Push et ntfy / Gotify / Telegram, avec une gravité choisie, une photo de la chambre (ONVIF, analyse de l'image ou image prise sur le flux) et un délai minimal entre deux notifications de même nature. **Enregistrement vidéo** facultatif à chaque épisode de pleurs pendant la surveillance (l'enregistrement doit être activé dans Configuration › Caméras).
- **Caméra Shelly** : si la caméra de la chambre est une Shelly Camera, renseigner son **préfixe MQTT** (« Topic prefix » de ses réglages MQTT, identifiant de l'appareil par défaut) dans Configuration › Babyphone, puis enregistrer. Le bloc « Caméra Shelly (MQTT) » lit alors ses réglages et les applique **directement à la caméra** (bouton « Appliquer à la caméra », indépendant de « Enregistrer ») : vision de nuit (automatique, jour forcé, nuit forcée), **LED infrarouges** en mode nuit (allumées ou éteintes : la caméra ne propose pas de réglage d'intensité), **seuil de luminosité** et **sensibilité de la bascule jour/nuit** (0 à 100, mode automatique), **sensibilité du mouvement** (faible, moyenne, élevée). La caméra doit être reliée au même broker avec « RPC over MQTT » (activé d'usine) ; les requêtes `Camera.GetConfig` / `Camera.SetConfig` partent sur `<préfixe>/rpc` et les réponses arrivent sur `smart-home-dashboard-rpc/rpc`, souscrit en permanence. La lecture est réservée aux administrateurs ; l'écriture exige en plus l'autorisation des commandes (Configuration › Sécurité) et chaque changement est journalisé. Le flux vidéo reste lu en RTSP, comme pour toute caméra.

La caméra doit transmettre du son : si elle n'annonce aucune piste audio, la page indique « Écoute interrompue : la caméra ne transmet pas de son ». Le son est lu par le navigateur en WebRTC (G.711 et Opus pris en charge) ; avec le transcodage H.264, il est converti en Opus. Un son AAC (cas de la caméra Shelly), que le WebRTC ne transporte pas, est converti d'office en Opus sans toucher à l'image : sans cela, le lecteur resterait muet. En HLS (repli quand WebRTC échoue), le son G.711 n'est pas transmis : l'image reste visible, la détection des pleurs (côté serveur) n'est pas affectée.

---

## Ports et pare-feu

| Port hôte | Protocole | Service | Exposition |
|---|---|---|---|
| `8080` (`HTTP_PORT`) | TCP | Interface, API, WebSocket, flux relayés | réseau local uniquement |
| `8189` (`WEBRTC_PORT`) | UDP | Transport média WebRTC | réseau local uniquement |
| `443` (`HTTPS_PORT`) | TCP | Interface en HTTPS (profil `https`, optionnel) | réseau local uniquement |
| `1883` (`MQTT_BROKER_PORT`) | TCP | Broker MQTT intégré (en écoute dans les modes « Interne » et « Mixte ») | réseau local uniquement |
| `5540` (`MATTER_PORT`) | UDP | Pont Matter (profil `matter`, optionnel, réseau hôte) | réseau local uniquement |
| `5353` | UDP | Découverte mDNS du pont Matter (profil `matter`) | réseau local uniquement |

PostgreSQL (5432), l'API MediaMTX (9997), RTSP interne (8554), WebRTC HTTP (8889), HLS (8888) et la relecture des enregistrements (9996) **ne sont pas publiés**. N'exposez ni le broker MQTT, ni les caméras, ni ces ports à Internet. Exemple avec `ufw` :

```bash
sudo ufw allow from 192.168.1.0/24 to any port 8080 proto tcp
sudo ufw allow from 192.168.1.0/24 to any port 8189 proto udp
sudo ufw allow from 192.168.1.0/24 to any port 1883 proto tcp   # broker intégré uniquement
```

Pour un accès hors du domicile, préférez l'[accès à distance par Tailscale](#accès-à-distance-avec-tailscale-optionnel) (ou un autre VPN, WireGuard sur la box…) à une ouverture de ports.

### HTTPS avec Caddy (optionnel)

Les navigateurs réservent certaines fonctions aux connexions HTTPS : **maintien de l'écran allumé** du kiosque, **installation de l'application** et **notifications Web Push**. Le service `caddy` (profil Compose `https`) les rend disponibles sur le réseau local, sans nom de domaine ni accès Internet : il émet ses certificats avec sa propre autorité de certification et les renouvelle automatiquement.

1. Dans `.env` : `COMPOSE_PROFILES=https` et `HTTPS_HOST=<IP LAN de la machine Docker>` (ou un nom local, avec d'autres noms éventuels dans `HTTPS_ALIASES`).
2. `docker compose up -d` puis ouvrir `https://<HTTPS_HOST>/` (avertissement de sécurité attendu à ce stade).
3. **Faire confiance à l'autorité locale sur chaque appareil** (indispensable pour l'application installable et les notifications : les navigateurs les refusent sur un certificat non approuvé). Télécharger **`http://<HTTPS_HOST>:<HTTP_PORT>/ca.crt`** (en HTTP, sans avertissement ; lien aussi dans Configuration › « Cet appareil »), ou `docker compose cp caddy:/data/caddy/pki/authorities/local/root.crt ./smart-home-dashboard-ca.crt`, puis l'installer :
   - **Android** : le fichier est enregistré dans Téléchargements (Android refuse de l'installer depuis le navigateur). Paramètres › Sécurité et confidentialité › Plus de paramètres de sécurité › Chiffrement et identifiants › Installer un certificat › **Certificat CA**, puis choisir `smart-home-dashboard-ca.crt` (le chemin varie selon le fabricant : chercher « certificat » dans les Paramètres). Chrome l'utilise aussitôt ; Firefox demande d'activer les certificats tiers.
   - **iPhone / iPad** : ouvrir le lien dans Safari, autoriser le téléchargement du profil, l'installer (Réglages › Général › VPN et gestion de l'appareil), puis activer la confiance totale dans Réglages › Général › Informations › Réglages des certificats.
   - **Windows** : double-clic › Installer le certificat › Ordinateur local › « Autorités de certification racines de confiance ».
   - **macOS** : Trousseau d'accès › Système, puis « Toujours approuver ».
   - **Firefox** (magasin propre) : Paramètres › Vie privée et sécurité › Certificats › Importer.

L'interface HTTP (`8080`) reste disponible, sans ces trois fonctions. Les cookies de session reçoivent l'attribut `Secure` automatiquement sur les connexions HTTPS. L'autorité est conservée dans le volume `caddy-data` : le supprimer impose d'approuver une nouvelle autorité sur chaque appareil. Seule cette autorité locale peut émettre les certificats : la clé privée ne quitte pas le volume.

### Application installable et notifications Web Push

Une fois le HTTPS en place et l'autorité approuvée sur l'appareil :

- **Installer** : Configuration › « Cet appareil » › « Installer l'application » (Chrome, Edge, Android), ou menu du navigateur › « Installer l'application ». Sur iPhone / iPad : bouton Partager › « Sur l'écran d'accueil ».
- **Recevoir les alertes** : Configuration › « Cet appareil » › « Recevoir les alertes sur cet appareil », puis accepter l'autorisation du navigateur. Chaque compte (administrateur ou lecteur) abonne ses propres appareils, les retrouve dans la liste « Mes appareils abonnés » et peut leur envoyer un test. Sur iPhone / iPad (iOS 16.4 ou plus récent), ouvrir d'abord l'application installée.
- **Réglages** (administrateurs) : Configuration › Notifications › « Notifications Web Push » : activation, gravité minimale, résolutions.

Le message est chiffré de bout en bout (RFC 8291) : le service du navigateur qui le relaie (Google, Mozilla, Apple, Microsoft) ne peut pas le lire. Le backend doit pouvoir joindre ce service sur Internet (HTTPS sortant). La clé d'identification du serveur (VAPID) est générée au premier usage et chiffrée en base ; un abonnement expiré ou révoqué par le navigateur est supprimé automatiquement. Les photos jointes aux notifications restent réservées à ntfy et Telegram.

### Accès à distance avec Tailscale (optionnel)

Pour consulter le tableau de bord hors du domicile sans ouvrir de port sur la box, le service `tailscale` (profil Compose `tailscale`) relie la machine à votre réseau privé [Tailscale](https://tailscale.com/) (tailnet). L'interface y est servie en **HTTPS avec un certificat reconnu par tous les navigateurs** : aucune autorité à installer, et l'application installable, les notifications Web Push et le maintien de l'écran allumé fonctionnent aussi par cette adresse. **L'accès local ne change pas** : HTTP `8080`, Caddy, MQTT, caméras et Matter restent sur le réseau local, et les appareils sans Tailscale continuent de les utiliser.

1. Créer un compte Tailscale (offre gratuite pour un usage personnel). Dans la console d'administration, page **DNS** : laisser **MagicDNS** activé et activer **HTTPS Certificates**.
2. Dans `.env` : ajouter `tailscale` à `COMPOSE_PROFILES` (`COMPOSE_PROFILES=tailscale`, ou `COMPOSE_PROFILES=https,tailscale` avec Caddy) et, au besoin, changer `TS_HOSTNAME` (`maison` par défaut). Ce nom figure dans les journaux publics des certificats : choisir un nom neutre.
3. `docker compose up -d`, puis `docker compose logs tailscale` : ouvrir le dernier lien `https://login.tailscale.com/a/…` affiché et se connecter dans les 10 minutes (passé ce délai, le conteneur redémarre et affiche un nouveau lien). Ou renseigner `TS_AUTHKEY` avant le démarrage (clé créée dans Settings › Keys). Dans la console, page **Machines** : menu de la machine › **Disable key expiry**, sinon il faut la reconnecter tous les 180 jours.
4. Sur le téléphone ou l'ordinateur : installer l'application Tailscale, se connecter au même compte, activer la connexion, puis ouvrir **`https://maison.<tailnet>.ts.net/`** (nom complet affiché dans la console, page Machines). Le premier chargement peut prendre quelques secondes, le temps d'obtenir le certificat.

À savoir :

- **Sécurité** : seuls les appareils de votre tailnet joignent cette adresse, et la connexion au tableau de bord reste exigée (double authentification comprise). Le trafic est chiffré de bout en bout (WireGuard) : Tailscale ne fait que mettre les appareils en relation. N'activez jamais **Funnel** pour cette machine : il ouvrirait l'interface à tout Internet.
- **Vidéo** : par cette adresse, le lecteur commence par HLS (latence de 1 à 3 s ; son G.711 seulement avec le transcodage) : le média WebRTC, en UDP vers l'IP locale de la machine, ne passe pas par Tailscale.
- **Autre adresse, autre site** pour le navigateur : la session, l'application installée, l'abonnement aux alertes et les réglages propres à l'appareil sont distincts de ceux de l'adresse locale, à refaire une fois depuis l'adresse `ts.net`.
- **Un seul VPN à la fois sur Android** : Tailscale y remplace un autre VPN actif (Proton VPN…). Sur la machine Docker, un VPN actif peut empêcher les connexions directes : Tailscale passe alors par ses relais, plus lents pour la vidéo.
- Les tentatives de connexion sont comptées par appareil du tailnet (adresse `100.x.y.z`), comme sur le réseau local.
- La machine garde son identité dans le volume `tailscale-state` : le supprimer impose de la reconnecter.

---

## Commande vocale (Alexa, Google Home, Apple Maison)

Le service optionnel `matter-bridge` (profil Compose `matter`, dossier [`matter-bridge/`](matter-bridge)) présente les équipements choisis comme appareils **Matter** sur le réseau local. Les enceintes et concentrateurs compatibles Matter (Echo, Google Nest, HomePod / Apple TV) les commandent **directement en local** : aucun port n'est ouvert vers Internet et aucun service cloud n'est à configurer pour le pont.

| Équipement du tableau de bord | Présenté comme | Exemple de phrase |
|---|---|---|
| Prise ou interrupteur | Prise (marche/arrêt) | « Alexa, allume Prise salon » |
| Volet avec position | Volet roulant (position) | « Alexa, mets Volet chambre à 50 % », « Alexa, ferme Volet chambre » |
| Volet sans position | Volet roulant (ouverture, fermeture) | « Alexa, ouvre Volet cuisine » |
| Capteur de température / d'humidité | Capteur de température, capteur d'humidité (« Humidité … ») | « Alexa, quelle est la température de Salon ? » |
| Mode de la maison (si activé) | Interrupteurs « Mode présent », « Mode absent », « Mode vacances » | « Alexa, allume Mode absent » |

- **Commandes** : relayées au backend, avec les mêmes protections que depuis l'interface (autorisation des commandes dans Configuration › Sécurité, anti-rebond, confirmation par retour d'état) et inscrites au journal avec l'origine `matter`. L'état affiché par l'assistant suit le retour réel du module ; une commande refusée est signalée en erreur par l'assistant.
- **Modes de la maison** : un changement de mode déclenche les scénarios associés (par exemple, une routine Alexa « Alexa, je pars » qui allume « Mode absent »). Éteindre le mode actif ramène au mode « Présent ».
- **Exposition** : seuls les équipements cochés dans Configuration › Commande vocale sont présentés ; les portes de garage et portails ne peuvent pas l'être ([pourquoi](#porte-de-garage-et-portail)). Le jeton du pont ne donne accès qu'aux routes `/api/bridge/*`, limitées à ces équipements ([référence de l'API](docs/api.md#pont-matter)). Un équipement renommé l'est aussi dans l'application de l'assistant, sans perdre sa pièce.

### Mise en place

1. **Prérequis** : machine Docker sous **Linux** (le pont utilise le réseau hôte ; sous Windows ou macOS, voir [plus bas](#sous-windows-ou-macos)), IPv6 actif sur l'interface réseau (cas par défaut), et enceintes sur le même réseau local (pas d'isolation des clients Wi-Fi). Côté assistant : un Echo compatible Matter, un concentrateur Google Nest ou un HomePod / une Apple TV.
2. Dans `.env` : `MATTER_BRIDGE_TOKEN=` suivi de la sortie de `openssl rand -hex 32`, et `COMPOSE_PROFILES=matter` (ou `https,matter`). `MATTER_BRIDGE_NAME` fixe le nom du pont dans les applications.
3. `docker compose up -d` : le backend redémarre pour lire le jeton, le pont démarre.
4. Pare-feu : `sudo ufw allow from 192.168.1.0/24 to any port 5540 proto udp` et `sudo ufw allow from 192.168.1.0/24 to any port 5353 proto udp`.
5. **Configuration › Commande vocale** : cocher les équipements (et les modes), enregistrer, puis scanner le QR code affiché (le code numérique peut aussi être saisi) :
   - **Alexa** : application Alexa › Appareils › « + » › Ajouter un appareil › Matter.
   - **Apple Maison** : « Ajouter un accessoire », puis « Ajouter quand même » à l'avertissement « accessoire non certifié ».
   - **Google Home** : le pont utilise les identifiants de test Matter (fabricant `0xFFF1`, produit `0x8000`). Google ne les accepte qu'après déclaration dans la [Google Home Developer Console](https://console.home.google.com/) : créer un projet, ajouter une intégration Matter avec ces deux identifiants, puis appairer depuis l'application Google Home avec le même compte.
6. **Plusieurs assistants** : une fois le pont associé, le QR code n'est plus affiché ; utiliser la fonction de partage Matter de l'application déjà associée (« Autres assistants », « Associer à une autre application »…), qui fournit un nouveau code.

Les associations sont conservées dans le volume `matter-data`. Pour tout réinitialiser : `docker compose stop matter-bridge && docker volume rm smart-home-dashboard_matter-data`, retirer le pont dans chaque application, puis `docker compose up -d`.

### Sous Windows ou macOS

Docker Desktop fait tourner les conteneurs dans une machine virtuelle : les annonces du pont n'atteignent pas le réseau local et les enceintes ne le trouvent pas. Le pont se lance alors directement sur la machine, avec [Node.js](https://nodejs.org/) 22 ou plus récent :

1. Dans `.env` : `MATTER_BRIDGE_TOKEN` renseigné comme ci-dessus, mais **sans** `matter` dans `COMPOSE_PROFILES` (un second pont démarrerait dans Docker), puis `docker compose up -d` pour que le backend lise le jeton.
2. Depuis le dossier du dépôt :
   ```powershell
   cd matter-bridge
   npm ci
   npm run start:local
   ```
   Le pont lit `.env` (jeton, nom, port) et rejoint le tableau de bord sur `http://127.0.0.1:<HTTP_PORT>`. Sous Windows, autoriser Node.js sur les **réseaux privés** quand le pare-feu le demande.
3. Sous Windows, IPv6 doit être actif sur la carte réseau (Matter ne fonctionne qu'en IPv6, l'adresse locale `fe80::` suffit) : `Get-NetAdapterBinding -ComponentID ms_tcpip6` l'indique ; pour le réactiver, dans un PowerShell administrateur : `Enable-NetAdapterBinding -Name "Wi-Fi" -ComponentID ms_tcpip6` (nom de la carte à adapter).
4. Appairer depuis Configuration › Commande vocale comme ci-dessus.

Les associations sont conservées dans `matter-bridge/.matter/` (le supprimer réinitialise le pont). Les commandes vocales ne fonctionnent que tant que le pont est lancé.

**Démarrage automatique sous Windows** : `npm run windows:install` (dossier `matter-bridge`, sans droits administrateur) installe une tâche planifiée qui lance le pont sans fenêtre à chaque ouverture de session. Le pont attend que le tableau de bord réponde (`docker compose up -d`) avant de se présenter aux assistants, et signale ses appareils hors ligne si le tableau de bord reste arrêté plus de 30 secondes. Journal : `matter-bridge/.matter/pont.log`. `npm run windows:restart` le relance après une mise à jour du code (il est recompilé à chaque démarrage), `npm run windows:uninstall` l'arrête et supprime la tâche.

---

## Suivi de position des téléphones

L'application Android **Localisation Maison** ([`android/`](android/)) envoie la position du téléphone au tableau de bord : latitude, longitude, altitude, vitesse, cap, précision, batterie et instant du relevé. Les positions s'affichent sur la page **Localisation** (carte OpenStreetMap, dernière position de chaque téléphone, trajet d'une journée).

1. Installer l'application : sur le téléphone, télécharger [`localisation-maison.apk`](https://github.com/kosni68/smart-home-dashboard/releases/latest/download/localisation-maison.apk) depuis les [Releases](https://github.com/kosni68/smart-home-dashboard/releases) du dépôt et l'ouvrir, ou la compiler soi-même : voir [android/README.md](android/README.md).
2. Dans **Configuration › Localisation**, ajouter le téléphone : un QR code de configuration s'affiche (une seule fois). Depuis le téléphone lui-même, le lien sous le QR code ouvre directement l'application.
3. Dans l'application : **Scanner le QR code**, confirmer l'adresse du tableau de bord, accorder la position « Toujours autoriser », les notifications et l'exemption d'optimisation de la batterie, puis activer **Suivi actif**.

**Hors du domicile**, le téléphone doit pouvoir joindre le tableau de bord : l'[accès à distance par Tailscale](#accès-à-distance-avec-tailscale-optionnel) (ou un autre VPN, WireGuard sur la box…) est préférable à l'ouverture d'un port (voir [Ports et pare-feu](#ports-et-pare-feu)). Android n'accepte qu'un VPN actif à la fois. Sans connexion, l'application garde les relevés (50 000 au plus) et les envoie au retour du réseau. Le QR code contient l'adresse utilisée par le navigateur qui l'affiche : l'ouvrir depuis l'adresse que le téléphone pourra joindre (IP locale, adresse `ts.net` de Tailscale, nom du VPN). En HTTPS avec l'autorité locale de Caddy, installer d'abord son certificat sur le téléphone ; l'adresse `ts.net` n'en demande aucun.

Chaque téléphone a son propre jeton (seul son condensat est conservé) : un jeton perdu se remplace par **Nouveau jeton**, qui refuse aussitôt l'ancien ; **Suivi actif** décoché dans le tableau de bord refuse les envois sans effacer l'historique. Les positions sont lisibles par tous les comptes connectés, jamais par l'invité du mode kiosque, et effacées après la durée réglée dans **Configuration › Rétention** (90 jours par défaut). Elles figurent dans les sauvegardes de la base (`backups/`).

La carte charge ses fonds depuis `tile.openstreetmap.org` (autorisé par la politique de sécurité du contenu de nginx) : le navigateur qui l'affiche a besoin d'Internet.

### Scénarios selon la position

Dans **Scénarios**, le déclencheur « Arrivée ou départ d'un téléphone (position GPS) » lance un scénario quand un téléphone suivi (ou n'importe lequel) **entre dans une zone** ou **la quitte**. La zone est un cercle de 50 m à 100 km autour de la maison (position de Configuration › Météo) ou d'un autre lieu choisi d'un clic sur la carte ; l'éditeur affiche la distance actuelle de chaque téléphone. La condition « Position d'un téléphone » filtre un scénario : tel téléphone dans la zone ou dehors, au moins un téléphone dans la zone, ou aucun. Dans les messages, `{phone}` est remplacé par le nom du téléphone.

Exemple : *ouvrir le portail en arrivant* : déclencheur « Téléphone de Léa arrive dans la zone », 300 m autour de la maison ; condition éventuelle (plage horaire, mode de la maison) ; action « Ouvrir » le portail, puis une notification « {phone} arrive : portail ouvert ».

- Le scénario part au premier relevé reçu dans la zone. En mode **Automatique** (par défaut), l'application connaît les zones des scénarios qui concernent son téléphone et adapte son rythme : un relevé toutes les 5 min loin de toute zone (Wi-Fi et réseau mobile), de plus en plus souvent à l'approche, jusqu'à toutes les 10 s au GPS à moins de 600 m de la limite (vitesse supposée d'au moins 108 km/h, incertitude du relevé déduite), et chaque minute dans une zone pour voir le départ. Les modes fixes restent au choix : toutes les 10 s (Précis), 1 min (Normal) ou 5 min (Économe). Pour ouvrir un portail avant d'y être, prévoir un rayon de quelques centaines de mètres.
- Protections contre les déclenchements intempestifs : un relevé dont l'incertitude dépasse le rayon ne fait pas entrer dans la zone ; on n'en sort qu'au-delà d'une marge (20 % du rayon, de 30 à 500 m) ; un passage n'est retenu qu'entre deux positions nettes espacées d'une heure au plus (téléphone éteint loin de chez soi puis rallumé à la maison : pas d'« arrivée ») et signalé moins de 5 minutes après le relevé (relevés envoyés en retard après une coupure du réseau : rien n'est déclenché). L'intervalle minimal du scénario (5 min proposé) évite deux exécutions rapprochées, par exemple deux téléphones arrivant dans la même voiture.
- La condition utilise la dernière position de chaque téléphone : plus vieille d'une heure, elle n'est pas évaluable (exécution notée « conditions non remplies », avec la raison) ; les téléphones au suivi désactivé sont ignorés.
- **Sécurité** : le téléphone, ou son jeton, suffit à déclencher le scénario. En cas de perte ou de vol, décocher **Suivi actif** (ou **Nouveau jeton**) dans Configuration › Localisation. L'arrêt d'urgence bloque aussi ces commandes. Le journal des exécutions ne contient ni coordonnées ni distance, seulement le téléphone et le sens du passage.

---

## Exploitation : commandes courantes

```bash
docker compose build                      # construire les images
docker compose up -d                      # démarrer
docker compose down                       # arrêter (les données sont conservées)
docker compose ps                         # état et healthchecks
docker compose logs -f backend            # journaux (JSON structurés)
docker compose logs -f mediamtx frontend
docker compose run --rm backend migrate   # appliquer les migrations (aussi fait à chaque démarrage)
docker compose restart backend
```

Points de santé : `GET /health` (processus vivant) et `GET /ready` (base de données joignable) sur le backend ; `GET /healthz` sur le frontend. Ils ne renvoient aucune information sensible.

---

## Sauvegarde, restauration, mise à jour

### Sauvegarde automatique

Le service `backup`, lancé avec les autres par `docker compose up -d`, fait tout seul :

- **la base**, chaque jour à `BACKUP_TIME` (`03:30` par défaut, heure de `TZ`), dans `BACKUP_DIR` (`./backups` par défaut), au même format et avec la même rotation que les scripts ci-dessous. Si la machine était éteinte ou Docker arrêté à l'heure prévue, la sauvegarde manquée est faite dès que le service tourne de nouveau (il vérifie toutes les 5 minutes). Une sauvegarde faite à la main dans le même dossier compte aussi ;
- **les vidéos des favoris**, copiées dans `BACKUP_DIR/videos` dans les 5 minutes qui suivent leur mise en favori. Une vidéo retirée des favoris passe dans `BACKUP_DIR/videos-retirees` et y reste `BACKUP_KEEP` jours, le temps que les sauvegardes de la base qui la citent soient remplacées. `BACKUP_VIDEOS=false` coupe cette copie (une vidéo 4K de quelques minutes pèse plusieurs centaines de Mo).

Commandes utiles :

```bash
docker compose logs backup                                            # sauvegardes faites, erreurs
docker compose exec backup sh /usr/local/bin/sauvegarde-auto.sh maintenant   # sauvegarder tout de suite
```

`docker compose ps` affiche le service `unhealthy` si la sauvegarde du jour manque encore une heure après l'échéance (base injoignable, dossier plein ou inaccessible).

Placez de préférence `BACKUP_DIR` sur un autre disque ou un partage réseau : une sauvegarde sur le disque des données ne protège pas d'une panne de ce disque. Sous Windows, écrivez le chemin avec des barres obliques (`BACKUP_DIR=D:/Sauvegardes/smart-home`). Sous Linux, les fichiers appartiennent à root, sauf avec `BACKUP_USER=1000:1000` (`id -u`:`id -g`, le dossier doit alors exister et vous appartenir).

### Sauvegarde et restauration à la main

| Action | Linux / macOS | Windows (PowerShell) |
|---|---|---|
| Sauvegarder | `./deploy/scripts/backup.sh` | `.\deploy\scripts\backup.ps1` |
| Restaurer | `./deploy/scripts/restore.sh backups/<fichier>.dump` | `.\deploy\scripts\restore.ps1 -File backups\<fichier>.dump` |
| Mettre à jour | `./deploy/scripts/update.sh` | `git pull` puis `docker compose up -d --build` |

- Les sauvegardes (format `pg_dump` personnalisé) vont dans `backups/`, ignoré par Git. Elles contiennent l'historique domestique : conservez-les en lieu sûr.
- **Rotation** : après chaque sauvegarde réussie, seules les **14 plus récentes** sont conservées. Réglable par le second argument (`./deploy/scripts/backup.sh backups 30`), `-Keep 30` sous Windows, ou la variable `BACKUP_KEEP` ; `0` conserve tout. Seuls les fichiers `smarthome-AAAA-MM-JJ_HHMMSS.dump` (créés par les scripts et par le service `backup`) sont supprimés : renommez une sauvegarde pour la garder indéfiniment. Une sauvegarde interrompue n'est jamais conservée ni comptée.
- La **restauration** arrête le backend et le service `backup`, remplace la base, puis remet dans le volume les vidéos des dossiers `videos` et `videos-retirees` situés à côté du fichier restauré ; le backend efface ensuite celles que la base restaurée ne connaît pas. `-Yes` (Windows) passe la confirmation.
- Une restauration nécessite la **même `APP_SECRET_KEY`** pour relire les secrets chiffrés (mots de passe MQTT/RTSP saisis dans l'interface). Conservez cette clé avec vos sauvegardes, séparément.
- La mise à jour sauvegarde d'abord, reconstruit les images et redémarre. Le volume `postgres-data` est conservé et les migrations s'appliquent automatiquement.
- Les vidéos enregistrées sont dans le volume `recordings` (supprimées automatiquement après la durée de conservation réglée) et ne sont pas sauvegardées. Les copies des vidéos des favoris, conservées sans limite de durée, sont dans le volume `saved-videos`, copié par le service `backup`. Une base restaurée sans ces copies refait celles dont la passerelle a encore la vidéo.

### Export et import de la configuration

**Configuration › Sauvegarde** (administrateurs) exporte la configuration dans un fichier JSON, sans l'historique : paramètres, pièces, équipements et topics MQTT, caméras, règles d'alerte, scénarios, plans de la maison (images comprises) et capteurs écartés de la découverte. Pratique pour garder une copie de ses réglages, revenir en arrière après une modification ou passer sur une nouvelle installation (la base complète reste l'affaire des scripts ci-dessus).

- **Mots de passe** : non inclus par défaut. Sur demande, le mot de passe MQTT, le jeton des notifications push et les identifiants des caméras saisis dans l'interface sont ajoutés, chiffrés par une phrase de passe (10 caractères au moins) qui n'est enregistrée nulle part : elle est demandée à l'import, et sans elle le reste du fichier s'importe quand même. Contrairement aux sauvegardes de la base, le fichier ne dépend pas de `APP_SECRET_KEY`. Les valeurs de `.env` ne sont jamais exportées.
- **Import** : choix du fichier, puis du mode et des sections ; un aperçu détaille ce qui sera ajouté, mis à jour ou supprimé avant toute modification. *Remplacer* rend chaque section importée identique au fichier (les éléments absents sont supprimés ; un équipement supprimé perd son historique) ; *Fusionner* ajoute et met à jour sans rien supprimer. Les sections non cochées ne changent pas.
- Les identifiants sont conservés : réimporter un fichier sur la même installation met à jour les équipements existants sans toucher à leur historique, et les scénarios, plans, rôles énergie ou équipements exposés à la commande vocale gardent leurs liens.
- Le fichier est vérifié en entier (mêmes règles que depuis l'interface, réseaux autorisés compris) puis appliqué d'un bloc : en cas d'erreur, rien n'est modifié. Les liens vers un élément absent sont retirés et signalés ; un scénario devenu invalide est importé désactivé.
- Jamais exportés : comptes, sessions et double authentification, historique, mode de la maison, abonnements Web Push. Fichier de 32 Mo au plus à l'import.
- Format détaillé : [référence de l'API](docs/api.md#export-et-import-de-la-configuration).

---

## Tests et qualité

```bash
# Backend (nécessite une base PostgreSQL de test pour les tests d'intégration)
cd backend
cargo fmt --check
cargo clippy --all-targets -- -D warnings
DATABASE_URL=postgres://postgres:test@localhost:5432/postgres cargo test

# Frontend
cd frontend
npm ci
npm run typecheck && npm run lint && npm test && npm run build

# Pont Matter
cd matter-bridge
npm ci
npm run typecheck && npm test && npm run build

# Bout en bout (Playwright, stack Docker isolée sur 127.0.0.1:18080)
cd e2e
npm ci
npm run stack:up && npm test   # puis npm run stack:down

# Application Android (JDK 17+, SDK Android)
cd android
./gradlew :core:test :app:lintDebug :app:assembleDebug
```

- **Backend** : 298 tests unitaires (décodage des payloads, arbre et historique de l'explorateur MQTT, validation, horodatages, fraîcheur, topics, backoff, crypto, SSRF, sessions, règles d'alerte, scénarios et branches « Si / Sinon », volets, portes de garage et portails, météo, pollens, journal des allergies, énergie, notifications push, événements et authentification ONVIF, analyse d'image du mouvement sur images de synthèse, jeton et filtrage du pont Matter, lecture et contrôle d'un fichier de configuration importé, chiffrement par phrase de passe, crochet et délais du pré-enregistrement, début de la relecture d'un enregistrement, morceaux à effacer et cache des vidéos relues) et 50 tests d'intégration sur PostgreSQL (routes HTTP, explorateur MQTT (mises à jour incrémentales, écoute de `#`, publication soumise à l'autorisation des commandes), authentification, permissions, CSRF, persistance, erreurs SQL, reconnexion MQTT, pipeline MQTT → historique, commandes confirmées et groupées, branches de scénario suivies selon l'état au moment de l'exécution, impulsions d'une porte de garage selon l'état rapporté, arrêt d'urgence, amorçage, journal des allergies, routes du pont Matter limitées aux équipements exposés, export puis import de la configuration avec aperçu, secrets, historique conservé et conflits de fusion, crochet du pré-enregistrement ne gardant que les morceaux d'un enregistrement). **Aucun test ne contacte d'équipement réel** : les commandes passent par un double de test.
- **Frontend** : 204 tests (états de chargement/erreur/vide, explorateur MQTT (arbre, recherche, comparaison, graphique, publication), cartes capteurs, fraîcheur, graphiques, formes de courbe et vue tableau, formulaires et validations, droits d'accès, mises à jour WebSocket, navigation responsive, éditeur visuel des scénarios (graphe, branches, erreurs par étape, parcours de la dernière exécution), scénarios caméra, pilotage des volets, de la porte de garage et du portail, niveaux de pollens et journal des allergies, appairage et exposition de la commande vocale, export et import de la configuration, réglage du pré-enregistrement, relecture et suppression des enregistrements).
- **Pont Matter** : 17 tests (traduction des équipements en appareils Matter, appareils hors ligne, conversions de position et de mesures, commandes de volet, configuration, refus du jeton par le tableau de bord).
- **Bout en bout** : 9 tests [Playwright](e2e/) contre la vraie stack Docker (nginx, backend, PostgreSQL, MediaMTX) démarrée avec la configuration initiale : connexion, mot de passe refusé, retour à la page demandée, déconnexion et fin de session, affichage de chaque rubrique du menu sans erreur JavaScript, mode kiosque, pièces de la configuration initiale, création, renommage et suppression d'une pièce, état de l'API, de la base et du broker sur la page Santé.
- **Application Android** : tests de la logique sans Android (lecture du lien de configuration, format des envois, suites données aux réponses du tableau de bord, espacement des reprises), lint Android ; CI dédiée ([`.github/workflows/android.yml`](.github/workflows/android.yml)), lancée seulement quand `android/` change, avec l'APK de débogage en artefact ; publication de l'APK signé dans les Releases sur étiquette `localisation-vX.Y.Z` ([`.github/workflows/android-release.yml`](.github/workflows/android-release.yml), voir [android/README.md](android/README.md#publier-une-version)).
- **CI** (GitHub Actions, [`.github/workflows/ci.yml`](.github/workflows/ci.yml)) : formatage, Clippy, tests Rust avec PostgreSQL, vérification TypeScript, lint, tests et build frontend, vérification, tests et build du pont Matter, validation de `compose.yaml`, construction des images Docker, puis tests de bout en bout sur ces images (rapport, traces et journaux des conteneurs joints en cas d'échec).

Développement sans Rust installé, voir [docs/developpement.md](docs/developpement.md).

---

## Sécurité

- **Secrets** : uniquement dans `.env` (non versionné) ou chiffrés en base (ChaCha20-Poly1305, clé dérivée de `APP_SECRET_KEY`). Jamais renvoyés au navigateur, jamais journalisés (`Debug` masqué dans le code, valeurs sensibles masquées dans l'explorateur MQTT).
- **Authentification** : mots de passe Argon2id ; jeton de session de 256 bits dans un cookie `HttpOnly; SameSite=Strict`, dont seul le condensat est stocké (révocation à la déconnexion, au changement de mot de passe, à la désactivation d'un compte) ; 5 échecs en 15 min bloquent la paire IP + identifiant (codes de double authentification compris) ; aucun compte par défaut codé en dur.
- **Double authentification** (Configuration › Mon compte) : code TOTP standard (RFC 6238) ; le secret est chiffré en base, un code accepté ne peut pas être rejoué, les 10 codes de secours ne sont stockés que sous forme de condensat. Téléphone perdu : se connecter avec un code de secours, ou demander à un autre administrateur de réinitialiser la double authentification (Configuration › Utilisateurs).
- **Autorisations** : lecture pour `viewer`, configuration et commandes pour `admin`. Le mode kiosque (lecture sans connexion) est désactivé par défaut. Les commandes physiques sont **désactivées par défaut** (Configuration › Sécurité).
- **Web** : CSP stricte, `X-Frame-Options: DENY`, `nosniff`, contrôle de l'en-tête `Origin` sur les requêtes modifiantes et le WebSocket, corps limités à 64 Ko (5 Mo pour l'envoi des images de plan, reconnues par leur signature : PNG, JPEG, WebP ; 32 Mo pour l'import d'une configuration, réservé aux administrateurs), délai de 30 s par requête, CORS fermé par défaut.
- **Réseau** : PostgreSQL sur un réseau Docker interne isolé, ports publiés limités, aucun conteneur privilégié, images non-root (distroless pour le backend, nginx non privilégié) ; Caddy, s'il est activé, sans aucune capacité Linux hormis l'écoute sur le port 443 ; Tailscale, s'il est activé, en espace utilisateur, sans aucune capacité Linux ni port publié, joignable des seuls appareils du tailnet. nginx ne fait confiance à l'adresse client transmise par un proxy que sur ses ports internes réservés à Caddy et à Tailscale (non publiés).
- **Pont Matter** (optionnel) : seul service en réseau hôte, sans aucune capacité Linux, utilisateur non-root. Son jeton (comparé en temps constant) n'ouvre que les routes `/api/bridge/*` : lecture et commande des seuls équipements cochés, mode de la maison si son exposition est activée ; une session de l'interface ne permet pas d'y accéder, et le jeton ne permet aucune autre route. Le pont reste local : rien n'est exposé à Internet. Toute personne qui peut appairer le pont (QR code affiché aux administrateurs tant qu'aucun assistant n'est associé) peut commander les équipements exposés.

- **Broker MQTT intégré** (optionnel) : utilisateur non-root, sans aucune capacité Linux ; connexions anonymes refusées, comptes définis uniquement dans `.env` et stockés dans le conteneur sous forme d'empreintes. Le trafic MQTT n'est pas chiffré (comme avec la plupart des modules domotiques) : ne publiez le port `1883` que sur le réseau local.

### Rotation des identifiants

| Secret | Procédure |
|---|---|
| Mot de passe MQTT | Changer sur le broker, puis le saisir dans Configuration › MQTT (reconnexion immédiate) ou modifier `MQTT_PASSWORD` et `docker compose up -d backend`. Broker intégré : Configuration › MQTT › « Broker intégré », ressaisir le compte avec le nouveau mot de passe, puis le saisir dans les modules. |
| Comptes de l'interface | Configuration › Utilisateurs / Mon compte (les autres sessions sont révoquées). |
| `MEDIAMTX_API_PASSWORD` | Modifier `.env` puis `docker compose up -d mediamtx backend`. |
| `POSTGRES_PASSWORD` | `docker compose exec postgres psql -U smarthome -c "ALTER USER smarthome PASSWORD '...'"`, puis modifier `.env` et `docker compose up -d backend`. |
| `APP_SECRET_KEY` | Les secrets chiffrés deviennent illisibles : ressaisir ensuite les mots de passe MQTT/RTSP enregistrés dans l'interface. Une nouvelle clé Web Push est générée : réactiver les notifications sur chaque appareil. Les secrets de double authentification deviennent illisibles : se connecter avec un code de secours, puis désactiver et réactiver la double authentification. Les sessions ne sont pas affectées. |
| Identifiants RTSP | Configuration › Caméras › Modifier (ou « Supprimer les identifiants enregistrés »). |
| `MATTER_BRIDGE_TOKEN` | Modifier `.env` puis `docker compose up -d backend matter-bridge` (les associations aux assistants sont conservées). |

---

## Problèmes courants

| Symptôme | Cause probable / solution |
|---|---|
| MQTT « Non configuré : mot de passe manquant » | Définir `MQTT_PASSWORD` dans `.env` (puis `docker compose up -d backend`) ou le saisir dans Configuration › MQTT. |
| MQTT « Identifiants refusés » | Vérifier utilisateur/mot de passe ; nouvel essai automatique toutes les 5 min, ou immédiat après modification. |
| MQTT « erreur réseau » | Tester depuis l'hôte : `nc -zv 192.168.1.171 1883` ; vérifier `ALLOWED_NETWORKS` et le pare-feu. Le bouton « Tester la connexion » donne le message exact. |
| Broker intégré : « erreur réseau » vers `mosquitto:1883` | Service arrêté ou en erreur : `docker compose ps mosquitto` et `docker compose logs mosquitto` (le broker démarre dans les 2 s qui suivent l'enregistrement du mode). |
| Mode mixte : « Pont vers le broker externe : déconnecté » | Hôte, port ou identifiants du broker existant : « Tester la connexion » donne le message exact ; détail dans `docker compose logs mosquitto`. |
| Capteur « Aucune donnée reçue » alors que MQTT est connecté | Ouvrir l'explorateur MQTT : si les messages arrivent sur un autre topic, ajuster la liaison ; s'ils sont « ignorés », configurer un décodage `json` explicite. |
| Capteur « Hors ligne (présumé) » à tort | Augmenter les délais de fraîcheur de la liaison (capteurs sur batterie). |
| Caméra : « codec H265 non décodable » | Activer le transcodage H.264 de la caméra, ou utiliser Safari / un navigateur avec décodage matériel H.265. |
| Caméra : connexion WebRTC sans image, puis bascule HLS | `WEBRTC_PUBLIC_HOST` absent ou erroné, port 8189/UDP bloqué par le pare-feu. |
| Caméra injoignable | Vérifier depuis l'hôte : `ffprobe -rtsp_transport tcp rtsp://192.168.1.196:554/stream2`. |
| `port is already allocated` au démarrage | Changer `HTTP_PORT` (ou `WEBRTC_PORT`, `HTTPS_PORT`) dans `.env`. |
| Windows : `ports are not available` … `forbidden by its access permissions` | Port TCP réservé par Hyper-V (`netsh interface ipv4 show excludedportrange protocol=tcp`). Changer le port dans `.env`, ou, si `netsh int ipv4 show dynamicport tcp` commence à 1024, rétablir la plage par défaut dans un terminal administrateur : `netsh int ipv4 set dynamic tcp start=49152 num=16384`, puis redémarrer Windows. |
| HTTPS : `/ca.crt` ne se télécharge pas sur le téléphone | Utiliser l'adresse HTTP `http://<IP>:<HTTP_PORT>/ca.crt` (pas d'avertissement). Sur Android, « Impossible d'installer les certificats CA » est normal à l'ouverture : installer le fichier téléchargé depuis les Paramètres (voir [HTTPS avec Caddy](#https-avec-caddy-optionnel)). |
| HTTPS : « Votre connexion n'est pas privée » | L'autorité locale n'est pas approuvée sur cet appareil (voir [HTTPS avec Caddy](#https-avec-caddy-optionnel)) ou l'adresse utilisée ne figure pas dans `HTTPS_HOST` / `HTTPS_ALIASES`. |
| Kiosque : l'écran se met en veille | Le maintien de l'écran allumé exige le HTTPS : ouvrir le kiosque par son adresse `https://`. |
| Tailscale : l'adresse `https://<nom>.<tailnet>.ts.net` ne répond pas | Application Tailscale active sur l'appareil, connectée au même compte ; `docker compose ps tailscale` (`unhealthy` : machine non connectée, lien de connexion dans `docker compose logs tailscale`) ; **HTTPS Certificates** activé dans la console (page DNS). |
| Tailscale : le lien de connexion change sans cesse | Le conteneur redémarre si la connexion n'est pas faite dans les 10 minutes : ouvrir le **dernier** lien de `docker compose logs tailscale`, ou renseigner `TS_AUTHKEY` puis `docker compose up -d tailscale`. |
| Tailscale : la machine s'appelle `maison-1` | Une ancienne inscription porte encore le nom (volume `tailscale-state` supprimé, par exemple) : supprimer l'ancienne machine dans la console, puis renommer la nouvelle (menu › Edit machine name). |
| Aucune animation (valeurs, météo, ciel du kiosque) | Le système demande moins d'animations : sous Windows, « Afficher les animations dans Windows » décoché (Paramètres › Options d'ergonomie › Affichage sous Windows 10, « Effets d'animation » dans Accessibilité › Effets visuels sous Windows 11), que Chrome et Edge appliquent aux pages ; sur téléphone, « Réduire les animations ». Choisir Configuration › Thème › Animations › « Toujours » sur l'appareil concerné. |
| Kiosque lent sur une tablette ancienne | Configuration › Thème › Animations › « Réduites », ou couper « Ciel animé en fond » dans les réglages du kiosque. |
| Connexion impossible, « aucun compte » | Définir `ADMIN_INITIAL_PASSWORD` (12 caractères min.) puis redémarrer le backend. |
| Météo « en attente » | Vérifier l'accès Internet sortant du conteneur backend et la localisation (page Santé). |
| Commande vocale : « Pont arrêté » ou « Jamais connecté » | `docker compose logs matter-bridge` (sous Windows : `matter-bridge/.matter/pont.log` ou la console de `npm run start:local`) : « jeton refusé » si `MATTER_BRIDGE_TOKEN` diffère de celui du backend, tableau de bord injoignable depuis l'hôte (`HTTP_BIND` sur une adresse précise : renseigner `MATTER_BACKEND_URL`). |
| Commande vocale : l'assistant ne trouve pas le pont | Pare-feu (5540/udp, 5353/udp), pont dans Docker Desktop (le lancer hors Docker : [Sous Windows ou macOS](#sous-windows-ou-macos)), enceinte sur un autre réseau ou isolation des clients Wi-Fi, IPv6 désactivé sur la machine. |
| Commande vocale : « l'appareil ne répond pas » | Commandes désactivées (Configuration › Sécurité), équipement désactivé ou retiré de la liste exposée, commande trop rapprochée de la précédente : le motif figure dans le journal du pont. |

---

## Limitations et fonctionnalités en attente de matériel

- **Payloads MQTT réels non vérifiés** : le mot de passe du broker n'était pas disponible lors de l'installation. La connexion, les abonnements et l'interprétation des trois topics restent à confirmer sur l'installation réelle, via l'explorateur MQTT.
- **Lecture H.265 dans le navigateur** : selon le navigateur ; transcodage H.264 disponible et vérifié (lecture WebRTC de bout en bout constatée avec le transcodage activé).
- **Volets roulants** : topics, payloads et retours d'état inconnus, donc rien n'est présumé. Les commandes ne sont considérées exécutées qu'après un retour d'état cohérent.
- **Porte de garage et portail** : matériel et câblage inconnus ; préréglages Shelly construits d'après la documentation (RPC `Switch.Set` avec `toggle_after`, état `input:0`), non vérifiés sur une vraie motorisation. Un contact sur la seule position « fermé » ne distingue pas un ouvrant entrouvert d'un ouvrant grand ouvert, ni une ouverture d'une fermeture en cours.
- **Interrogation des modules Shelly pendant la recherche** : requêtes et réponses RPC (`Shelly.GetDeviceInfo`, `MQTT.GetConfig`, `Shelly.GetStatus`) construites d'après la documentation Shelly, pas encore observées sur les volets de l'installation. Un module dont « RPC over MQTT » est désactivé ne répond pas : il n'est alors repéré que par ses autres messages.
- **Climatiseurs Faikin** : topics et messages construits d'après le code source et la documentation du projet ESP32-Faikin, non observés sur un module réel. Les fonctions disponibles et le pas de la consigne dépendent de l'unité et du connecteur (S21 ou X50A).
- **Détecteur de fumée Shelly Plus Smoke** : messages MQTT construits d'après la documentation Shelly (composant `smoke:0`, notifications `events/rpc`), non observés sur un vrai détecteur. Période de réveil de 24 h présumée tant que le détecteur ne l'a pas annoncée.
- **Réglages de la caméra Shelly du babyphone** : requêtes `Camera.GetConfig` / `Camera.SetConfig` et champs `night_vision` / `motion` construits d'après la documentation Shelly, pas encore observés sur la caméra installée. La documentation ne précise pas quels changements exigent un redémarrage : l'indication `restart_required` de la caméra est affichée telle quelle.
- **Fenêtre ouverte probable** : déduite de la seule température, sans contact d'ouverture. Un capteur sur pile (Shelly H&T) n'émettant qu'aux changements de valeur, l'ouverture est repérée avec quelques minutes de retard ; un capteur au soleil qui passe à l'ombre peut déclencher à tort (seuil réglable par capteur), et une fenêtre refermée sans que la pièce se réchauffe n'est reconnue qu'au bout d'une heure sans nouvelle baisse. Historique tenu en mémoire : il repart de zéro au redémarrage du backend. Non vérifiée sur l'installation réelle.
- **Photovoltaïque** : aucune source identifiée ; adaptateur MQTT opérationnel via les rôles d'énergie. Les API fabricants restent à développer selon le matériel choisi.
- **Notifications** : interface web, Web Push (HTTPS requis, sans photo) et push (ntfy, Gotify, Telegram) ; l'adaptateur e-mail est prévu mais non implémenté. Les services push publics (ntfy.sh, Telegram) reçoivent le texte des alertes : utilisez un serveur ntfy/Gotify local pour que rien ne quitte le domicile.
- **Enregistrement vidéo** : sans pré-enregistrement, la vidéo commence au déclenchement, après la connexion à la caméra ; avec, la caméra reste connectée en permanence (et le transcodage éventuel actif en continu), le début est précis à un morceau près (4 s), et la vérification finale attend la durée du pré-enregistrement + 20 s ; un morceau n'est conservé que si le backend répond à la passerelle (backend arrêté : tampon effacé au bout de 10 min, aucune vidéo gardée) ; même codec que le flux en direct (H.265 lisible selon le navigateur, sinon téléchargement ou transcodage H.264). Déclenchement par les scénarios (dont la détection de mouvement de la caméra).
- **Coût de l'électricité** : estimation TTC hors abonnement, répartition heures pleines / creuses à l'heure près ; Tempo non pris en charge.
- **Audio** : le G.711 de la caméra est transmis en WebRTC sans transcodage. En HLS, il n'est disponible qu'avec le transcodage (Opus). Un son AAC (caméra Shelly du babyphone), que le WebRTC ne transporte pas, est converti d'office en Opus par FFmpeg, l'image étant copiée sans réencodage : le flux démarre quelques secondes plus tard quand il était en veille, et les enregistrements gardent ce son en Opus.
- **Protection DNS rebinding** : les noms d'hôte sont résolus et vérifiés lors de l'enregistrement et des tests ; préférez des adresses IP pour les caméras.
- **Commande vocale** : le pont n'est pas certifié Matter (identifiants de test) : avertissement à l'ajout dans Apple Maison, déclaration préalable dans la console développeur pour Google Home. Les assistants ne gèrent pas tous chaque type d'appareil de la même façon (capteur d'humidité, volet sans position) : vérifier dans l'application après l'appairage. Pas de scénarios déclenchés directement à la voix : passer par un mode de la maison. Non vérifié avec une enceinte réelle à ce stade.
- **Interface en HTTP** sur le réseau local par défaut : HTTPS par le service Caddy optionnel (autorité de certification locale à approuver sur chaque appareil), ou par l'accès à distance Tailscale (appareils du tailnet seulement, vidéo en HLS).

---

## Structure du dépôt

```
backend/            Rust : API, MQTT, capteurs, caméras, équipements, alertes, scénarios, météo, énergie
  migrations/       Migrations SQL versionnées (SQLx)
  seed/             Configuration initiale (sans secret)
  src/              Modules (api/, mqtt/, sensors/, cameras/, devices/, storage/, ...)
  tests/            Tests d'intégration PostgreSQL
frontend/           React + TypeScript
  src/              pages/, features/, components/, hooks/, api/, types/, lib/, styles/
  tests/            Vitest + Testing Library
  nginx.conf        Serveur web + reverse proxy (API, WebSocket, flux vidéo authentifiés)
matter-bridge/      Pont Matter (Node.js + matter.js) : commande vocale locale, profil « matter »
android/            Application Android « Localisation Maison » (Kotlin, Compose) : envoi de la position du téléphone
e2e/                Tests de bout en bout (Playwright) contre la stack Docker
deploy/
  caddy/            Terminaison HTTPS optionnelle (autorité de certification locale)
  tailscale/        Accès à distance optionnel (relais HTTPS de Tailscale vers nginx)
  mediamtx/         Configuration de la passerelle vidéo
  mosquitto/        Broker MQTT intégré (configuration, supervision pilotée par le backend)
  backup/           Sauvegarde automatique (service backup)
  scripts/          Sauvegarde, restauration, mise à jour
docs/               Référence de l'API, guide de développement
compose.yaml        Services frontend, backend, postgres, backup, mediamtx, mosquitto (+ caddy, profil https ; tailscale, profil tailscale ; matter-bridge, profil matter)
.env.example        Modèle de configuration (valeurs fictives)
```
