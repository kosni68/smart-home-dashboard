#!/usr/bin/env sh
# Sauvegarde de la base PostgreSQL (format personnalisé pg_dump), puis
# suppression des sauvegardes les plus anciennes.
# Usage : ./deploy/scripts/backup.sh [dossier] [nombre à conserver]
#   dossier             défaut : ./backups
#   nombre à conserver  défaut : $BACKUP_KEEP, sinon 14 ; 0 = tout conserver
set -eu
cd "$(dirname "$0")/../.."
DEST="${1:-backups}"
KEEP="${2:-${BACKUP_KEEP:-14}}"
case "$KEEP" in
    '' | *[!0-9]*) echo "Nombre de sauvegardes à conserver invalide : $KEEP" >&2; exit 1 ;;
esac
mkdir -p "$DEST"
FILE="$DEST/smarthome-$(date +%Y-%m-%d_%H%M%S).dump"
# Écriture dans un fichier temporaire : une sauvegarde interrompue n'est jamais
# prise pour une sauvegarde valide, ni comptée dans la rotation.
TMP="$FILE.partial"
trap 'rm -f "$TMP"' EXIT
# Les identifiants sont lus dans le conteneur (variables POSTGRES_*), jamais affichés.
docker compose exec -T postgres sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --format=custom' > "$TMP"
[ -s "$TMP" ] || { echo "Sauvegarde vide : abandon." >&2; exit 1; }
mv "$TMP" "$FILE"
trap - EXIT
echo "Sauvegarde créée : $FILE ($(du -h "$FILE" | cut -f1))"
echo "Attention : ce fichier contient l'historique domestique et des secrets chiffrés ; conservez-le en lieu sûr."

# Rotation, après une sauvegarde réussie uniquement : seuls les fichiers créés
# par ce script sont concernés (noms horodatés, du plus récent au plus ancien).
if [ "$KEEP" -gt 0 ]; then
    ls "$DEST" | grep -E '^smarthome-[0-9]{4}-[0-9]{2}-[0-9]{2}_[0-9]{6}\.dump$' | sort -r | tail -n +"$((KEEP + 1))" |
        while read -r old; do
            rm -f "$DEST/$old"
            echo "Ancienne sauvegarde supprimée : $DEST/$old"
        done
fi
