-- Événements des caméras (ONVIF) : détection de mouvement et de personne,
-- photo instantanée jointe aux notifications.
ALTER TABLE cameras
    ADD COLUMN onvif_enabled BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN onvif_port INTEGER NOT NULL DEFAULT 80 CHECK (onvif_port BETWEEN 1 AND 65535);
