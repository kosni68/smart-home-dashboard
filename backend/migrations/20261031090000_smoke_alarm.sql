-- Détecteurs de fumée (Shelly Plus Smoke…) : alerte dédiée, qui suit le
-- dernier état rapporté par le détecteur.
ALTER TABLE alert_rules DROP CONSTRAINT alert_rules_kind_check;
ALTER TABLE alert_rules ADD CONSTRAINT alert_rules_kind_check CHECK (kind IN (
    'sensor_stale', 'temperature_low', 'temperature_high', 'measurement_low', 'measurement_high',
    'smoke_alarm', 'camera_down', 'mqtt_down', 'storage_error', 'service_anomaly'
));

-- Règle active d'office, y compris sur une installation existante : critique,
-- immédiate, rappelée toutes les 5 minutes tant qu'elle n'est pas acquittée.
-- Sans effet tant qu'aucun détecteur n'est raccordé.
INSERT INTO alert_rules (id, name, kind, severity, renotify_after_seconds)
VALUES (gen_random_uuid(), 'Fumée détectée', 'smoke_alarm', 'critical', 300);
