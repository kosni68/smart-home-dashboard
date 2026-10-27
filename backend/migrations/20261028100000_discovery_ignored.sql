-- Capteurs découverts écartés par un administrateur (clé opaque calculée
-- d'après la source de la découverte) : ils ne sont plus proposés.
CREATE TABLE discovery_ignored (
    key        TEXT PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
