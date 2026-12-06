-- Climatiseurs pilotés en MQTT (module Faikin des unités Daikin) : nouveau
-- type d'équipement commandable dont l'état et les commandes comportent
-- plusieurs réglages (marche, mode, consigne, ventilation, balayage...).
ALTER TABLE devices DROP CONSTRAINT devices_kind_check;
ALTER TABLE devices ADD CONSTRAINT devices_kind_check CHECK (kind IN (
    'sensor', 'shutter', 'switch', 'garage_door', 'gate', 'climate', 'energy_meter', 'other'
));

-- État détaillé rapporté par un climatiseur (mode, consigne, températures...).
ALTER TABLE device_states ADD COLUMN details JSONB;

-- Réglages demandés par une commande de climatiseur.
ALTER TABLE device_commands ADD COLUMN details JSONB;
