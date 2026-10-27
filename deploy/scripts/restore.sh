#!/usr/bin/env sh
# Restauration d'une sauvegarde créée par backup.sh.
# Usage : ./deploy/scripts/restore.sh backups/smarthome-AAAA-MM-JJ_HHMMSS.dump
# ATTENTION : remplace le contenu actuel de la base.
set -eu
cd "$(dirname "$0")/../.."
FILE="${1:?usage : restore.sh <fichier.dump>}"
[ -f "$FILE" ] || { echo "Fichier introuvable : $FILE" >&2; exit 1; }
printf "La base actuelle va être remplacée par %s. Continuer ? [o/N] " "$FILE"
read -r answer
[ "$answer" = "o" ] || [ "$answer" = "O" ] || { echo "Annulé."; exit 0; }
docker compose stop backend
docker compose exec -T postgres sh -c 'pg_restore -U "$POSTGRES_USER" -d "$POSTGRES_DB" --clean --if-exists --no-owner' < "$FILE"
docker compose start backend
echo "Restauration terminée. La clé APP_SECRET_KEY doit être celle utilisée lors de la sauvegarde pour relire les secrets chiffrés."
