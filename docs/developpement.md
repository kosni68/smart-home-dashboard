# Guide de développement

## Backend Rust

Rust stable (édition 2024, Rust ≥ 1.85). Sans Rust installé, tout peut s'exécuter dans Docker :

```bash
# Image d'outillage avec rustfmt et clippy
docker build -t shd-rust-dev - <<'EOF'
FROM rust:1-slim-bookworm
RUN rustup component add rustfmt clippy
EOF

# PostgreSQL de test
docker network create shd-test-net
docker run -d --name shd-test-pg --network shd-test-net -e POSTGRES_PASSWORD=test postgres:17-alpine

# Vérifications (caches cargo dans des volumes nommés)
docker run --rm --network shd-test-net \
  -e DATABASE_URL=postgres://postgres:test@shd-test-pg/postgres \
  -v "$PWD/backend:/app" -v shd-cargo-registry:/usr/local/cargo/registry -v shd-target:/app/target \
  -w /app shd-rust-dev sh -c "cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test"
```

- Les tests d'intégration (`backend/tests/api/` : `common.rs` pour l'application de test et les aides, un fichier par domaine) utilisent `#[sqlx::test]` : une base temporaire est créée par test à partir de `DATABASE_URL`, puis les migrations sont appliquées.
- `cargo test --lib` exécute uniquement les tests unitaires (aucune base requise).
- Les requêtes SQL sont vérifiées à l'exécution (pas de macros `query!`) : aucune base n'est nécessaire pour compiler.
- Nouvelle migration : ajouter `backend/migrations/AAAAMMJJHHMMSS_description.sql`. Ne jamais modifier une migration déjà appliquée.
- Nouvelle donnée de configuration (colonne d'une caméra, d'un équipement, nouvelle table de réglages…) : la reporter dans l'export et l'import (`backend/src/config_transfer/` : structure `…Entry` dans `mod.rs`, `export.rs`, contrôles dans `checks.rs`, `INSERT … ON CONFLICT` dans `apply.rs`), sans quoi elle serait perdue lors d'un import. Les sections de `settings` sont prises en compte automatiquement.

Lancer le backend hors Docker (avec la base du compose exposée temporairement, ou une base locale) :

```bash
cd backend
DATABASE_URL=postgres://... APP_SECRET_KEY=$(openssl rand -hex 32) BIND_ADDR=127.0.0.1:8081 \
  ADMIN_INITIAL_PASSWORD=motdepasse-dev-12c MEDIAMTX_ENABLED=false LOG_FORMAT=pretty cargo run
```

Sous-commandes du binaire : `healthcheck` (utilisé par Docker) et `migrate`.

Copies des vidéos des favoris : dossier `SAVED_VIDEOS_DIR` (`/data/videos` dans l'image Docker, volume `saved-videos` ; hors Docker, un dossier temporaire par défaut).

Détection de mouvement par analyse de l'image et écoute du son du babyphone : le backend lance `ffmpeg` (FFmpeg minimal compilé dans l'image Docker, avec les seuls décodeurs vidéo et audio utiles ; la construction échoue si l'un d'eux manque). Hors Docker, il doit être dans le `PATH` ou désigné par `FFMPEG_PATH`, et le serveur RTSP interne de MediaMTX joignable à `MEDIAMTX_RTSP_URL` (défaut `rtsp://mediamtx:8554`).

Pré-enregistrement vidéo : à la fin de chaque morceau du tampon, MediaMTX interroge le backend à `MEDIAMTX_CALLBACK_URL` (défaut `http://backend:8080`, le nom du service dans le compose). Hors Docker, y mettre une adresse du backend joignable depuis le conteneur MediaMTX (ex. : `http://host.docker.internal:8081`).

## Frontend

```bash
cd frontend
npm ci
npm run dev        # http://localhost:5173, relais vers VITE_BACKEND_URL (défaut http://localhost:8081)
npm run typecheck
npm run lint
npm test
npm run build
```

Variables du serveur de développement : `VITE_BACKEND_URL`, `VITE_MEDIA_URL` (WebRTC MediaMTX), `VITE_HLS_URL`.

## Pont Matter

```bash
cd matter-bridge
npm ci
npm run typecheck
npm test
npm run build
# Contre la stack Docker locale (lit ../.env : jeton, HTTP_PORT, nom, port) :
npm run start:local
# Ou contre un autre backend lancé avec le même MATTER_BRIDGE_TOKEN :
MATTER_BRIDGE_TOKEN=... BACKEND_URL=http://localhost:8080 npm start
```

- `src/model.ts` : traduction des équipements exposés en appareils Matter (fonctions pures, testées) ; `src/bridge.ts` : nœud matter.js (agrégateur, comportements qui relaient les commandes) ; `src/backend.ts` : client des routes `/api/bridge/*` et du canal temps réel.
- Sous Windows ou macOS, le pont démarre et s'appaire depuis la machine de développement elle-même ; en Docker, seul Linux relie le réseau hôte au réseau local. Sous Windows, `npm run windows:install` le lance à l'ouverture de session (`scripts/windows-task.ps1` : tâche planifiée ; `scripts/run-windows.cmd` : boucle de relance sans fenêtre, journal `.matter/pont.log`).
- Le pont n'ouvre son nœud Matter qu'après avoir lu les équipements exposés (présenté vide, il ferait oublier ses appareils aux assistants), puis signale tous ses appareils hors ligne (`reachable`) après 30 s de coupure du canal temps réel.
- Journal au niveau `notice` par défaut ; `MATTER_LOG_LEVEL=debug` détaille les échanges Matter. Supprimer `.matter/` revient à un pont jamais associé.

## Tests de bout en bout

Le dossier `e2e/` lance Playwright contre la vraie stack Docker : nginx, backend, PostgreSQL et MediaMTX, avec la configuration initiale. Le projet Compose `shd-e2e` (`e2e/e2e.env`, valeurs de test versionnées) a ses propres volumes, ses images étiquetées `e2e` et ses ports (`127.0.0.1:18080`, WebRTC `18189/udp`) : il cohabite avec une stack déjà lancée sur la même machine.

```bash
cd e2e
npm ci
# Images « e2e » : construites depuis la copie de travail…
docker compose -p shd-e2e --env-file e2e.env -f ../compose.yaml build backend frontend
# …ou, pour aller vite, copie des images déjà construites :
# docker tag smart-home-dashboard/backend:latest smart-home-dashboard/backend:e2e (idem frontend)
npm run stack:up
E2E_CHANNEL=msedge npm test     # navigateur installé (chrome, msedge) ; sans E2E_CHANNEL : npx playwright install chromium
npm run stack:down              # supprime aussi les volumes du projet shd-e2e
```

- Une session administrateur est ouverte une fois (`tests/auth.setup.ts`) puis réutilisée ; les tests de connexion partent d'un navigateur vierge.
- Les tests s'exécutent l'un après l'autre sur une seule base : un test qui crée une donnée la nomme de façon unique et la supprime.
- Sélecteurs par rôle et nom accessibles (`getByRole`, `getByLabel`), comme le ferait un lecteur d'écran : renommer un bouton ou un titre casse le test correspondant.
- En CI, le job « Bout en bout » reconstruit les images depuis le cache du job « Images Docker » ; en cas d'échec, l'artefact `rapport-bout-en-bout` contient le rapport HTML, les traces (`npx playwright show-trace`) et les journaux des conteneurs.
- Nouveau job de CI : l'ajouter aussi à `REQUIRED_CHECKS` dans `.claude/hooks/garde-fusion.mjs`.

## Organisation du code

| Dossier | Rôle |
|---|---|
| `backend/src/mqtt` | Connexion, reconnexion, abonnements, diagnostic, découverte des capteurs |
| `backend/src/sensors` | Décodage des payloads, registre des capteurs, pipeline de traitement |
| `backend/src/storage` | Connexion, persistance par lots, historique, rétention |
| `backend/src/cameras` | Modèle, validation, client MediaMTX, surveillance, sonde RTSP, détection ONVIF, enregistrements, chronologie des détections |
| `backend/src/devices` | Équipements, liaisons MQTT, volets, prises et commandes |
| `backend/src/comfort` | Conseil d'aération, résumé de nuit et risque de moisissure |
| `backend/src/automation` | Scénarios : définition (`mod.rs`), validation, stockage, évaluation des conditions, moteur et exécution des actions |
| `backend/src/alerts.rs`, `weather.rs`, `energy.rs`, `house.rs`, `floor_plans.rs` | Modules fonctionnels (dont mode de la maison et plans) |
| `backend/src/auth.rs`, `totp.rs` | Comptes, sessions, double authentification |
| `backend/src/api` | Routes HTTP et WebSocket |
| `backend/src/matter.rs` | Pont Matter : jeton, équipements exposés, compte rendu d'état |
| `backend/src/config_transfer` | Export et import de la configuration (fichier JSON, secrets chiffrés par phrase de passe) : format (`mod.rs`), export, import et aperçu, contrôles, application en une transaction |
| `matter-bridge/src` | Service du pont Matter (Node.js, matter.js) |
| `frontend/src/pages` | Une page par rubrique de navigation |
| `frontend/src/features` | Composants métier (lecteur vidéo, graphiques, formulaires) |
| `frontend/src/hooks` | Authentification, thème, temps réel, notifications |

## Ajouter un fournisseur

- **Météo** : implémenter le trait `WeatherProvider` (`backend/src/weather.rs`).
- **Énergie (API fabricant)** : créer un équipement `energy_meter` et alimenter la table `measurements` (même pipeline que MQTT), puis associer les rôles dans les paramètres « énergie ».
- **Notifications** : implémenter le trait `Notifier` (`backend/src/alerts.rs`) et l'enregistrer dans `AppState`.
- **Équipement commandable** : s'inspirer de `devices/shutter.rs` ou `devices/switch.rs` (payloads, interprétation de l'état, logique de confirmation), ajouter une variante à `Controller` et à `DeviceCommand` dans `devices/mod.rs` ; toutes les publications passent par `CommandPublisher`, remplaçable dans les tests.

## Ajouter un style d'affichage

Un style (Geek, Militaire…) est un bloc `[data-style='…']` dans `frontend/src/styles/index.css` :

1. Déclarer **toutes** les variables du bloc Classique visibles dans un aperçu (couleurs, polices, rayons, ombre et décor des cartes, fond de page) : les aperçus du choix de style portent leur propre `data-style` et ne doivent rien hériter de la page. Pour un style clair et sombre, redéfinir les couleurs dans `[data-style='…'][data-theme='dark']`.
2. Vérifier les contrastes (au moins 4,5:1 pour `--ink`, `--ink-2`, `--muted`, `--accent` sur `--surface`, pour `--ink`, `--ink-2`, `--muted` sur `--page` — titre et sous-titre des pages —, `--on-accent` sur `--accent` et `--accent-ink` sur `--accent-soft`).
   Une règle propre au style qui vise `.card` ou un autre élément des aperçus (`[data-style='…'] .card`) s'applique aussi aux aperçus des autres styles affichés sur la page : passer plutôt par les variables du bloc (`--card-decor`, `--card-shadow`…).
3. Déclarer le style dans `themeStyles` (`frontend/src/hooks/useTheme.tsx`), avec sa catégorie (`themeCategories` : Essentiels, Élégance, Informatique et geek, Rétro, Nature et cosmos, Ludiques), à la suite des styles de la même catégorie ; s'il est toujours sombre (`scheme: 'dark'`), l'ajouter aussi à `darkOnly` dans `frontend/public/theme-init.js`.
4. Une police supplémentaire s'installe avec `@fontsource/…` et s'importe dans `frontend/src/main.tsx` (la CSP n'autorise que les polices servies par l'application).

`frontend/tests/styles.test.ts` contrôle les points 1 à 3 : un bloc CSS par style déclaré, une catégorie connue pour chaque style et aucune catégorie vide, la liste `darkOnly` en phase avec `themeStyles`, et les contrastes de chaque style hors Classique, dans chacun de ses modes.

## Dépendances et fusion des PR

- **Dependabot** (`.github/dependabot.yml`) propose chaque lundi une PR par écosystème : Rust, frontend, pont Matter, images des Dockerfiles, images de `compose.yaml` et actions GitHub. Les mises à jour mineures et correctives y sont regroupées ; chaque version majeure arrive seule et se relit (changelog, migrations). Les majeures de PostgreSQL sont ignorées : changer de version majeure demande une sauvegarde puis une restauration (voir le README), pas une simple PR. Les alertes de sécurité ouvrent leurs PR sans attendre le lundi.
- **Pas de protection de `main` côté GitHub** : le dépôt est privé sur l'offre gratuite, l'API de protection répond 403 et `gh pr merge --auto` fusionne sur-le-champ, sans attendre la CI.
- **Garde-fou des sessions Claude Code** : le hook `PreToolUse` de `.claude/settings.json` lance `.claude/hooks/garde-fusion.mjs` avant chaque commande Bash ou PowerShell. Il refuse `gh pr merge` tant que les contrôles du dernier commit de la PR ne sont pas tous verts (les jobs de `REQUIRED_CHECKS` doivent être présents : ajouter un job de CI à cette liste), refuse toujours `--admin` et la fusion par `gh api`, et refuse tout `git push` vers `main`. Il ne s'applique qu'aux sessions démarrées après son arrivée dans la copie de travail. Tests : `node --test .claude/hooks/garde-fusion.test.mjs`.
