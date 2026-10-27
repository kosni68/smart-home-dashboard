#!/usr/bin/env sh
# Sauvegarde de la base PostgreSQL (format personnalisé pg_dump).
# Usage : ./deploy/scripts/backup.sh [dossier]   (défaut : ./backups)
set -eu
cd "$(dirname "$0")/../.."
DEST="${1:-backups}"
mkdir -p "$DEST"
FILE="$DEST/smarthome-$(date +%Y-%m-%d_%H%M%S).dump"
# Les identifiants sont lus dans le conteneur (variables POSTGRES_*), jamais affichés.
docker compose exec -T postgres sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --format=custom' > "$FILE"
echo "Sauvegarde créée : $FILE ($(du -h "$FILE" | cut -f1))"
echo "Attention : ce fichier contient l'historique domestique et des secrets chiffrés ; conservez-le en lieu sûr."
