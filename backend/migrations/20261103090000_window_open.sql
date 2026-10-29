-- Fenêtre ouverte probable : chute rapide de la température d'une pièce
-- (seuil : chute en °C sur 15 minutes au plus).
ALTER TABLE alert_rules DROP CONSTRAINT alert_rules_kind_check;
ALTER TABLE alert_rules ADD CONSTRAINT alert_rules_kind_check CHECK (kind IN (
    'sensor_stale', 'temperature_low', 'temperature_high', 'measurement_low', 'measurement_high',
    'smoke_alarm', 'window_open', 'camera_down', 'mqtt_down', 'storage_error', 'service_anomaly'
));

-- Règle active d'office, y compris sur une installation existante : chute de
-- 1 °C, rappel toutes les 10 minutes (« pensez à refermer ») tant que la
-- fenêtre n'est pas refermée ou l'alerte acquittée.
INSERT INTO alert_rules (id, name, kind, threshold, severity, renotify_after_seconds)
VALUES (gen_random_uuid(), 'Fenêtre ouverte probable', 'window_open', 1.0, 'warning', 600);
