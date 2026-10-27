-- Schéma initial du Smart Home Dashboard.
-- Toutes les dates sont stockées en UTC (TIMESTAMPTZ).

-- ---------------------------------------------------------------------------
-- Comptes et sessions
-- ---------------------------------------------------------------------------
CREATE TABLE users (
    id            UUID PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE CHECK (length(username) BETWEEN 3 AND 64),
    password_hash TEXT NOT NULL,
    role          TEXT NOT NULL CHECK (role IN ('admin', 'viewer')),
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_login_at TIMESTAMPTZ
);

-- Seul le condensat SHA-256 du jeton de session est stocké.
CREATE TABLE sessions (
    id           UUID PRIMARY KEY,
    user_id      UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token_hash   TEXT NOT NULL UNIQUE,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at   TIMESTAMPTZ NOT NULL,
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_agent   TEXT,
    ip           TEXT
);
CREATE INDEX sessions_user_idx ON sessions (user_id);
CREATE INDEX sessions_expires_idx ON sessions (expires_at);

-- ---------------------------------------------------------------------------
-- Paramètres et secrets
-- ---------------------------------------------------------------------------
CREATE TABLE settings (
    key        TEXT PRIMARY KEY,
    value      JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Secrets chiffrés (ChaCha20-Poly1305, clé dérivée de APP_SECRET_KEY).
CREATE TABLE secrets (
    key        TEXT PRIMARY KEY,
    nonce      BYTEA NOT NULL,
    ciphertext BYTEA NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------------
-- Pièces, équipements et liaisons MQTT
-- ---------------------------------------------------------------------------
CREATE TABLE rooms (
    id         UUID PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 80),
    icon       TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE devices (
    id           UUID PRIMARY KEY,
    room_id      UUID REFERENCES rooms (id) ON DELETE SET NULL,
    name         TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    kind         TEXT NOT NULL CHECK (kind IN ('sensor', 'shutter', 'switch', 'energy_meter', 'other')),
    enabled      BOOLEAN NOT NULL DEFAULT TRUE,
    capabilities JSONB NOT NULL DEFAULT '{}'::jsonb,
    config       JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX devices_room_idx ON devices (room_id);
CREATE INDEX devices_kind_idx ON devices (kind);

-- Une liaison associe un topic (ou un filtre) MQTT à un équipement et décrit
-- comment interpréter les messages reçus.
CREATE TABLE mqtt_bindings (
    id                    UUID PRIMARY KEY,
    device_id             UUID NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    topic                 TEXT NOT NULL CHECK (length(topic) BETWEEN 1 AND 512),
    include_subtopics     BOOLEAN NOT NULL DEFAULT FALSE,
    enabled               BOOLEAN NOT NULL DEFAULT TRUE,
    decoder               JSONB NOT NULL,
    stale_after_seconds   INTEGER NOT NULL DEFAULT 7200 CHECK (stale_after_seconds > 0),
    offline_after_seconds INTEGER NOT NULL DEFAULT 21600,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (offline_after_seconds >= stale_after_seconds)
);
CREATE INDEX mqtt_bindings_device_idx ON mqtt_bindings (device_id);

-- ---------------------------------------------------------------------------
-- Mesures
-- ---------------------------------------------------------------------------
-- La clé primaire (device_id, kind, ts) sert à la fois d'index pour les
-- requêtes d'historique et de déduplication (messages rejoués).
CREATE TABLE measurements (
    device_id   UUID NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    ts          TIMESTAMPTZ NOT NULL,
    value       DOUBLE PRECISION NOT NULL,
    unit        TEXT NOT NULL,
    binding_id  UUID,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (device_id, kind, ts)
);
CREATE INDEX measurements_ts_brin ON measurements USING BRIN (ts);

-- Agrégats horaires conservés plus longtemps que les mesures brutes.
CREATE TABLE measurements_hourly (
    device_id    UUID NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    kind         TEXT NOT NULL,
    bucket       TIMESTAMPTZ NOT NULL,
    avg_value    DOUBLE PRECISION NOT NULL,
    min_value    DOUBLE PRECISION NOT NULL,
    max_value    DOUBLE PRECISION NOT NULL,
    sample_count INTEGER NOT NULL,
    unit         TEXT NOT NULL,
    PRIMARY KEY (device_id, kind, bucket)
);

-- ---------------------------------------------------------------------------
-- Caméras
-- ---------------------------------------------------------------------------
-- Les URL sont stockées SANS identifiants ; ceux-ci sont chiffrés dans la
-- table secrets sous la clé « camera:<id> ».
CREATE TABLE cameras (
    id            UUID PRIMARY KEY,
    name          TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    location      TEXT,
    room_id       UUID REFERENCES rooms (id) ON DELETE SET NULL,
    stream_url    TEXT NOT NULL,
    substream_url TEXT,
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    protocol      TEXT NOT NULL DEFAULT 'auto' CHECK (protocol IN ('auto', 'webrtc', 'hls')),
    transcode     TEXT NOT NULL DEFAULT 'none' CHECK (transcode IN ('none', 'h264_720p', 'h264_1080p')),
    always_on     BOOLEAN NOT NULL DEFAULT FALSE,
    sort_order    INTEGER NOT NULL DEFAULT 0,
    path_name     TEXT NOT NULL UNIQUE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------------
-- Équipements commandables
-- ---------------------------------------------------------------------------
CREATE TABLE device_commands (
    id           UUID PRIMARY KEY,
    device_id    UUID NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    command      TEXT NOT NULL,
    value        DOUBLE PRECISION,
    status       TEXT NOT NULL CHECK (status IN ('pending', 'sent', 'confirmed', 'timeout', 'failed', 'rejected', 'unconfirmable')),
    source       TEXT NOT NULL,
    error        TEXT,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    sent_at      TIMESTAMPTZ,
    confirmed_at TIMESTAMPTZ
);
CREATE INDEX device_commands_device_idx ON device_commands (device_id, requested_at DESC);

-- Dernier état RÉELLEMENT rapporté par l'équipement (distinct de la dernière
-- commande envoyée).
CREATE TABLE device_states (
    device_id   UUID PRIMARY KEY REFERENCES devices (id) ON DELETE CASCADE,
    state       TEXT,
    position    DOUBLE PRECISION,
    reported_at TIMESTAMPTZ NOT NULL
);

-- ---------------------------------------------------------------------------
-- Journal d'événements
-- ---------------------------------------------------------------------------
CREATE TABLE events (
    id        BIGSERIAL PRIMARY KEY,
    ts        TIMESTAMPTZ NOT NULL DEFAULT now(),
    category  TEXT NOT NULL,
    severity  TEXT NOT NULL CHECK (severity IN ('debug', 'info', 'warning', 'error', 'critical')),
    source    TEXT NOT NULL,
    device_id UUID,
    camera_id UUID,
    message   TEXT NOT NULL,
    details   JSONB
);
CREATE INDEX events_ts_idx ON events (ts DESC);
CREATE INDEX events_category_ts_idx ON events (category, ts DESC);
CREATE INDEX events_device_ts_idx ON events (device_id, ts DESC) WHERE device_id IS NOT NULL;

-- ---------------------------------------------------------------------------
-- Alertes
-- ---------------------------------------------------------------------------
CREATE TABLE alert_rules (
    id                     UUID PRIMARY KEY,
    name                   TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    kind                   TEXT NOT NULL CHECK (kind IN ('sensor_stale', 'temperature_low', 'temperature_high', 'camera_down', 'mqtt_down', 'storage_error', 'service_anomaly')),
    enabled                BOOLEAN NOT NULL DEFAULT TRUE,
    device_id              UUID REFERENCES devices (id) ON DELETE CASCADE,
    camera_id              UUID REFERENCES cameras (id) ON DELETE CASCADE,
    threshold              DOUBLE PRECISION,
    delay_seconds          INTEGER NOT NULL DEFAULT 0 CHECK (delay_seconds BETWEEN 0 AND 86400),
    severity               TEXT NOT NULL DEFAULT 'warning' CHECK (severity IN ('info', 'warning', 'error', 'critical')),
    renotify_after_seconds INTEGER NOT NULL DEFAULT 0 CHECK (renotify_after_seconds >= 0),
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE alerts (
    id                 UUID PRIMARY KEY,
    rule_id            UUID REFERENCES alert_rules (id) ON DELETE SET NULL,
    dedup_key          TEXT NOT NULL,
    kind               TEXT NOT NULL,
    severity           TEXT NOT NULL,
    source             TEXT NOT NULL,
    device_id          UUID,
    camera_id          UUID,
    message            TEXT NOT NULL,
    value              DOUBLE PRECISION,
    started_at         TIMESTAMPTZ NOT NULL,
    last_seen_at       TIMESTAMPTZ NOT NULL,
    resolved_at        TIMESTAMPTZ,
    acknowledged_at    TIMESTAMPTZ,
    acknowledged_by    TEXT,
    notification_count INTEGER NOT NULL DEFAULT 0,
    last_notified_at   TIMESTAMPTZ
);
-- Une seule alerte active par clé de déduplication.
CREATE UNIQUE INDEX alerts_active_dedup_idx ON alerts (dedup_key) WHERE resolved_at IS NULL;
CREATE INDEX alerts_started_idx ON alerts (started_at DESC);

-- ---------------------------------------------------------------------------
-- Automatisations
-- ---------------------------------------------------------------------------
CREATE TABLE automation_rules (
    id                   UUID PRIMARY KEY,
    name                 TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    description          TEXT,
    enabled              BOOLEAN NOT NULL DEFAULT FALSE,
    definition           JSONB NOT NULL,
    min_interval_seconds INTEGER NOT NULL DEFAULT 300 CHECK (min_interval_seconds >= 10),
    last_run_at          TIMESTAMPTZ,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE automation_runs (
    id           BIGSERIAL PRIMARY KEY,
    rule_id      UUID NOT NULL REFERENCES automation_rules (id) ON DELETE CASCADE,
    started_at   TIMESTAMPTZ NOT NULL,
    finished_at  TIMESTAMPTZ,
    status       TEXT NOT NULL CHECK (status IN ('success', 'partial', 'skipped', 'failed', 'blocked')),
    trigger_info JSONB,
    result       JSONB,
    error        TEXT
);
CREATE INDEX automation_runs_rule_idx ON automation_runs (rule_id, started_at DESC);

-- ---------------------------------------------------------------------------
-- Cache des fournisseurs externes
-- ---------------------------------------------------------------------------
CREATE TABLE weather_cache (
    provider   TEXT PRIMARY KEY,
    location   JSONB NOT NULL,
    payload    JSONB NOT NULL,
    fetched_at TIMESTAMPTZ NOT NULL
);
