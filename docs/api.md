# Référence de l'API

Base : `/api` (servie par le backend, relayée par nginx). Réponses JSON, dates ISO 8601 en UTC.

**Authentification** : cookie de session `shd_session` (`HttpOnly`, `SameSite=Strict`, `Secure` sur les connexions HTTPS) obtenu par `POST /api/auth/login`. Les requêtes modifiantes provenant d'un navigateur doivent avoir un en-tête `Origin` correspondant à l'hôte servi.

**Rôles** : 👁 lecteur (`viewer`, ou invité si le mode kiosque est activé) · 🔑 connecté · 🛠 administrateur.

**Erreurs** :

```json
{ "error": { "code": "validation_error", "message": "certaines valeurs sont invalides",
             "fields": [ { "field": "stream_url", "message": "schéma « http » non pris en charge" } ] } }
```

| Code HTTP | `code` | Signification |
|---|---|---|
| 400 | `bad_request` | Requête mal formée |
| 401 | `unauthorized` / `invalid_credentials` | Session absente ou identifiants refusés |
| 403 | `forbidden` | Rôle insuffisant, origine refusée, commandes désactivées |
| 404 | `not_found` | Ressource inconnue |
| 409 | `conflict` | Doublon, équipement non configuré, dernier administrateur |
| 422 | `validation_error` | Erreurs par champ (`fields`) |
| 429 | `too_many_requests` | Tentatives de connexion, anti-rebond des commandes |
| 503 | `unavailable` | Service externe indisponible |

## Santé (hors `/api`, sans authentification)

| Méthode | Chemin | Réponse |
|---|---|---|
| GET | `/health` | `{"status":"ok"}` : processus vivant |
| GET | `/ready` | `200 {"status":"ready"}` ou `503 {"status":"not_ready"}` selon la base de données |

## Authentification et comptes

| Méthode | Chemin | Rôle | Description |
|---|---|---|---|
| POST | `/auth/login` | — | `{username, password}` → cookie de session + `{user, anonymous_read, setup_required, version}` ; compte avec double authentification : pas de session, `{user: null, totp_challenge}` |
| POST | `/auth/login/totp` | — | `{challenge, code}` : code de l'application (6 chiffres, non rejouable) ou code de secours → cookie de session ; 422 si le code est refusé, 409 si le défi a expiré (5 min, 5 essais) ; les échecs comptent dans la limitation des connexions |
| GET | `/auth/totp` | 🔑 | `{enabled, recovery_codes_left}` |
| POST | `/auth/totp/setup` | 🔑 | `{password}` → `{secret, otpauth_uri, qr_svg}` : secret provisoire (SHA-1, 6 chiffres, 30 s) |
| POST | `/auth/totp/enable` | 🔑 | `{code}` → `{recovery_codes}` (10 codes, affichés une seule fois) ; révoque les autres sessions |
| POST | `/auth/totp/recovery-codes` | 🔑 | `{code}` (code de l'application) → nouveaux `recovery_codes` |
| POST | `/auth/totp/disable` | 🔑 | `{password, code}` (code de l'application ou de secours) |
| POST | `/auth/logout` | 🔑 | Révoque la session |
| GET | `/auth/me` | — | Utilisateur courant (ou `null`) |
| GET | `/auth/media` | 👁 | 204 si la session autorise la lecture des flux (utilisé par nginx) |
| POST | `/auth/password` | 🔑 | `{current_password, new_password}` ; révoque les autres sessions |
| GET / POST | `/users` | 🛠 | Liste (avec `totp_enabled`) / création `{username, password, role}` |
| PUT / DELETE | `/users/{id}` | 🛠 | `{role?, enabled?, password?}` / suppression |
| POST | `/users/{id}/revoke-sessions` | 🛠 | Révoque les sessions d'un compte |
| POST | `/users/{id}/reset-totp` | 🛠 | Désactive la double authentification d'un autre compte (téléphone perdu) et révoque ses sessions |

## Données

| Méthode | Chemin | Rôle | Description |
|---|---|---|---|
| GET | `/system/info` | — | Nom et version |
| GET | `/system/health` | 👁 | Diagnostic complet (base, MQTT, passerelle vidéo, persistance, capteurs, caméras, erreurs récentes) |
| GET | `/overview` | 👁 | Données de la vue d'ensemble (dont `house`, le mode de la maison) |
| GET / PUT | `/house` | 👁 / 🛠 | Mode de la maison `{mode, since, changed_by}` ; `mode` ∈ `home, away, vacation` ; `PUT {mode}` (sans effet si déjà actif) |
| GET | `/babyphone?hours=24` | 👁 | Babyphone : `{enabled, arm: {armed, since, changed_by}, monitoring_active, sound: {listening, level_db, noise, noise_since, last_noise_at, error}, temperature_zone, humidity_zone, journal}` ; `level_db` : niveau le plus fort de la dernière seconde (dBFS) ; zones ∈ `ok, low, high` ; `journal` : événements du babyphone des `hours` dernières heures (1 à 168), `details.kind` ∈ `sound, sound_end, motion, temperature, humidity` ; vide tant que le module est masqué |
| PUT | `/babyphone/armed` | 🔑 | `{armed}` : arme ou désarme la surveillance manuelle (tout compte connecté) ; 409 si le module est masqué |
| POST / DELETE | `/babyphone/record` | 🔑 | Enregistrement manuel de la caméra de la chambre (tout compte connecté) : `POST {seconds?}` → 202 et l'enregistrement (démarré ou prolongé, motif « `<nom>` : enregistrement manuel par `<compte>` », origine `babyphone`, donc visible dans le journal du babyphone) ; `DELETE` → 202, arrête l'enregistrement en cours de cette caméra. 409 si le module est masqué, sans caméra choisie, enregistrement désactivé dans les paramètres caméras ou (arrêt) aucun enregistrement en cours ; 503 sans passerelle |
| GET | `/babyphone/camera-settings` | 🛠 | Réglages de la caméra Shelly du babyphone, lus par `Camera.GetConfig` en RPC MQTT sur `<camera_mqtt_prefix>/rpc` (réponse attendue 5 s sur `smart-home-dashboard-rpc/rpc`) : `{prefix, settings: {night_vision_mode` ∈ `auto, day, night`, `ir_leds, light_threshold` (0 à 100), `day_night_sensitivity` (0 à 100), `motion_sensitivity` ∈ `low, medium, high}`, `unsupported` (libellés des réglages absents ou non reconnus, valant `null` dans `settings`), `restart_required}` ; 409 sans préfixe enregistré, 503 si le broker est déconnecté ou la caméra muette |
| PUT | `/babyphone/camera-settings` | 🛠 | Mêmes champs que `settings`, tous facultatifs (absents ou `null` : inchangés) : configuration relue, objets `night_vision` et `motion` renvoyés complets par `Camera.SetConfig` avec les seuls changements, puis relus ; réponse comme `GET` ; changements journalisés (catégorie `config`) ; 403 si les commandes sont désactivées (`security.device_commands_enabled`), 422 hors bornes, 400 si la caméra refuse |
| GET | `/sensors` | 👁 | Capteurs : état de santé, fraîcheur, dernières valeurs, liaisons et statistiques |
| GET | `/measurements/kinds` | 👁 | Types de mesures connus (unité, plage plausible) |
| GET | `/measurements/sources` | 👁 | Sources reçues : `{device_id, device_name, kind, unit, topic}` (topic de la liaison MQTT, `null` sinon) — permet de choisir le topic d'un équipement parmi plusieurs |
| GET | `/measurements/history?kind=temperature&range=24h\|7d\|30d\|365d[&from&to][&device_ids=a,b]` | 👁 | Séries agrégées (`bucket_seconds`, `source` = `raw` ou `hourly`) ; chaque point porte `avg`, `min`, `max` |
| GET | `/measurements/extremes?kind=temperature&period=today\|24h[&device_ids=a,b]` | 👁 | Minimum et maximum par capteur avec leurs horodatages (`today` : depuis minuit, fuseau configuré) |
| GET | `/comfort` | 👁 | Conseil d'aération par pièce : air intérieur/extérieur (humidité absolue, point de rosée), `verdict` ∈ `open, brief, closed, neutral`, arguments `pros`/`cons` |
| GET | `/comfort/insights` | 👁 | Par pièce : `night` (`temperature`, `humidity` : `{min, max, avg, below_seconds, above_seconds, covered_seconds, samples}` sur la dernière nuit terminée, seuils de la plage de confort) et `mold` (`level` ∈ `low, moderate, high` ou `null` si moins de 24 h observées, `avg_humidity_7d`, `humid_hours_7d` au-dessus de 70 %, `cold_spot_humidity` estimée sur un pont thermique, `reasons`) ; `night: {from, to}` |
| GET | `/recordings?camera_id&limit&offset` | 👁 | Enregistrements vidéo (`status` ∈ `recording, completed, failed, interrupted` ; `saved_bytes` : taille de la copie de la vidéo d'un favori, `null` sans copie) |
| DELETE | `/recordings/{id}` | 🛠 | Supprime un enregistrement (409 tant qu'il est en cours ou en vérification) et efface ses morceaux vidéo qu'aucun autre enregistrement ne recouvre ; 204 |
| GET | `/recordings/{id}/video` | 👁 | Vidéo MP4 à partir du premier instant réellement enregistré (marge de 2 s avant/après). Vidéo copiée (favori) : servie depuis la copie, même après la durée de conservation ou passerelle arrêtée. Enregistrement terminé : fichier mis en cache par le backend (1 Gio au plus, effacé après 1 h sans relecture) et servi avec requêtes partielles (`Range`) pour l'avance rapide. En cours : redirection (307) vers `/media/playback/get?path&start&duration&format=mp4`, sans avance rapide. 404 sans vidéo, 503 sans passerelle |
| GET | `/cameras/timeline?date=AAAA-MM-JJ&camera_id` | 👁 | Journée locale (aujourd'hui par défaut) : `{date, from, to, detections, recordings}` ; détection : `{id, camera_id, detection ∈ motion, person, started_at, ended_at?, house_mode?, has_snapshot, favorite}` |
| GET | `/cameras/favorites?camera_id` | 👁 | Détections en favoris, tous jours confondus (500 plus récentes) : `{detections, recordings}`, `recordings` limités aux vidéos qui couvrent un favori (à 30 s près) |
| PUT | `/cameras/detections/{id}/favorite` | 🔑 | `{favorite}` → détection. Un favori n'est pas effacé à la fin de la durée de conservation, ni sa photo ; la vidéo terminée qui le couvre est copiée hors de la passerelle (`SAVED_VIDEOS_DIR`), l'enregistrement n'est plus purgé. La copie est effacée quand plus aucun favori ne couvre l'enregistrement |
| PUT | `/cameras/detections/favorite` | 🔑 | `{ids, favorite}` (1 à 500 identifiants, inconnus ignorés) → détections modifiées ; mêmes effets que ci-dessus |
| DELETE | `/cameras/detections/{id}` | 🛠 | Supprime la détection et sa photo, puis les vidéos (enregistrements terminés, copie et morceaux chez la passerelle) qui ne couvrent plus aucune détection ; 204 |
| POST | `/cameras/detections/delete` | 🛠 | `{ids}` (1 à 500) → `{deleted, videos}` : suppression groupée, mêmes effets |
| GET | `/cameras/detections/{id}/snapshot` | 👁 | Vignette JPEG de la détection (404 sans photo) |
| GET | `/events?category&min_severity&device_id&camera_id&from&to&search&limit&offset` | 👁 | Journal paginé (`has_more`) |
| GET | `/alerts?status=active\|resolved\|all&limit&offset` | 👁 | Alertes |
| POST | `/alerts/{id}/ack` | 🔑 | Acquittement |
| GET | `/weather` | 👁 | Instantané en cache, état du fournisseur, `stale` ; `snapshot.data.pollen` : `{attribution, current, daily}` — concentrations en grains/m³ par taxon (`alder, birch, grass, mugwort, olive, ragweed`, `null` si indisponible), `daily` : pic de chaque jour de la veille à J+3 ; `null` en cas d'échec (`status.pollen_error`) |
| POST | `/weather/refresh` | 🛠 | Actualisation (une par minute au plus) |
| GET | `/weather/geocode?q=` | 🛠 | Recherche de commune |
| GET | `/allergies?from=AAAA-MM-JJ&to=AAAA-MM-JJ` | 🔑 | Journal des allergies du compte connecté (30 derniers jours par défaut, 366 jours au plus) : `{from, to, entries, pollen}` ; `pollen` : pics journaliers enregistrés `{date, levels}` |
| PUT / DELETE | `/allergies/{AAAA-MM-JJ}` | 🔑 | Ressenti du jour (remplacé s'il existe) `{severity, symptoms?, medication?, note?}` : `severity` de 0 (aucune gêne) à 4 (très forte), `symptoms` ⊂ `sneezing, runny_nose, blocked_nose, itchy_eyes, itchy_throat, cough, breathing, skin, fatigue, headache`, `note` ≤ 1000 caractères ; pas de jour à venir (fuseau configuré) / suppression |
| GET | `/energy/summary` | 👁 | Puissances, énergies du jour, autoconsommation (si calculable), coût (`cost` ou `cost_reason`), prévision photovoltaïque (`pv_forecast`) |
| GET | `/energy/history?role=pv_energy_total&period=day\|month\|year` | 👁 | Énergie par période (Wh) |
| GET | `/shutters` | 👁 | Volets : capacités, `transport` (`mqtt` ou `shelly_http`), configuration manquante, état rapporté, dernière commande ; `connection` pour un volet piloté en HTTP (`{address, reachable, error, last_seen}` : adresse où le module répond, `reachable` à `false` après trois relevés en échec, `null` avant le premier relevé), sinon `null` |
| POST | `/shutters/commands` | 🛠 | Commande groupée `{command, value?, device_ids?}` → 202 `{results}` ; `command` ∈ `open, close, stop, set_position` ; `device_ids` absent : tous les volets activés (liste vide ou volet inconnu : 422) ; un résultat par volet, dans l'ordre des noms : `{device_id, name, record, error}` (`record` : commande enregistrée, `null` si refusée — capacité absente, volet désactivé, commande trop rapprochée… — avec la raison dans `error`) ; un refus n'interrompt pas les envois suivants ; 403 si l'envoi de commandes est désactivé |
| GET | `/switches` | 👁 | Prises et interrupteurs : configuration manquante, état rapporté (`state.on`), dernière commande |
| GET | `/gates` | 👁 | Portes de garage puis portails : `kind` (`garage_door`, `gate`), `control` (`pulse` : impulsion sur contact sec, `separate` : commandes séparées), `can_stop`, `pedestrian` (ouverture piéton configurée), configuration manquante, état rapporté (`state.state` ∈ `open, closed, opening, closing, stopped`), dernière commande |
| GET | `/climates` | 👁 | Climatiseurs (modules Faikin) : configuration manquante, `has_feedback` (topic d'état complet renseigné), plage et pas de la consigne, `state` (champs présents seulement s'ils ont été rapportés : `module_online`, `online`, `power`, `mode` ∈ `auto, heat, cool, dry, fan`, `target_temperature`, `fan` ∈ `auto, quiet, 1…5`, `swing_horizontal`, `swing_vertical`, `econo`, `powerful`, `quiet`, `comfort`, `streamer`, `room_temperature`, `inlet_temperature`, `outside_temperature`, `liquid_temperature`, `compressor_frequency`, `fan_rpm`, `heating`, `antifreeze`, `external_control`, `model`), `reported_at`, `stale` (aucun message depuis 5 min), dernière commande, `pending_command` |
| POST | `/devices/{id}/climate` | 🛠 | Réglages d'un climatiseur, seuls les champs présents sont envoyés : `{power?, mode?, target_temperature?, fan?, swing_horizontal?, swing_vertical?, econo?, powerful?, quiet?, comfort?, streamer?}` → 202 (commande `climate`, réglages dans `details`) ; consigne ramenée au pas configuré, 422 hors plage ou sans réglage, 400 pour un champ inconnu ; publiés en JSON sur le topic de commande (`{"power":true,"mode":"C","temp":24}`), suivis d'une demande d'état sur `<topic>/status` ; `confirmed` quand l'état complet rapporté correspond, `failed` si le module publie un refus sur son topic d'erreur, `timeout` au-delà du délai ; 429 pour une commande identique en attente ou trop rapprochée, 403 si l'envoi de commandes est désactivé |
| GET | `/devices/{id}/commands` | 👁 | Historique des commandes (`details` : réglages demandés à un climatiseur) |
| POST | `/devices/{id}/commands` | 🛠 | `{command, value?}` → 202 ; volets : `open\|close\|stop\|set_position` ; prises : `on\|off\|toggle` (`toggle` est résolu d'après l'état rapporté, 409 s'il est inconnu) ; portes de garage et portails : `open\|close\|stop\|pulse\|pedestrian` (en mode impulsion, `open` n'est envoyé que si l'ouvrant est rapporté fermé et `close` que s'il est rapporté ouvert, et aucun des deux tant qu'une commande attend sa confirmation, sinon 409 ; `stop` exige des commandes séparées ; `pulse` peut être répété pendant qu'il attend sa confirmation, pour arrêter la motorisation) ; statut `sent` (en attente de confirmation), `unconfirmable` (pas de retour d'état), puis `confirmed` ou `timeout` |

## Configuration

| Méthode | Chemin | Rôle | Description |
|---|---|---|---|
| GET / POST | `/rooms` | 👁 / 🛠 | Pièces `{name, icon?, sort_order?}` |
| PUT / DELETE | `/rooms/{id}` | 🛠 | Les équipements sont conservés (sans pièce) |
| GET / POST | `/devices` | 👁 / 🛠 | Équipements `{name, kind, room_id?, enabled, capabilities?, config?}` ; `kind` ∈ `sensor, shutter, switch, garage_door, gate, climate, energy_meter, other` |
| GET / PUT / DELETE | `/devices/{id}` | 👁 / 🛠 / 🛠 | Le type n'est pas modifiable ; la suppression efface l'historique |
| POST | `/shelly/probe` | 🛠 | `{host}` → `{address, model, generation, mac, auth, mode, name, rollers, problems}` : lecture seule d'un module Shelly (`GET /shelly`, `/status`, `/settings`) pour configurer un volet piloté en HTTP ; `rollers` : `{channel, state, position, calibrated}` ; `problems` vide si le module est pilotable (1re génération, sans mot de passe, en mode volet) ; 422 sur `host` si l'adresse est invalide, hors des réseaux autorisés ou injoignable |
| GET / POST | `/devices/{id}/bindings` | 👁 / 🛠 | Liaisons MQTT `{topic, include_subtopics, enabled, decoder, stale_after_seconds, offline_after_seconds}` |
| GET | `/bindings` | 👁 | Toutes les liaisons |
| PUT / DELETE | `/bindings/{id}` | 🛠 | |
| POST | `/bindings/preview` | 🛠 | `{decoder, payload, topic?}` → résultat du décodage, sans rien enregistrer ; `topic` : topic du message d'exemple, utile au format `auto` pour un statut Shelly (`…/status/smoke:0`) |
| GET / POST | `/cameras` | 👁 / 🛠 | Les URL et `has_credentials` ne sont renvoyés qu'aux administrateurs |
| PUT / DELETE | `/cameras/{id}` | 🛠 | `{name, location?, room_id?, stream_url, substream_url?, enabled, protocol, transcode, always_on, onvif_enabled?, onvif_port?, motion_detection?, motion_sensitivity?, username?, password?, clear_credentials?}` ; `onvif_enabled` : écoute des événements ONVIF (mouvement, personne) et photo instantanée, avec les identifiants RTSP ; `motion_detection` : détection du mouvement par analyse de l'image (caméras sans ONVIF, refusée si `onvif_enabled`), photo tirée de la dernière image analysée ; `motion_sensitivity` de 1 à 100 (50 par défaut) |
| POST | `/cameras/{id}/test` | 🛠 | Test TCP + RTSP DESCRIBE (codecs) et service ONVIF : `onvif: {ok, port, detections, snapshot_bytes, message}` |
| POST / DELETE | `/cameras/{id}/record` | 🛠 | `{seconds?, reason?}` → 202 : démarre (ou prolonge) l'enregistrement / l'arrête ; 409 si désactivé dans les paramètres caméras |
| GET | `/settings` | 👁 | Tous les paramètres pour 🛠 (avec `meta`, dont `push_token_set` et `push_status`), sous-ensemble pour les lecteurs |
| PUT | `/settings/{section}` | 🛠 | `general, weather, retention, cameras, mqtt, security, notifications, automation, energy, comfort, matter, babyphone` ; `babyphone` (lisible par les lecteurs) : `{enabled` (module affiché ; masqué : écoute arrêtée), `name, camera_id?, camera_mqtt_prefix?` (préfixe MQTT d'une caméra Shelly, 300 caractères au plus, sans joker ni `/` final), `use_substream, sensor_device_id?, temperature_min, temperature_max, humidity_min, humidity_max, sound_detection, sound_stream` ∈ `main, sub`, `sound_threshold_db` (-90 à -5), `sound_trigger_seconds` (1 à 60), `sound_calm_seconds` (5 à 600), `motion_alerts, temperature_alerts, monitoring` ∈ `always, schedule, manual`, `schedule_start, schedule_end` (HH:MM), `notifications, notification_severity, notification_photo, notification_interval_minutes` (0 à 120), `record_on_sound, record_seconds}` ; caméra et capteur inexistants : 422 ; `mqtt.mode` : `external` (broker existant), `internal` (broker intégré) ou `mixed` (broker intégré relié au broker existant par un pont, `host` obligatoire) ; `matter` : `{expose_house_modes, devices: [id]}` (équipements présentés au pont Matter, 100 au plus, existants ; ni compteurs d'énergie, ni portes de garage, ni portails : 422) ; `cameras.detection_snapshots` : vignette de chaque détection ; `cameras.pre_record_seconds` : secondes conservées avant chaque enregistrement (0 à 60, 0 = désactivé ; caméra alors lue en permanence) ; `comfort.night_start` / `night_end` : plage du résumé de nuit |
| PUT / DELETE | `/notifications/push-token` | 🛠 | `{token}` : jeton ntfy, Gotify ou bot Telegram (chiffré, jamais renvoyé) / suppression |
| POST | `/notifications/test` | 🛠 | `{push?}` (brouillon de `notifications.push`, sinon paramètres enregistrés) → `{ok, message}` |
| GET | `/notifications/web-push` | 🔑 | `{public_key, enabled, subscriptions}` : clé VAPID (base64url, `applicationServerKey`) et appareils abonnés du compte |
| POST | `/notifications/web-push/subscriptions` | 🔑 | `PushSubscription.toJSON()` (`{endpoint, keys: {p256dh, auth}}`, adresse HTTPS) → 201 ; un abonnement existant (même adresse) est rattaché au compte ; 20 appareils par compte |
| DELETE | `/notifications/web-push/subscriptions/{id}` | 🔑 | Désabonne un appareil du compte (tout appareil pour un administrateur) |
| POST | `/notifications/web-push/test` | 🔑 | Notification de test aux appareils du compte → `{ok, message}` |
| GET | `/display-devices` | 🔑 | Appareils d'affichage `{id, name, user_agent, created_at, updated_at, last_seen_at}`, du plus récemment utilisé au plus ancien |
| GET | `/display-devices/{id}?seen=` | 👁 | Personnalisation de l'appareil (mêmes champs et `prefs`) ; 404 tant qu'il n'a rien enregistré ; `seen=true` : lue par l'appareil lui-même à l'ouverture (`last_seen_at`) |
| PUT | `/display-devices/{id}` | 🔑 | `{name, prefs}` : enregistre l'appareil (identifiant tiré au hasard par le navigateur) et remplace toute sa personnalisation ; `prefs` : valeurs texte du stockage du navigateur par clé `shd-…` (32 clés, 16 384 caractères chacune), opaques pour le serveur ; `updated_at` sert de révision ; 200 appareils au plus (409) |
| DELETE | `/display-devices/{id}` | 🛠 | Oublie un appareil et sa personnalisation |
| GET | `/mqtt/status` | 👁 | État de connexion ; `bridge_connected` : pont du mode mixte connecté (`null` : inconnu ou autre mode) |
| PUT / DELETE | `/mqtt/password` | 🛠 | `{password}` (chiffré) / retour à `MQTT_PASSWORD` (broker existant) |
| POST | `/mqtt/test` | 🛠 | `{host?, port?, username?, password?}` → `{ok, message}` : broker existant (réseaux autorisés uniquement) ; `{internal: true}` : broker intégré, avec le compte du tableau de bord |
| GET | `/mqtt/broker/accounts` | 🛠 | Comptes des modules sur le broker intégré : `[{username, created_at, updated_at}]` (mots de passe jamais renvoyés) |
| PUT / DELETE | `/mqtt/broker/accounts/{username}` | 🛠 | `{password}` (8 à 256 caractères) : crée le compte ou remplace son mot de passe (empreinte seule conservée) / suppression (404 si absent). Nom : 1 à 64 caractères parmi lettres, chiffres, `.`, `-`, `_`, hors `smart-home-dashboard` (compte du tableau de bord) |
| GET / DELETE | `/mqtt/diagnostics?topic=` | 🛠 | Derniers messages reçus (en mémoire) / vidage (vide aussi l'explorateur) |
| GET | `/mqtt/explorer/topics?since=` | 🛠 | Explorateur MQTT : `{status, listening_until, publish_enabled, rev, full, total_recorded, topics}` ; `topics` : `{topic, rev, first_seen, received_at, message_count, retained, payload_kind, payload_size, preview (120 premiers caractères), bound (lié à un équipement)}`. Sans `since`, ou si des topics ont été retirés depuis (vidage, éviction au-delà de 2 000 topics) : liste complète (`full: true`) ; sinon, seuls les topics modifiés depuis la révision `since` |
| GET | `/mqtt/explorer/topic?topic=` | 🛠 | `{topic, first_seen, message_count, last, history}` : dernier message avec son interprétation (format de `/mqtt/diagnostics`) et historique du plus récent au plus ancien (20 messages au plus, 8 Ko d'aperçus au-delà des deux derniers) ; 404 si le topic n'a pas été observé |
| PUT | `/mqtt/explorer/listen` | 🛠 | `{enabled}` → `{listening_until}` : souscrit `#` et `$SYS/#` pendant 30 s, à renouveler tant que l'explorateur est ouvert ; `false` revient aussitôt aux abonnements habituels. Les topics `$SYS` ne sont jamais proposés par la découverte |
| POST | `/mqtt/publish` | 🛠 | `{topic, payload?, qos?, retain?}` → 204 ; payload texte de 32 Ko au plus, topic sans joker ni `$` initial ; un payload vide et retenu efface le message retenu. 403 si l'envoi de commandes MQTT est désactivé (Configuration › Sécurité), 503 si le broker n'est pas connecté ; journalisé sans le contenu |
| GET | `/discovery` | 🛠 | `{auto_discovery, scan_ends_at, devices}` : capteurs et volets découverts (`key`, `source` ∈ `home_assistant, shelly, json, topics`, `name`, `model`, `manufacturer`, `bindings` proposées (`{topic, include_subtopics, decoder, kinds, stale_after_seconds, offline_after_seconds}`, délais renseignés pour un appareil sur batterie réveillé périodiquement, sinon `null`), `shutter` (volet Shelly : `capabilities`, `config`, `state`, `position`, sinon `null`), `samples`, `issues`, `configured`, `ignored`) |
| POST | `/discovery/scan` | 🛠 | Souscrit `#` pendant 30 s (de nouveau s'il l'était déjà, pour recevoir les messages retenus) → 202 `{ends_at}` ; 503 si le broker n'est pas connecté. Chaque module Shelly Gen2/Gen3 en ligne (`<préfixe>/online` à `true`) est interrogé une fois par scan sur `<préfixe>/rpc` (`Shelly.GetDeviceInfo`, `MQTT.GetConfig`, `Shelly.GetStatus`, source `smart-home-dashboard-discovery`) ; un module à `false` est proposé sans liaison, avec un avertissement « hors ligne » |
| POST | `/discovery/{key}/adopt` | 🛠 | `{name, room_id?}` → 201 équipement `sensor` créé avec les liaisons proposées, ou `shutter` avec la configuration de commande proposée ; 409 si déjà configuré |
| PUT | `/discovery/{key}/ignored` | 🛠 | `{ignored}` : écarte une proposition (ou la rétablit), mémorisé en base |
| GET | `/network/scan` | 🛠 | `{scan, suggestions, allowed_networks, max_hosts, ports}` : dernier scan en mémoire (`target`, `state` ∈ `running, done, cancelled`, `total`, `scanned`, `ping` (ping utilisable), `hosts` : `{ip, hostname, latency_ms, open_ports, http_title, http_server, hint, device_name, model, mac, device_id, mqtt_prefix, known}`, nom, page web et identité complétés après le sondage des ports) et réseaux proposés. `hostname` : requête inverse (PTR) adressée d'abord aux serveurs DNS du réseau (appareils au port 53 ouvert, retenus d'un scan à l'autre), puis au résolveur du système. `device_name`, `model`, `mac`, `device_id`, `mqtt_prefix` : annoncés par les modules Shelly (`/shelly`, puis `/settings` ou `Shelly.GetConfig` sans identifiants) ; à défaut de nom d'appareil, `device_name` réunit les noms de ses sorties (relais, volets, éclairages). `known` : broker MQTT, caméra, ou équipements dont un topic contient l'identifiant ou le préfixe MQTT du module |
| POST / DELETE | `/network/scan` | 🛠 | `{target}` (adresse, réseau CIDR ou intervalle `192.168.1.10-50`, 1 024 adresses au plus, toutes dans `ALLOWED_NETWORKS`) → 202, scan en tâche de fond (ping ICMP sans privilège, puis ports TCP) ; 409 si un scan est en cours / interruption |
| GET / POST | `/floor-plans` | 👁 / 🛠 | Plans de la maison `{id, name, sort_order, items, image_type, created_at, updated_at}` ; création `{name}` |
| PUT / DELETE | `/floor-plans/{id}` | 🛠 | `{name, sort_order?, items?}` ; `items` : `[{kind: device\|camera, id, x, y}]`, positions en fraction (0 à 1) de la largeur et de la hauteur de l'image, 200 éléments existants au plus |
| GET / PUT | `/floor-plans/{id}/image` | 👁 / 🛠 | Image du plan ; envoi : corps brut PNG, JPEG ou WebP (reconnu par sa signature, SVG refusé), 5 Mo maximum — avec l'import de configuration, seule route acceptant plus de 64 Ko |
| GET / POST | `/alert-rules` | 👁 / 🛠 | `{name, kind, enabled, device_id?, camera_id?, threshold?, measurement_kind?, hysteresis?, delay_seconds, severity, renotify_after_seconds}` ; `measurement_low` / `measurement_high` portent sur `measurement_kind` (batterie, humidité, CO₂…) ; `hysteresis` : marge de retour à la normale ; `smoke_alarm` : fumée détectée (mesure `smoke` à 1, `device_id` facultatif, sans seuil), active tant que le détecteur n'a pas signalé la fin de l'alarme, même s'il s'est tu depuis ; `window_open` : fenêtre ouverte probable, `threshold` = chute de température en °C (0,3 à 5) sur 15 min au plus alors qu'il fait au moins 2 °C plus frais dehors (capteur extérieur, à défaut météo ; condition ignorée sans donnée extérieure), `device_id` facultatif (capteur extérieur exclu) ; résolue par une remontée de 0,5 °C ou sans nouvelle baisse pendant une heure ; au-delà de 10 min, le message (et donc le rappel) invite à refermer ; règle « Fenêtre ouverte probable » installée et active d'office (1 °C, rappel toutes les 10 min) |
| PUT / DELETE | `/alert-rules/{id}` | 🛠 | |
| GET / POST | `/automations` | 👁 / 🛠 | `{name, description?, enabled, definition: {trigger, conditions, actions}, min_interval_seconds}` |
| POST | `/automations/validate` | 🛠 | `{valid, errors}` |
| PUT / DELETE | `/automations/{id}` | 🛠 | |
| PUT | `/automations/{id}/enabled` | 🛠 | `{enabled}` ; l'activation exige une définition valide |
| GET | `/automations/runs?rule_id&limit` | 👁 | Journal d'exécution |
| GET / PUT | `/automations/emergency-stop` | 👁 / 🛠 | `{active}` |
| POST | `/config/export` | 🛠 | `{passphrase?}` → fichier de configuration (voir ci-dessous) ; avec `passphrase` (10 à 256 caractères), les mots de passe et jetons sont inclus, chiffrés |
| POST | `/config/import` | 🛠 | `{file, mode?, sections?, passphrase?, dry_run?}` → bilan ; 32 Mo maximum |

### Export et import de la configuration

Fichier JSON `{format: "smart-home-dashboard/config", version: 1, exported_at, app_version, settings, rooms, devices, cameras, alert_rules, automations, floor_plans, discovery_ignored, secrets?}` :

- `settings` : toutes les sections de `/settings/{section}` ; `devices` : équipements avec leurs liaisons MQTT (`bindings`) ; `cameras` : URL sans identifiants ; `floor_plans` : emplacements et image (`{content_type, data}` en Base64) ; `discovery_ignored` : propositions de découverte écartées.
- Les identifiants (`id`) sont conservés : un élément existant est mis à jour (son historique est gardé), un élément inconnu est créé avec le même identifiant.
- `secrets` (export avec phrase de passe) : mot de passe MQTT, jeton des notifications push et identifiants des caméras saisis dans l'interface, chiffrés (`{kdf: "argon2id-v19-m19456-t2-p1", salt, nonce, ciphertext}`, Argon2id puis ChaCha20-Poly1305). Les valeurs de `.env` (`MQTT_PASSWORD`…) ne sont jamais exportées.
- Jamais exportés : comptes et sessions, historique (mesures, journal, alertes, vidéos, chronologie), mode de la maison, abonnements Web Push.

Import :

| Champ | Valeur |
|---|---|
| `mode` | `replace` (défaut) : chaque section importée remplace l'existante, les éléments absents du fichier sont supprimés (un équipement, avec son historique) ; `merge` : ajout et mise à jour seulement |
| `sections` | Sections à importer (défaut : toutes celles du fichier) ; les autres restent inchangées |
| `passphrase` | Déchiffre `secrets` ; sans elle, les secrets du fichier sont ignorés et ceux enregistrés conservés ; incorrecte : 422 sur `passphrase` |
| `dry_run` | `true` : bilan sans rien modifier |

Le fichier est validé dans son ensemble (mêmes règles que les routes de configuration, réseaux autorisés compris), puis appliqué dans une seule transaction ; toute erreur (422, champs `devices.3.bindings.0.topic`…) n'applique rien. Les références vers un élément absent après l'import sont retirées et signalées dans `warnings` : pièce d'un équipement ou d'une caméra, éléments d'un plan, capteur extérieur, rôles énergie, équipements de la commande vocale ; une règle d'alerte limitée à un équipement absent est écartée ; un scénario devenu invalide est importé désactivé. En fusion, une pièce portant le nom d'une autre pièce existante est refusée. Le type d'un équipement existant ne peut pas changer.

Bilan : `{dry_run, mode, exported_at, app_version, available, sections: {<section>: {created, updated, deleted, deleted_names}}, settings_sections, secrets: none|locked|unlocked, warnings}`.

### Décodeur (`decoder`)

```json
{ "format": "auto", "kind": "temperature" }
{ "format": "number", "kind": "power", "unit": "kW", "scale": 1, "offset": 0, "min": 0, "max": 20000 }
{ "format": "json", "fields": [
    { "path": "params.temperature:0.tC", "kind": "temperature" },
    { "path": "params.humidity:0.rh", "kind": "humidity", "optional": true }
  ], "timestamp_path": "params.ts" }
{ "format": "ignore" }
```

Unités converties vers l'unité canonique : °F/K → °C, kW → W, kWh/MWh → Wh, Pa → hPa, mA → A. Les bornes `min`/`max` s'expriment dans l'unité canonique.

### Volet piloté en HTTP (`config` d'un équipement `shutter`)

```json
{ "transport": "shelly_http",
  "shelly": { "host": "192.168.1.22", "mac": "8CAAB5617FA0", "channel": 0, "poll_interval_seconds": 5 },
  "confirmation_timeout_seconds": 60, "min_command_interval_ms": 1500 }
```

`transport` vaut `mqtt` par défaut (configurations antérieures comprises) : topics et payloads, champs `shelly` ignorés. Avec `shelly_http` (Shelly 2.5 et autres modules à volet de 1re génération) : les topics sont ignorés ; `host` (adresse IP ou nom, sans schéma ni port, dans les réseaux autorisés) et `mac` (12 chiffres hexadécimaux, séparateurs acceptés) sont requis pour commander ; `channel` de 0 à 3 ; `poll_interval_seconds` de 2 à 60 (relevé de l'état à l'arrêt, chaque seconde pendant une course ou en attente de confirmation) ; `invert_position` est ignoré (utiliser l'inversion du module). Commandes : `GET /roller/<channel>?go=open|close|stop` et `go=to_pos&roller_pos=<n>`, précédées d'une vérification de la MAC sur `GET /shelly` (adresse occupée par un autre module : 503, rien n'est envoyé). Un `host` IP est remplacé par la nouvelle adresse quand le module est retrouvé par sa MAC (journalisé, `config_changed` diffusé).

### Définition d'un scénario

```json
{
  "trigger": { "type": "measurement", "device_id": "…", "kind": "temperature", "op": "<", "value": 17 },
  "conditions": [ { "type": "time_between", "start": "22:00", "end": "07:00" } ],
  "actions": [ { "type": "notify", "severity": "warning", "message": "Chambre des jumeaux froide" } ]
}
```

Déclencheurs : `measurement` (sur front montant), `schedule` (`at` HH:MM, `days` 1–7), `interval` (`minutes`), `alert` (`kind?`), `camera` (`camera_id?` — absent : toutes les caméras —, `event` ∈ `motion, person, offline, online` ; `motion` exige `onvif_enabled` ou `motion_detection`, `person` exige `onvif_enabled`), `house_mode` (`mode?` — absent : tout changement ; changements faits depuis l'interface uniquement), `zone` (`tracker_id?` — absent : n'importe quel téléphone suivi —, `event` ∈ `enter, leave`, `center?` `{latitude, longitude}` — absent : position de la maison, requise —, `radius_meters` de 50 à 100 000 ; évalué à chaque envoi de `/location/report` sur le relevé le plus récent : incertitude supérieure au rayon ignorée pour entrer, sortie au-delà d'une marge de 20 % du rayon (30 à 500 m), passage retenu entre deux positions espacées d'une heure au plus et relevé de moins de 5 minutes ; `trigger_info` : `{type, event, tracker_id, tracker_name}`, sans coordonnées). Conditions : `measurement` (mesure récente uniquement), `time_between`, `weather` (`temperature, apparent_temperature, humidity, wind_speed, wind_gusts, precipitation`, et pollens en grains/m³ : `alder_pollen, birch_pollen, grass_pollen, mugwort_pollen, olive_pollen, ragweed_pollen`), `sensor_fresh`, `camera_activity` (`camera_id`, `detection` ∈ `motion, person` — mêmes exigences que le déclencheur —, `within_minutes` 1–1440, `detected` : activité observée dans la fenêtre, ou son absence si `false`), `house_mode` (`modes` : liste non vide), `zone` (`tracker_id?`, `center?`, `radius_meters` comme le déclencheur, `inside` — vrai par défaut — : téléphone dans la zone ou dehors ; sans `tracker_id`, au moins un téléphone dans la zone, ou aucun si `inside` est faux ; dernière position de moins d'une heure, téléphones au suivi désactivé ignorés ; sinon non évaluable). Actions : `notify` (interface et notifications push ; `photo?` : `{"from": "trigger"}` ou `{"from": "camera", "camera_id": "…"}` d'une caméra avec ONVIF ou analyse de l'image, jointe par ntfy et Telegram), `log_event`, `device_command` (volets : `open, close, stop, set_position` ; prises : `on, off, toggle` ; portes de garage et portails : `open, close, stop`, ni `pulse` ni `pedestrian` dont l'effet dépend de l'état de la motorisation ; bloquée par l'arrêt d'urgence), `climate_control` (`device_id` d'un climatiseur, `settings` : mêmes champs que `POST /devices/{id}/climate`, au moins un, consigne de 5 à 40 °C puis plage du climatiseur à l'envoi ; bloquée par l'arrêt d'urgence), `delay` (≤ 1 h au total, branche la plus longue pour un `if`), `record_camera` (`camera_id`, `seconds?` de 10 à 1800), `set_house_mode` (`mode` ; ne déclenche pas d'autre scénario), `if` (`conditions` : 1 à 10, évaluées quand l'étape est atteinte, après les délais qui la précèdent ; `then` / `else` : actions suivies selon le résultat, 10 au plus chacune, au moins une au total ; la suite du scénario reprend ensuite ; 3 niveaux imbriqués et 40 actions au plus, branches comprises ; donnée indisponible : aucune branche, étape en échec). Dans les messages de `notify` et `log_event`, `{camera}` est remplacé par le nom de la caméra du déclencheur, `{phone}` par celui du téléphone d'un déclencheur `zone`. Les erreurs de validation portent le chemin complet (`definition.actions.0.else.1.message`).

```json
{ "type": "if", "conditions": [ { "type": "weather", "field": "temperature", "op": ">", "value": 30 } ],
  "then": [ { "type": "device_command", "device_id": "…", "command": "close" } ],
  "else": [ { "type": "device_command", "device_id": "…", "command": "set_position", "value": 40 } ] }
```

Compte rendu d'exécution (`result` de `/automations/runs`) : `{conditions: [{ok, error?}], actions: [{action, status, …}]}`, un résultat par action exécutée, dans l'ordre ; pour un `if` : `{action: "if", status, branch: "then" | "else", conditions, actions}` (résultats de la branche suivie).

```json
{
  "trigger": { "type": "camera", "camera_id": "…", "event": "motion" },
  "conditions": [ { "type": "time_between", "start": "23:00", "end": "07:00" } ],
  "actions": [
    { "type": "notify", "severity": "warning", "message": "Mouvement : {camera}", "photo": { "from": "trigger" } },
    { "type": "record_camera", "camera_id": "…", "seconds": 60 }
  ]
}
```

Soleil : déclencheur `sun` (`event` ∈ `sunrise, sunset`, `offset_minutes` de −180 — avant — à 180 — après —, 0 par défaut, `days` 1–7 comme `schedule`, rattachés au jour de l'événement) et condition `daylight` (`daylight` : `true` entre le lever et le coucher du soleil, `false` la nuit ; jour ou nuit polaire pris en compte). Heures calculées par le backend pour la position de la maison (`latitude` et `longitude` des paramètres `weather`, même météo désactivée), sans service externe ; sans position, déclencheur et condition sont refusés (422). `trigger_info` du journal d'exécution : `{type: "sun", event, offset_minutes, at}` (`at` : heure locale HH:MM du déclenchement).

```json
{
  "trigger": { "type": "sun", "event": "sunset", "offset_minutes": 15 },
  "conditions": [ { "type": "house_mode", "modes": ["away", "vacation"] } ],
  "actions": [ { "type": "device_command", "device_id": "…", "command": "close" } ]
}
```

## Temps réel : `GET /ws` (WebSocket)

Authentifié par le cookie de session, origine contrôlée, session revérifiée toutes les 5 minutes. Messages serveur → client : `{"type": "...", "data": ...}`.

| `type` | `data` |
|---|---|
| `hello` | `{version, server_time, user, role}` |
| `measurement` | `{device_id, device_name, persisted, kind, value, unit, ts, ts_source, received_at, binding_id, topic}` |
| `sensor_health` | `{device_id, health}` |
| `mqtt_status` | état MQTT complet |
| `event` | événement du journal |
| `alert` | `{action: raised\|resolved\|acknowledged, alert}` |
| `notification` | `{kind, title, message, severity, alert_id, ts}` |
| `camera_status` | `{camera_id, status}` (`status.recording_until` pendant un enregistrement ; `status.activity` : `{listening, motion, person, last_motion_at, last_person_at, error}` si la détection ONVIF ou l'analyse de l'image est activée) |
| `recording` | `{action: started\|extended\|finished\|deleted\|saved\|unsaved, …}` (`saved`/`unsaved` : copie de la vidéo d'un favori faite ou effacée) |
| `camera_detection` | `{id, camera_id, detection, started_at, has_snapshot}` : nouvelle détection de la chronologie ; `{action: favorite\|deleted, ids, …}` : favoris modifiés ou détections supprimées |
| `device_state`, `device_command` | état rapporté / commande |
| `climate_state` | `{device_id, state, reported_at}` : état d'un climatiseur (comme `state` de `GET /climates`) |
| `house_mode` | `{mode, since, changed_by}` |
| `babyphone` | état du babyphone (comme `GET /babyphone`, sans `journal`) : armement, début ou fin des pleurs, écoute établie ou interrompue, température hors plage |
| `babyphone_sound` | `{listening, level_db, noise, noise_since, last_noise_at, error}` chaque seconde pendant l'écoute |
| `matter_status` | `{commissioned}` : compte rendu du pont Matter modifié |
| `location` | `{tracker_id, point}` : nouvelle dernière position d'un téléphone suivi (même format que `last_point`) |
| `weather`, `automation_run`, `config_changed` | signaux d'actualisation |
| `lagged` | `{skipped}` : client trop lent, recharger les données |

## Pont Matter

Le pont de commande vocale ([`matter-bridge/`](../matter-bridge)) s'authentifie par l'en-tête `Authorization: Bearer <MATTER_BRIDGE_TOKEN>`. Sans `MATTER_BRIDGE_TOKEN` côté backend, ces routes répondent 404 ; un jeton absent ou incorrect donne 401 ; une session de l'interface n'y donne pas accès. Le jeton n'ouvre aucune autre route.

| Méthode | Chemin | Accès | Description |
|---|---|---|---|
| GET | `/matter` | 🛠 | État pour l'interface : `{configured, online, last_seen, report, ecosystems, qr_svg}` ; `qr_svg` tant qu'un appairage est possible |
| GET | `/bridge/snapshot` | jeton | Équipements exposés, activés et commandables : `{house_mode, expose_house_modes, devices}` ; chaque équipement `{id, name, kind}` plus `on` (`switch`), `capabilities, position, state` (`shutter`, position 0 = fermé, 100 = ouvert) ou `reachable, temperature, humidity` (`sensor`, mesures déjà reçues) |
| POST | `/bridge/devices/{id}/commands` | jeton | Comme `POST /devices/{id}/commands`, pour un équipement exposé uniquement (404 sinon) ; journalisée avec l'origine `matter` |
| PUT | `/bridge/house` | jeton | `{mode}` ; 403 si les modes ne sont pas exposés ; déclenche les scénarios comme depuis l'interface |
| PUT | `/bridge/status` | jeton | Compte rendu du pont `{version, commissioned, pairing: {qr, manual} \| null, fabrics: [{vendor_id, label}], endpoints}` → 204 ; journalise les associations et dissociations |
| GET | `/bridge/events` | jeton | WebSocket : `device_state`, `measurement` et `sensor_health` des seuls équipements exposés, `house_mode`, `config_changed`, `lagged` |

## Suivi de position des téléphones

Chaque téléphone suivi a son propre jeton (256 bits, seul son condensat SHA-256 est conservé), transmis une seule fois à l'application Android ([`android/`](../android)) par un lien `shd-localisation://setup?server=…&token=…&name=…` et son QR code. L'application s'authentifie par l'en-tête `Authorization: Bearer <jeton>` : jeton absent ou inconnu → 401, téléphone désactivé → 403 ; une session de l'interface n'y donne pas accès et le jeton n'ouvre aucune autre route. Les positions sont lisibles par tout compte connecté, jamais par l'invité du mode kiosque, et effacées après `retention.location_points_days` jours (90 par défaut).

Relevé (`point`) : `{recorded_at, latitude, longitude, altitude, speed, bearing, accuracy, battery}` ; `recorded_at` est l'instant du relevé (horloge du téléphone), `altitude` en mètres (WGS 84), `speed` en m/s, `bearing` en degrés, `accuracy` : rayon d'incertitude en mètres, `battery` en %. Seuls `recorded_at`, `latitude` et `longitude` sont obligatoires.

| Méthode | Chemin | Accès | Description |
|---|---|---|---|
| POST | `/location/report` | jeton | `{points: [point…], app_version?}` (250 relevés au plus) → `{accepted, duplicates, rejected, tracker: {id, name}, zones?}`. Un relevé déjà reçu (même instant) compte dans `duplicates` ; un relevé inexploitable (position hors limites ou 0° N 0° E, instant plus de 10 min dans le futur ou hors de la durée de conservation, format incorrect) compte dans `rejected` sans faire échouer le lot ; les champs facultatifs hors limites sont ignorés. `zones` : `[{latitude, longitude, radius_meters}]`, zones des scénarios actifs qui concernent ce téléphone (déclencheur ou condition `zone` qui le désigne ou vaut pour tout téléphone, centre par défaut : la maison), sans doublon ; le mode automatique de l'application relève plus souvent à leur approche ; champ absent si les scénarios n'ont pas pu être lus (garder les zones connues). Diffuse `location` en temps réel |
| GET | `/location/me` | jeton | `{id, name, zones?}` (`zones` comme `/location/report`) : vérification de la configuration depuis l'application |
| GET | `/location/trackers` | 🔑 | Téléphones `{id, name, enabled, created_at, last_seen_at, app_version, last_point}` triés par nom ; `last_seen_at` : dernier envoi accepté |
| GET | `/location/trackers/{id}/points` | 🔑 | `?from=&to=` (défaut : les dernières 24 h ; 31 jours au plus) → `{tracker_id, from, to, points, truncated}`, relevés du plus ancien au plus récent ; au-delà de 10 000 relevés, seuls les plus récents (`truncated: true`) |
| POST | `/location/trackers` | 🛠 | `{name, server_url}` (adresse du tableau de bord vue par le navigateur, réduite à son origine) → 201 `{tracker, setup: {token, server_url, link, qr_svg}}` ; 20 téléphones au plus (409) ; journalisé |
| PUT | `/location/trackers/{id}` | 🛠 | `{name, enabled}` ; désactivé : envois refusés (403), historique conservé |
| POST | `/location/trackers/{id}/token` | 🛠 | `{server_url}` → `{token, server_url, link, qr_svg}` : nouveau jeton, l'ancien est aussitôt refusé ; journalisé |
| DELETE | `/location/trackers/{id}` | 🛠 | Supprime le téléphone et tout son historique ; journalisé |

## Passerelle vidéo

Routes appelées par MediaMTX lui-même, jamais par le navigateur : nginx répond 404 à tout `/api/internal/*`. Authentification par l'en-tête `Authorization: Bearer <jeton>`, où le jeton est dérivé de `APP_SECRET_KEY` et inscrit par le backend dans la configuration des chemins de MediaMTX ; un jeton absent ou incorrect donne 401. Le jeton n'ouvre aucune autre route.

| Méthode | Chemin | Accès | Description |
|---|---|---|---|
| GET | `/internal/recording-segments` | jeton | `?path=cam-…-pre&end=<secondes Unix>&duration=<s>` : un morceau du tampon de pré-enregistrement recouvre-t-il un enregistrement de la caméra (pré-enregistrement compris) ? 200 : la passerelle le conserve ; 404 : il sera effacé avec le tampon ; 400 si `path` n'est pas un chemin de tampon |
