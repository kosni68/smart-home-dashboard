#!/bin/sh
# Supervision du broker MQTT intégré. Le backend écrit dans le volume partagé
# /mosquitto/shared :
#   - passwd : comptes (empreintes), présent dans les modes « Interne » et
#     « Mixte » ; absent en mode « Externe », Mosquitto reste alors arrêté ;
#   - bridge.conf : pont vers le broker externe (mode « Mixte »).
# Les changements sont appliqués sans intervention : comptes rechargés à chaud
# (SIGHUP), redémarrage de Mosquitto quand le pont change.
set -u

shared=/mosquitto/shared
run=/tmp/mosquitto
pid=
accounts=
bridge=

umask 077
mkdir -p "$run/conf.d"

checksum() {
    if [ -f "$1" ]; then md5sum <"$1"; else echo absent; fi
}

running() {
    [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null
}

stop_broker() {
    if [ -n "$pid" ]; then
        kill -TERM "$pid" 2>/dev/null
        wait "$pid" 2>/dev/null
        pid=
    fi
}

trap 'stop_broker; exit 0' TERM INT

# « wait » plutôt qu'un simple sleep : un arrêt du conteneur est traité
# immédiatement.
pause() {
    sleep "$1" &
    wait $!
}

while :; do
    new_accounts=$(checksum "$shared/passwd")
    new_bridge=$(checksum "$shared/bridge.conf")
    if [ "$new_accounts" = absent ]; then
        if running; then
            echo "broker MQTT intégré arrêté (mode « Externe »)"
        fi
        stop_broker
    elif ! running || [ "$new_bridge" != "$bridge" ]; then
        if [ -n "$pid" ] && ! running; then
            echo "broker MQTT intégré arrêté de façon inattendue, redémarrage dans 10 s" >&2
            pid=
            pause 10
        fi
        stop_broker
        cp "$shared/passwd" "$run/passwd"
        if [ "$new_bridge" = absent ]; then
            rm -f "$run/conf.d/bridge.conf"
        else
            cp "$shared/bridge.conf" "$run/conf.d/bridge.conf"
        fi
        mosquitto -c /mosquitto/config/mosquitto.conf &
        pid=$!
    elif [ "$new_accounts" != "$accounts" ]; then
        cp "$shared/passwd" "$run/passwd"
        kill -HUP "$pid"
    fi
    accounts=$new_accounts
    bridge=$new_bridge
    pause 2
done
