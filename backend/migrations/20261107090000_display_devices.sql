-- Personnalisation de chaque appareil d'affichage (navigateur, tablette
-- murale, application installée) : thème, dispositions des blocs,
-- préférences du kiosque... L'identifiant est tiré au hasard par le
-- navigateur ; les préférences sont des valeurs texte rangées sous les clés
-- du stockage du navigateur (`shd-…`), opaques pour le serveur.
CREATE TABLE display_devices (
    id           UUID PRIMARY KEY,
    name         TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    user_agent   TEXT,
    prefs        JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
