import type { LocationPoint, LocationTracker } from '@/types/api';

const EARTH_RADIUS_M = 6_371_008.8;

/** Distance à vol d'oiseau entre deux positions, en mètres (formule de haversine). */
export function distanceMeters(a: Pick<LocationPoint, 'latitude' | 'longitude'>, b: Pick<LocationPoint, 'latitude' | 'longitude'>): number {
  const rad = Math.PI / 180;
  const dLat = (b.latitude - a.latitude) * rad;
  const dLon = (b.longitude - a.longitude) * rad;
  const h = Math.sin(dLat / 2) ** 2 + Math.cos(a.latitude * rad) * Math.cos(b.latitude * rad) * Math.sin(dLon / 2) ** 2;
  return 2 * EARTH_RADIUS_M * Math.asin(Math.min(1, Math.sqrt(h)));
}

/**
 * Longueur d'un trajet, en mètres. Les relevés trop imprécis (`maxAccuracy`)
 * sont ignorés : un saut de plusieurs centaines de mètres d'un relevé
 * approximatif gonflerait la distance d'un téléphone immobile.
 */
export function trackDistance(points: LocationPoint[], maxAccuracy = 100): number {
  let total = 0;
  let previous: LocationPoint | null = null;
  for (const p of points) {
    if (p.accuracy !== null && p.accuracy > maxAccuracy) continue;
    if (previous) total += distanceMeters(previous, p);
    previous = p;
  }
  return total;
}

export function formatDistance(meters: number): string {
  if (meters < 1000) return `${Math.round(meters)} m`;
  return `${(meters / 1000).toLocaleString('fr-FR', { maximumFractionDigits: meters < 10_000 ? 1 : 0 })} km`;
}

/** Vitesse en km/h (relevée en m/s). */
export function formatSpeed(metersPerSecond: number | null): string {
  if (metersPerSecond === null) return '—';
  return `${Math.round(metersPerSecond * 3.6).toLocaleString('fr-FR')} km/h`;
}

export function formatMeters(value: number | null, prefix = ''): string {
  if (value === null) return '—';
  return `${prefix}${Math.round(value).toLocaleString('fr-FR')} m`;
}

/** Couleurs des téléphones sur la carte, attribuées dans l'ordre de la liste. */
const PALETTE = ['#2563eb', '#db2777', '#16a34a', '#ea580c', '#7c3aed', '#0891b2', '#ca8a04', '#dc2626'];

export function trackerColors(trackers: Pick<LocationTracker, 'id'>[]): Map<string, string> {
  return new Map(trackers.map((t, i) => [t.id, PALETTE[i % PALETTE.length]!]));
}

/** Journée locale `AAAA-MM-JJ` ↔ bornes en ISO (de minuit à minuit, heure du navigateur). */
export function dayBounds(day: string): { from: string; to: string } {
  const [y, m, d] = day.split('-').map(Number) as [number, number, number];
  const start = new Date(y, m - 1, d);
  const end = new Date(y, m - 1, d + 1);
  return { from: start.toISOString(), to: end.toISOString() };
}

export function localDay(date: Date = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** Lien vers la position sur openstreetmap.org. */
export function osmLink(p: Pick<LocationPoint, 'latitude' | 'longitude'>): string {
  const lat = p.latitude.toFixed(6);
  const lon = p.longitude.toFixed(6);
  return `https://www.openstreetmap.org/?mlat=${lat}&mlon=${lon}#map=17/${lat}/${lon}`;
}
