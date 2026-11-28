#!/usr/bin/env sh
# Restauration d'une sauvegarde créée par backup.sh ou par le service « backup ».
# Usage : ./deploy/scripts/restore.sh backups/smarthome-AAAA-MM-JJ_HHMMSS.dump
# ATTENTION : remplace le contenu actuel de la base.
# Les vidéos des favoris copiées par le service « backup » (dossiers videos et
# videos-retirees à côté du fichier) sont remises en place ; le backend efface
# ensuite celles que la base restaurée ne connaît pas.
set -eu
cd "$(dirname "$0")/../.."
FILE="${1:?usage : restore.sh <fichier.dump>}"
[ -f "$FILE" ] || { echo "Fichier introuvable : $FILE" >&2; exit 1; }
# Chemin absolu lisible par Docker (sous Git Bash pour Windows : C:/…, pas /c/…).
abs_dir() { (cd "$1" && { pwd -W 2>/dev/null || pwd; }); }
DIR=$(abs_dir "$(dirname "$FILE")")
ROOT=$(abs_dir .)
printf "La base actuelle va être remplacée par %s. Continuer ? [o/N] " "$FILE"
read -r answer
[ "$answer" = "o" ] || [ "$answer" = "O" ] || { echo "Annulé."; exit 0; }

# Sauvegarde automatique arrêtée aussi : une sauvegarde de la base en cours de
# restauration remplacerait une bonne sauvegarde dans la rotation.
docker compose stop backup backend
docker compose exec -T postgres sh -c 'pg_restore -U "$POSTGRES_USER" -d "$POSTGRES_DB" --clean --if-exists --no-owner' < "$FILE"

has_videos=false
for f in "$DIR"/videos/*.mp4 "$DIR"/videos-retirees/*.mp4; do
    [ -f "$f" ] && { has_videos=true; break; }
done
if [ "$has_videos" = true ]; then
    # Volume des vidéos monté depuis le conteneur du backend (arrêté) ; même
    # image que le service « backup ». MSYS_NO_PATHCONV : Git Bash ne doit pas
    # réécrire les chemins du conteneur.
    MSYS_NO_PATHCONV=1 docker run --rm --volumes-from "$(docker compose ps -aq backend)" \
        -v "$DIR:/backups:ro" -v "$ROOT/deploy/backup/sauvegarde-auto.sh:/sauvegarde-auto.sh:ro" \
        --entrypoint sh postgres:17-alpine /sauvegarde-auto.sh restaurer-videos
fi

docker compose start backend
docker compose start backup 2>/dev/null || echo "Service backup absent : lancez « docker compose up -d » pour la sauvegarde automatique."
echo "Restauration terminée. La clé APP_SECRET_KEY doit être celle utilisée lors de la sauvegarde pour relire les secrets chiffrés."
