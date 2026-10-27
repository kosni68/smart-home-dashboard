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
}

export const defaultKioskPrefs: KioskPrefs = {
  cameraId: null,
  nightEnabled: true,
  nightStart: '22:30',
  nightEnd: '06:30',
  keepAwake: true,
};

const STORAGE_KEY = 'shd-kiosk';
const HHMM = /^([01]\d|2[0-3]):([0-5]\d)$/;

export function loadKioskPrefs(): KioskPrefs {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return defaultKioskPrefs;
    const parsed = JSON.parse(raw) as Partial<KioskPrefs>;
    return {
      cameraId: typeof parsed.cameraId === 'string' ? parsed.cameraId : null,
      nightEnabled: typeof parsed.nightEnabled === 'boolean' ? parsed.nightEnabled : defaultKioskPrefs.nightEnabled,
      nightStart: typeof parsed.nightStart === 'string' && HHMM.test(parsed.nightStart) ? parsed.nightStart : defaultKioskPrefs.nightStart,
      nightEnd: typeof parsed.nightEnd === 'string' && HHMM.test(parsed.nightEnd) ? parsed.nightEnd : defaultKioskPrefs.nightEnd,
      keepAwake: typeof parsed.keepAwake === 'boolean' ? parsed.keepAwake : defaultKioskPrefs.keepAwake,
    };
  } catch {
    return defaultKioskPrefs;
  }
}

export function saveKioskPrefs(prefs: KioskPrefs): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // stockage indisponible : préférences conservées le temps de la session
  }
}

function minutesOf(hhmm: string): number | null {
  const m = HHMM.exec(hhmm);
  return m ? Number(m[1]) * 60 + Number(m[2]) : null;
}

/** Heure locale dans la plage [début, fin[, qui peut passer minuit. */
export function isWithin(now: Date, start: string, end: string): boolean {
  const s = minutesOf(start);
  const e = minutesOf(end);
  if (s === null || e === null || s === e) return false;
  const t = now.getHours() * 60 + now.getMinutes();
  return s < e ? t >= s && t < e : t >= s || t < e;
}
