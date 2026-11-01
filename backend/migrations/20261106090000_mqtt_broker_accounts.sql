-- Comptes des modules sur le broker MQTT intégré (Configuration › MQTT) :
-- seule l'empreinte du mot de passe est conservée, au format de
-- mosquitto_passwd, recopiée telle quelle dans le fichier lu par Mosquitto.
CREATE TABLE mqtt_broker_accounts (
    username TEXT PRIMARY KEY,
    password_hash TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
