-- Vidéo d'un enregistrement copiée hors de la passerelle parce qu'une
-- détection en favoris la couvre : taille de la copie (NULL : pas de copie).
-- Un enregistrement copié n'est pas purgé à la fin de la durée de conservation.
ALTER TABLE recordings ADD COLUMN saved_bytes BIGINT;
