#!/bin/sh
# Sauvegarde automatique : service « backup » de compose.yaml (image PostgreSQL,
# donc pg_dump de la même version que le serveur).
#
# - Base : chaque jour à BACKUP_TIME (heure de TZ), pg_dump dans /backups au
#   format et avec la rotation de deploy/scripts/backup.sh (BACKUP_KEEP
#   sauvegardes conservées, 0 = toutes). Toutes les BACKUP_CHECK_INTERVAL
#   secondes, le service vérifie que la dernière sauvegarde date d'après la
#   dernière échéance : une échéance manquée (machine éteinte, Docker arrêté)
#   est rattrapée dès qu'il tourne de nouveau. Une sauvegarde faite à la main
#   avec backup.sh dans le même dossier compte aussi.
# - Vidéos des favoris (volume saved-videos, monté en lecture seule) : copiées
#   dans /backups/videos à chaque vérification si BACKUP_VIDEOS=true. Une copie
#   dont le favori a été retiré passe dans /backups/videos-retirees, où elle
#   reste BACKUP_KEEP jours : une base restaurée de cette période la retrouve.
#
# Usage : sauvegarde-auto.sh [boucle]       boucle du service (par défaut)
#         sauvegarde-auto.sh maintenant      une sauvegarde immédiate
#         sauvegarde-auto.sh etat            0 si aucune échéance n'est en retard
#         sauvegarde-auto.sh restaurer-videos
#             copie les vidéos de /backups/videos et /backups/videos-retirees
#             dans /data/videos (utilisé par deploy/scripts/restore.*)
set -u

DEST=/backups
VIDEOS_SRC=/data/videos
VIDEOS=$DEST/videos
RETIREES=$DEST/videos-retirees
LOCK=/tmp/sauvegarde-auto.lock
TIME="${BACKUP_TIME:-03:30}"
KEEP="${BACKUP_KEEP:-14}"
INTERVAL="${BACKUP_CHECK_INTERVAL:-300}"
# Le backend (image distroless « nonroot ») doit pouvoir lire et effacer les
# vidéos remises en place.
BACKEND_UID=65532

log() { echo "$(date '+%Y-%m-%d %H:%M:%S') $*"; }
fail() { log "ERREUR : $*" >&2; exit 2; }

case "$TIME" in
    [01][0-9]:[0-5][0-9] | 2[0-3]:[0-5][0-9]) ;;
    *) fail "BACKUP_TIME invalide : « $TIME » (attendu HH:MM, par exemple 03:30)" ;;
esac
case "$KEEP" in '' | *[!0-9]*) fail "BACKUP_KEEP invalide : « $KEEP »" ;; esac
case "$INTERVAL" in '' | *[!0-9]* | 0) fail "BACKUP_CHECK_INTERVAL invalide : « $INTERVAL »" ;; esac

DUMP_PATTERN='^smarthome-[0-9]{4}-[0-9]{2}-[0-9]{2}_[0-9]{6}\.dump$'

# Heure de la dernière sauvegarde (d'après le nom du fichier), 0 s'il n'y en a pas.
latest_dump() {
    name=$(ls "$DEST" 2>/dev/null | grep -E "$DUMP_PATTERN" | sort -r | head -n 1)
    [ -n "$name" ] || { echo 0; return; }
    stamp=${name#smarthome-}
    stamp=${stamp%.dump}
    day=${stamp%_*}
    hms=${stamp#*_}
    date -d "$day ${hms%????}:$(echo "$hms" | cut -c3-4):${hms#????}" +%s 2>/dev/null || echo 0
}

# Dernière échéance passée : aujourd'hui à BACKUP_TIME, sinon hier.
last_slot() {
    now=$(date +%s)
    slot=$(date -d "$(date +%Y-%m-%d) $TIME" +%s)
    if [ "$now" -lt "$slot" ]; then
        # Veille calculée depuis minuit (un jour de changement d'heure dure 23 ou 25 h).
        yesterday=$(date -d "@$(($(date -d "$(date +%Y-%m-%d) 00:00" +%s) - 3600))" +%Y-%m-%d)
        slot=$(date -d "$yesterday $TIME" +%s)
    fi
    echo "$slot"
}

dump() {
    mkdir -p "$DEST" || { log "ERREUR : dossier $DEST inaccessible"; return 1; }
    file="$DEST/smarthome-$(date +%Y-%m-%d_%H%M%S).dump"
    # Fichier temporaire : une sauvegarde interrompue n'est jamais prise pour une
    # sauvegarde valide, ni comptée dans la rotation.
    tmp="$file.partial"
    if pg_dump --format=custom -f "$tmp" && [ -s "$tmp" ] && mv "$tmp" "$file"; then
        log "Sauvegarde créée : ${file#"$DEST"/} ($(du -h "$file" | cut -f1))"
    else
        rm -f "$tmp"
        log "ERREUR : sauvegarde de la base en échec, nouvel essai dans $INTERVAL s"
        return 1
    fi
    # Rotation, après une sauvegarde réussie uniquement, et sur les seuls fichiers
    # horodatés de ce script et de backup.sh (renommer un fichier le garde).
    if [ "$KEEP" -gt 0 ]; then
        ls "$DEST" | grep -E "$DUMP_PATTERN" | sort -r | tail -n +"$((KEEP + 1))" |
            while read -r old; do
                rm -f "$DEST/$old" && log "Ancienne sauvegarde supprimée : $old"
            done
    fi
}

sync_videos() {
    [ "${BACKUP_VIDEOS:-true}" = true ] || return 0
    [ -d "$VIDEOS_SRC" ] || return 0
    mkdir -p "$VIDEOS" "$RETIREES" || { log "ERREUR : dossier $VIDEOS inaccessible"; return 1; }
    status=0
    for src in "$VIDEOS_SRC"/*.mp4; do
        [ -f "$src" ] || continue
        name=${src##*/}
        [ -f "$VIDEOS/$name" ] && continue
        if [ -f "$RETIREES/$name" ]; then
            mv "$RETIREES/$name" "$VIDEOS/$name" && log "Vidéo de nouveau en favori : $name"
        elif cp -p "$src" "$VIDEOS/$name.partial" && mv "$VIDEOS/$name.partial" "$VIDEOS/$name"; then
            log "Vidéo d'un favori copiée : $name ($(du -h "$VIDEOS/$name" | cut -f1))"
        else
            rm -f "$VIDEOS/$name.partial"
            log "ERREUR : vidéo $name non copiée"
            status=1
        fi
    done
    for copy in "$VIDEOS"/*.mp4; do
        [ -f "$copy" ] || continue
        name=${copy##*/}
        [ -f "$VIDEOS_SRC/$name" ] && continue
        # La date de modification marque le retrait, point de départ du délai.
        mv "$copy" "$RETIREES/$name" && touch "$RETIREES/$name" &&
            log "Vidéo retirée des favoris, gardée $KEEP jours : $name"
    done
    if [ "$KEEP" -gt 0 ]; then
        find "$RETIREES" -maxdepth 1 -name '*.mp4' -mtime +"$KEEP" | while read -r old; do
            rm -f "$old" && log "Copie retirée effacée : ${old##*/}"
        done
    fi
    rm -f "$VIDEOS"/*.partial
    return $status
}

# Un seul passage à la fois (boucle du service et « maintenant » lancé à la main).
locked() {
    (
        flock 9 || exit 1
        "$@"
    ) 9>"$LOCK"
}

check_once() {
    if [ "$(latest_dump)" -lt "$(last_slot)" ]; then dump; fi
    sync_videos
}

now_once() {
    dump
    d=$?
    sync_videos
    v=$?
    [ "$d" -eq 0 ] && [ "$v" -eq 0 ]
}

case "${1:-boucle}" in
    maintenant)
        locked now_once
        exit $?
        ;;
    etat)
        [ "${BACKUP_ENABLED:-true}" = true ] || exit 0
        # Une heure de marge après l'échéance : le temps de la vérification suivante.
        late=$(($(date +%s) - $(last_slot)))
        [ "$(latest_dump)" -ge "$(last_slot)" ] || [ "$late" -lt 3600 ] || {
            echo "Dernière sauvegarde antérieure à l'échéance de $TIME"
            exit 1
        }
        exit 0
        ;;
    restaurer-videos)
        count=0
        for src in "$VIDEOS"/*.mp4 "$RETIREES"/*.mp4; do
            [ -f "$src" ] || continue
            name=${src##*/}
            [ -f "$VIDEOS_SRC/$name" ] && continue
            tmp="$VIDEOS_SRC/$name.restauration"
            cp "$src" "$tmp" && chown "$BACKEND_UID:$BACKEND_UID" "$tmp" &&
                chmod 644 "$tmp" && mv "$tmp" "$VIDEOS_SRC/$name" ||
                fail "vidéo $name non restaurée"
            count=$((count + 1))
        done
        echo "$count vidéo(s) des favoris remise(s) en place."
        exit 0
        ;;
    boucle) ;;
    *)
        echo "Usage : $0 [boucle | maintenant | etat | restaurer-videos]" >&2
        exit 2
        ;;
esac

# Arrêt immédiat sur « docker compose stop » (le shell est le processus 1).
trap 'log "Arrêt du service de sauvegarde."; exit 0' TERM INT

if [ "${BACKUP_ENABLED:-true}" != true ]; then
    log "Sauvegarde automatique désactivée (BACKUP_ENABLED=${BACKUP_ENABLED:-})."
    while :; do
        sleep 3600 &
        wait $!
    done
fi

log "Sauvegarde automatique : base chaque jour à $TIME ($KEEP conservées), vidéos des favoris : ${BACKUP_VIDEOS:-true}."
# Restes d'une sauvegarde interrompue par un arrêt (au moins une heure d'âge :
# une sauvegarde manuelle peut être en cours).
find "$DEST" -maxdepth 1 -name 'smarthome-*.dump.partial' -mmin +60 -exec rm -f {} \; 2>/dev/null
while :; do
    locked check_once
    sleep "$INTERVAL" &
    wait $!
done
