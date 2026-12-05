-- Suivi de position des téléphones (application Android du dossier
-- `android/`). Chaque téléphone envoie ses relevés GPS avec un jeton qui lui
-- est propre : seul son condensat SHA-256 est conservé, le jeton n'est
-- affiché qu'une fois, à la création ou au renouvellement.
CREATE TABLE location_trackers (
    id           UUID PRIMARY KEY,
    name         TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    token_hash   TEXT NOT NULL UNIQUE,
    -- Désactivé : les envois du téléphone sont refusés, l'historique reste.
    enabled      BOOLEAN NOT NULL DEFAULT TRUE,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Dernier envoi accepté et version de l'application à ce moment-là.
    last_seen_at TIMESTAMPTZ,
    app_version  TEXT
);

-- Relevés GPS. La clé (téléphone, instant du relevé) rend les renvois sans
-- effet : l'application renvoie un lot tant qu'elle n'a pas reçu de réponse.
CREATE TABLE location_points (
    tracker_id  UUID NOT NULL REFERENCES location_trackers (id) ON DELETE CASCADE,
    -- Instant du relevé GPS (horloge du téléphone), et non de sa réception.
    recorded_at TIMESTAMPTZ NOT NULL,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    latitude    DOUBLE PRECISION NOT NULL CHECK (latitude BETWEEN -90 AND 90),
    longitude   DOUBLE PRECISION NOT NULL CHECK (longitude BETWEEN -180 AND 180),
    -- Mètres au-dessus de l'ellipsoïde WGS 84.
    altitude    DOUBLE PRECISION,
    -- Mètres par seconde.
    speed       DOUBLE PRECISION CHECK (speed >= 0),
    -- Cap en degrés (0 = nord).
    bearing     DOUBLE PRECISION CHECK (bearing >= 0 AND bearing <= 360),
    -- Rayon d'incertitude horizontale en mètres (68 %).
    accuracy    DOUBLE PRECISION CHECK (accuracy >= 0),
    -- Charge de la batterie du téléphone, en pourcentage.
    battery     SMALLINT CHECK (battery BETWEEN 0 AND 100),
    PRIMARY KEY (tracker_id, recorded_at)
);

-- Purge selon la durée de conservation.
CREATE INDEX location_points_recorded_at_idx ON location_points (recorded_at);
