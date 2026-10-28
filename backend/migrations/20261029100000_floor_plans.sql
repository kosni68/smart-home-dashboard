-- Plans de la maison (un par niveau) : image PNG, JPEG ou WebP et emplacement
-- des équipements et caméras, en fraction de la largeur et de la hauteur de
-- l'image (0 à 1).
CREATE TABLE floor_plans (
    id         UUID PRIMARY KEY,
    name       TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    sort_order INTEGER NOT NULL DEFAULT 0,
    items      JSONB NOT NULL DEFAULT '[]'::jsonb,
    image      BYTEA,
    image_type TEXT CHECK (image_type IN ('image/png', 'image/jpeg', 'image/webp')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
