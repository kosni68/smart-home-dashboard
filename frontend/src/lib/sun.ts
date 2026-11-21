import { useSyncExternalStore } from 'react';

/*
 * Lever et coucher du soleil à la position de la maison, calculés dans le navigateur
 * (même méthode que la bibliothèque SunCalc : précision de l'ordre de la minute), sans
 * service externe. Servent au style de nuit automatique et au ciel du kiosque.
 *
 * La position (celle de la météo) et les dernières heures calculées sont gardées dans
 * le stockage du navigateur sous `shd-sun` : theme-init.js les relit avant le premier
 * rendu pour appliquer le style de nuit sans clignotement. Ce n'est pas une préférence
 * de l'appareil (elle n'est ni enregistrée sur le serveur ni copiée).
 */

const RAD = Math.PI / 180;
const DAY_MS = 86_400_000;
const J1970 = 2440588;
const J2000 = 2451545;
const J0 = 0.0009;
const OBLIQUITY = RAD * 23.4397;
/** Hauteur du centre du soleil au lever et au coucher (réfraction et demi-diamètre). */
const H0 = RAD * -0.833;

const toDays = (date: Date) => date.valueOf() / DAY_MS - 0.5 + J1970 - J2000;
const fromJulian = (j: number) => new Date((j + 0.5 - J1970) * DAY_MS);
const meanAnomaly = (d: number) => RAD * (357.5291 + 0.98560028 * d);
const eclipticLongitude = (m: number) =>
  m + RAD * (1.9148 * Math.sin(m) + 0.02 * Math.sin(2 * m) + 0.0003 * Math.sin(3 * m)) + RAD * 102.9372 + Math.PI;
const transitJ = (ds: number, m: number, l: number) => J2000 + ds + 0.0053 * Math.sin(m) - 0.0069 * Math.sin(2 * l);

/** Lever et coucher du jour local de `date` ; `null` pendant le jour ou la nuit polaires. */
export function sunTimes(date: Date, latitude: number, longitude: number): { sunrise: Date | null; sunset: Date | null } {
  const noon = new Date(date.getFullYear(), date.getMonth(), date.getDate(), 12);
  const lw = RAD * -longitude;
  const phi = RAD * latitude;
  const d = toDays(noon);
  const n = Math.round(d - J0 - lw / (2 * Math.PI));
  const ds = J0 + lw / (2 * Math.PI) + n;
  const m = meanAnomaly(ds);
  const l = eclipticLongitude(m);
  const dec = Math.asin(Math.sin(OBLIQUITY) * Math.sin(l));
  const jNoon = transitJ(ds, m, l);
  const cosW = (Math.sin(H0) - Math.sin(phi) * Math.sin(dec)) / (Math.cos(phi) * Math.cos(dec));
  if (!Number.isFinite(cosW) || cosW < -1 || cosW > 1) return { sunrise: null, sunset: null };
  const w = Math.acos(cosW);
  const jSet = transitJ(J0 + (w + lw) / (2 * Math.PI) + n, m, l);
  return { sunrise: fromJulian(jNoon - (jSet - jNoon)), sunset: fromJulian(jSet) };
}

/** Heures du jour en minutes depuis minuit (heure locale du navigateur). */
export interface SunSchedule {
  rise: number;
  set: number;
  /** Faux : position inconnue, heures par défaut (7 h et 20 h). */
  known: boolean;
}

export const defaultSchedule: SunSchedule = { rise: 7 * 60, set: 20 * 60, known: false };

const CACHE_KEY = 'shd-sun';

interface Position {
  latitude: number;
  longitude: number;
}

function readPosition(): Position | null {
  try {
    const raw = JSON.parse(localStorage.getItem(CACHE_KEY) ?? 'null') as Partial<Position> | null;
    return raw && typeof raw.latitude === 'number' && typeof raw.longitude === 'number' ? { latitude: raw.latitude, longitude: raw.longitude } : null;
  } catch {
    return null;
  }
}

let position: Position | null = typeof localStorage === 'undefined' ? null : readPosition();
let cached: { day: string; schedule: SunSchedule } | null = null;
const listeners = new Set<() => void>();

const minutesOf = (d: Date) => d.getHours() * 60 + d.getMinutes() + d.getSeconds() / 60;
const dayKey = (d: Date) => `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;

/** Heures du soleil pour le jour local de `date`, à la position connue de la maison. */
export function sunSchedule(date: Date = new Date()): SunSchedule {
  if (!position) return defaultSchedule;
  const day = dayKey(date);
  if (cached?.day === day) return cached.schedule;
  const { sunrise, sunset } = sunTimes(date, position.latitude, position.longitude);
  // Jour ou nuit polaires : tout le jour clair (été) ou sombre (hiver) selon la latitude et la saison.
  const schedule: SunSchedule =
    sunrise && sunset
      ? { rise: minutesOf(sunrise), set: minutesOf(sunset), known: true }
      : polarDay(date, position.latitude)
        ? { rise: 0, set: 24 * 60, known: true }
        : { rise: 24 * 60, set: 24 * 60, known: true };
  cached = { day, schedule };
  // Heures du jour gardées pour theme-init.js (elles changent de plusieurs heures au fil de l'année).
  if (day === dayKey(new Date())) persist(position, schedule);
  return schedule;
}

function persist(p: Position, schedule: SunSchedule): void {
  try {
    localStorage.setItem(CACHE_KEY, JSON.stringify({ latitude: p.latitude, longitude: p.longitude, rise: Math.round(schedule.rise), set: Math.round(schedule.set) }));
  } catch {
    // stockage indisponible : la position reste connue le temps de la session
  }
}

function polarDay(date: Date, latitude: number): boolean {
  const summerNorth = date.getMonth() >= 3 && date.getMonth() <= 8;
  return latitude >= 0 ? summerNorth : !summerNorth;
}

/** Enregistre la position de la maison (météo) ; sans effet si elle n'a pas changé. */
export function setHomePosition(latitude: number | null | undefined, longitude: number | null | undefined): void {
  if (typeof latitude !== 'number' || typeof longitude !== 'number' || !Number.isFinite(latitude) || !Number.isFinite(longitude)) return;
  if (position && position.latitude === latitude && position.longitude === longitude) return;
  position = { latitude, longitude };
  cached = null;
  // Calcule et garde les heures du jour.
  sunSchedule();
  for (const l of listeners) l();
}

/** Remet à zéro la position connue (tests). */
export function resetHomePosition(): void {
  position = null;
  cached = null;
  for (const l of listeners) l();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

let version = 0;
listeners.add(() => {
  version += 1;
});

/** Version de la position connue : un composant qui l'utilise se met à jour quand elle change. */
export function useHomePositionVersion(): number {
  return useSyncExternalStore(subscribe, () => version, () => 0);
}

/** Nuit : avant le lever ou après le coucher du soleil. */
export function isNightAt(date: Date, schedule: SunSchedule = sunSchedule(date)): boolean {
  const t = minutesOf(date);
  return t < schedule.rise || t >= schedule.set;
}

export type DayPhase = 'night' | 'dawn' | 'day' | 'dusk';

/** Demi-durée de l'aube et du crépuscule autour du lever et du coucher (minutes). */
const TWILIGHT = 40;

export function dayPhase(date: Date, schedule: SunSchedule = sunSchedule(date)): DayPhase {
  const t = minutesOf(date);
  if (Math.abs(t - schedule.rise) < TWILIGHT) return 'dawn';
  if (Math.abs(t - schedule.set) < TWILIGHT) return 'dusk';
  return t > schedule.rise && t < schedule.set ? 'day' : 'night';
}

/** Avancement du soleil (0 au lever, 1 au coucher) ou de la nuit (0 au coucher, 1 au lever). */
export function skyProgress(date: Date, schedule: SunSchedule = sunSchedule(date)): { night: boolean; progress: number } {
  const t = minutesOf(date);
  const night = isNightAt(date, schedule);
  if (!night) return { night, progress: (t - schedule.rise) / Math.max(1, schedule.set - schedule.rise) };
  const length = 24 * 60 - (schedule.set - schedule.rise);
  const since = t >= schedule.set ? t - schedule.set : t + 24 * 60 - schedule.set;
  return { night, progress: Math.min(1, Math.max(0, since / Math.max(1, length))) };
}

export function formatMinutes(minutes: number): string {
  const m = Math.round(minutes) % (24 * 60);
  return `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`;
}
