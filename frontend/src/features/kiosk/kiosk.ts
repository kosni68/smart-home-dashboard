import { readPref, writePref } from '@/features/personalization/devicePrefs';

/** Préférences du mode kiosque, propres à chaque appareil (tablette murale). */
export interface KioskPrefs {
  /** Caméra affichée en direct (aucune par défaut). */
  cameraId: string | null;
  /** Veille de nuit : écran assombri, horloge seule ; un toucher le réveille. */
  nightEnabled: boolean;
  nightStart: string;
  nightEnd: string;
  /** Empêche la mise en veille de l'écran (Screen Wake Lock). */
  keepAwake: boolean;
  /** Ciel animé en fond : couleurs selon l'heure du soleil, pluie, neige ou orage selon la météo. */
  sky: boolean;
}

export const defaultKioskPrefs: KioskPrefs = {
  cameraId: null,
  nightEnabled: true,
  nightStart: '22:30',
  nightEnd: '06:30',
  keepAwake: true,
  sky: true,
};

const STORAGE_KEY = 'shd-kiosk';
const HHMM = /^([01]\d|2[0-3]):([0-5]\d)$/;

export function loadKioskPrefs(): KioskPrefs {
  try {
    const raw = readPref(STORAGE_KEY);
    if (!raw) return defaultKioskPrefs;
    const parsed = JSON.parse(raw) as Partial<KioskPrefs>;
    return {
      cameraId: typeof parsed.cameraId === 'string' ? parsed.cameraId : null,
      nightEnabled: typeof parsed.nightEnabled === 'boolean' ? parsed.nightEnabled : defaultKioskPrefs.nightEnabled,
      nightStart: typeof parsed.nightStart === 'string' && HHMM.test(parsed.nightStart) ? parsed.nightStart : defaultKioskPrefs.nightStart,
      nightEnd: typeof parsed.nightEnd === 'string' && HHMM.test(parsed.nightEnd) ? parsed.nightEnd : defaultKioskPrefs.nightEnd,
      keepAwake: typeof parsed.keepAwake === 'boolean' ? parsed.keepAwake : defaultKioskPrefs.keepAwake,
      sky: typeof parsed.sky === 'boolean' ? parsed.sky : defaultKioskPrefs.sky,
    };
  } catch {
    return defaultKioskPrefs;
  }
}

export function saveKioskPrefs(prefs: KioskPrefs): void {
  writePref(STORAGE_KEY, JSON.stringify(prefs));
}

function minutesOf(hhmm: string): number | null {
  const m = HHMM.exec(hhmm);
  return m ? Number(m[1]) * 60 + Number(m[2]) : null;
}

/**
 * Position de l'horloge de veille (anti-marquage de l'écran) : elle change chaque minute,
 * de façon reproductible, en pourcentage de l'écran. Utilisée comme `left`/`top` et
 * `translate` opposé, l'horloge reste entière à l'écran quelle que soit sa taille.
 */
export function burnInPosition(now: number): { x: number; y: number } {
  const slot = Math.floor(now / 60_000);
  const rand = (n: number) => {
    const s = Math.sin(slot * 12.9898 + n * 78.233) * 43758.5453;
    return s - Math.floor(s);
  };
  return { x: Math.round(10 + rand(1) * 80), y: Math.round(12 + rand(2) * 76) };
}

/** Heure locale dans la plage [début, fin[, qui peut passer minuit. */
export function isWithin(now: Date, start: string, end: string): boolean {
  const s = minutesOf(start);
  const e = minutesOf(end);
  if (s === null || e === null || s === e) return false;
  const t = now.getHours() * 60 + now.getMinutes();
  return s < e ? t >= s && t < e : t >= s || t < e;
}
