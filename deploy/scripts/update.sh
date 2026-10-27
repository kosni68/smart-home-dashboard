#!/usr/bin/env sh
# Mise à jour : sauvegarde, récupération du code, reconstruction et redémarrage.
# Les données (volume postgres-data) sont conservées ; les migrations sont
# appliquées automatiquement au démarrage du backend.
set -eu
cd "$(dirname "$0")/../.."
./deploy/scripts/backup.sh
git pull --ff-only
docker compose build --pull
docker compose up -d
docker compose ps
echo "Mise à jour terminée. Vérifiez la page « Santé du système »."
