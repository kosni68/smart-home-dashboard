import { useQuery } from '@tanstack/react-query';
import { useEffect } from 'react';
import { api, keys } from '@/api/endpoints';
import { useTheme } from '@/hooks/useTheme';
import { setHomePosition } from '@/lib/sun';

/**
 * Transmet la position de la maison aux heures du soleil (style de nuit) : réglages de
 * la météo (administrateurs), à défaut lieu des prévisions, demandé seulement si un
 * style de nuit est choisi et que les réglages ne donnent pas la position.
 */
export function SunPositionSync() {
  const { nightStyle } = useTheme();
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const fromSettings = settings.data?.weather;
  const known = fromSettings?.latitude != null && fromSettings.longitude != null;
  const weather = useQuery({ queryKey: keys.weather, queryFn: api.weather, staleTime: 30 * 60_000, enabled: nightStyle !== 'off' && settings.isFetched && !known });
  const position = known ? fromSettings : weather.data?.snapshot?.location;
  useEffect(() => setHomePosition(position?.latitude, position?.longitude), [position?.latitude, position?.longitude]);
  return null;
}
