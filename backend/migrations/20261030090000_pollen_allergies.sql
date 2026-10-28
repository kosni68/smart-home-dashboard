-- Pollens : pic journalier (grains/m³) par taxon à la localisation météo,
-- conservé pour être rapproché du journal des allergies.
CREATE TABLE pollen_daily (
    day        DATE PRIMARY KEY,
    alder      DOUBLE PRECISION,
    birch      DOUBLE PRECISION,
    grass      DOUBLE PRECISION,
    mugwort    DOUBLE PRECISION,
    olive      DOUBLE PRECISION,
    ragweed    DOUBLE PRECISION,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Journal des allergies : ressenti quotidien, propre à chaque compte.
CREATE TABLE allergy_journal (
    user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    day        DATE NOT NULL,
    severity   SMALLINT NOT NULL CHECK (severity BETWEEN 0 AND 4),
    symptoms   TEXT[] NOT NULL DEFAULT '{}',
    medication BOOLEAN NOT NULL DEFAULT false,
    note       TEXT CHECK (note IS NULL OR length(note) <= 1000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, day)
);
