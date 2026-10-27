-- Alertes sur n'importe quel type de mesure (batterie, humidité, CO₂...)
-- et hystérésis des seuils.
ALTER TABLE alert_rules DROP CONSTRAINT alert_rules_kind_check;
ALTER TABLE alert_rules ADD CONSTRAINT alert_rules_kind_check CHECK (kind IN (
    'sensor_stale', 'temperature_low', 'temperature_high', 'measurement_low', 'measurement_high',
    'camera_down', 'mqtt_down', 'storage_error', 'service_anomaly'
));
ALTER TABLE alert_rules ADD COLUMN measurement_kind TEXT CHECK (measurement_kind IS NULL OR length(measurement_kind) BETWEEN 1 AND 64);
ALTER TABLE alert_rules ADD COLUMN hysteresis DOUBLE PRECISION CHECK (hysteresis IS NULL OR hysteresis >= 0);

-- ---------------------------------------------------------------------------
-- Enregistrements vidéo sur événement. Les fichiers sont conservés par la
-- passerelle vidéo (MediaMTX) ; cette table en garde l'index et l'origine.
-- ---------------------------------------------------------------------------
CREATE TABLE recordings (
    id         UUID PRIMARY KEY,
    camera_id  UUID REFERENCES cameras (id) ON DELETE CASCADE,
    path_name  TEXT NOT NULL,
    started_at TIMESTAMPTZ NOT NULL,
    ends_at    TIMESTAMPTZ NOT NULL,
    stopped_at TIMESTAMPTZ,
    status     TEXT NOT NULL CHECK (status IN ('recording', 'completed', 'failed', 'interrupted')),
    reason     TEXT NOT NULL CHECK (length(reason) BETWEEN 1 AND 200),
    source     TEXT NOT NULL,
    error      TEXT
);
CREATE INDEX recordings_camera_idx ON recordings (camera_id, started_at DESC);
CREATE INDEX recordings_started_idx ON recordings (started_at DESC);
