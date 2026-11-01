#!/bin/sh
# Démarrage du broker MQTT intégré : génère le fichier de mots de passe à
# partir des comptes de .env, puis lance Mosquitto.
#   - MQTT_USERNAME / MQTT_PASSWORD : compte du tableau de bord (obligatoire) ;
#   - MQTT_DEVICES_USERNAME / MQTT_DEVICES_PASSWORD : compte des modules
#     (Shelly, Tasmota, Zigbee2MQTT...), facultatif.
set -eu

passwd_file=/tmp/mosquitto-passwd

fail() {
    echo "broker MQTT intégré : $1" >&2
    exit 1
}

[ -n "${MQTT_USERNAME:-}" ] && [ -n "${MQTT_PASSWORD:-}" ] ||
    fail "définissez MQTT_USERNAME et MQTT_PASSWORD dans .env"

# Fichier recréé à chaque démarrage (-c refuse un fichier existant, conservé
# lors d'un redémarrage du conteneur). « -b » plutôt que « -U » : -U tronque
# les mots de passe au premier « : ».
umask 077
rm -f "$passwd_file"
mosquitto_passwd -c -b "$passwd_file" "$MQTT_USERNAME" "$MQTT_PASSWORD"
if [ -n "${MQTT_DEVICES_USERNAME:-}" ]; then
    [ -n "${MQTT_DEVICES_PASSWORD:-}" ] || fail "définissez MQTT_DEVICES_PASSWORD dans .env"
    [ "$MQTT_DEVICES_USERNAME" != "$MQTT_USERNAME" ] ||
        fail "MQTT_DEVICES_USERNAME doit différer de MQTT_USERNAME"
    mosquitto_passwd -b "$passwd_file" "$MQTT_DEVICES_USERNAME" "$MQTT_DEVICES_PASSWORD"
fi

exec mosquitto -c /mosquitto/config/mosquitto.conf
