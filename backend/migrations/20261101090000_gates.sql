-- Portes de garage et portails motorisés : nouveaux types d'équipements
-- commandables (impulsion sur contact sec ou commandes séparées).
ALTER TABLE devices DROP CONSTRAINT devices_kind_check;
ALTER TABLE devices ADD CONSTRAINT devices_kind_check CHECK (kind IN (
    'sensor', 'shutter', 'switch', 'garage_door', 'gate', 'energy_meter', 'other'
));
