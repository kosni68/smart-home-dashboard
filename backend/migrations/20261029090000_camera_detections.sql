-- Chronologie des détections des caméras (mouvement, personne), avec une
-- photo réduite facultative prise au début de la détection. Conservées aussi
-- longtemps que les enregistrements vidéo.
CREATE TABLE camera_detections (
    id         BIGSERIAL PRIMARY KEY,
    camera_id  UUID NOT NULL REFERENCES cameras (id) ON DELETE CASCADE,
    detection  TEXT NOT NULL CHECK (detection IN ('motion', 'person')),
    started_at TIMESTAMPTZ NOT NULL,
    -- NULL : détection en cours ou fin non reçue.
    ended_at   TIMESTAMPTZ,
    -- Mode de la maison au moment de la détection.
    house_mode TEXT,
    snapshot   BYTEA
);
CREATE INDEX camera_detections_started_idx ON camera_detections (started_at DESC);
CREATE INDEX camera_detections_camera_idx ON camera_detections (camera_id, started_at DESC);
