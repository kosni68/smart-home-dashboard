-- Détections mises en favoris : conservées (avec leur photo) au-delà de la
-- durée de conservation des enregistrements.
ALTER TABLE camera_detections ADD COLUMN favorite BOOLEAN NOT NULL DEFAULT false;
CREATE INDEX camera_detections_favorite_idx ON camera_detections (started_at DESC) WHERE favorite;
