-- Détection de mouvement par analyse de l'image, pour les caméras sans
-- événements ONVIF : sensibilité de 1 (peu sensible) à 100.
ALTER TABLE cameras
    ADD COLUMN motion_detection BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN motion_sensitivity INTEGER NOT NULL DEFAULT 50 CHECK (motion_sensitivity BETWEEN 1 AND 100);
