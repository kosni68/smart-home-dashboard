import { useQuery } from '@tanstack/react-query';
import { api, keys } from '@/api/endpoints';
import { readPref, writePref } from '@/features/personalization/devicePrefs';
import type { BabyphoneMonitoring, BabyphoneSettings, BabyphoneStatus } from '@/types/api';

/** Module masqué ou affiché, d'après les paramètres (lisibles par tout lecteur). */
export function useBabyphoneSettings(): { settings: BabyphoneSettings | undefined; enabled: boolean; loading: boolean } {
  const query = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 30_000 });
  const settings = query.data?.babyphone;
  return { settings, enabled: settings?.enabled ?? false, loading: query.isLoading };
}

/** État en direct et journal ; rien n'est demandé tant que le module est masqué. */
export function useBabyphone(enabled: boolean) {
  return useQuery({ queryKey: keys.babyphone, queryFn: api.babyphone, enabled, refetchInterval: 60_000 });
}

/** Bornes de l'indicateur de niveau sonore (dBFS). */
export const METER_MIN_DB = -80;
export const METER_MAX_DB = -10;

/** Position (0 à 100 %) d'un niveau sur l'indicateur. */
export function meterPercent(db: number | null | undefined): number {
  if (db === null || db === undefined || Number.isNaN(db)) return 0;
  const ratio = (db - METER_MIN_DB) / (METER_MAX_DB - METER_MIN_DB);
  return Math.round(Math.min(1, Math.max(0, ratio)) * 100);
}

export const monitoringLabels: Record<BabyphoneMonitoring, string> = {
  always: 'En permanence',
  schedule: 'Sur une plage horaire',
  manual: 'Armement depuis la page',
};

/** Résumé de la surveillance pour l'en-tête de la page et le bloc. */
export function describeMonitoring(status: BabyphoneStatus, settings: BabyphoneSettings): string {
  const state = status.monitoring_active ? 'Surveillance active' : 'Surveillance en pause';
  switch (settings.monitoring) {
    case 'always':
      return `${state} (en permanence)`;
    case 'schedule':
      return `${state} (de ${settings.schedule_start} à ${settings.schedule_end})`;
    case 'manual':
      return status.arm.armed ? `${state} (armée)` : `${state} (désarmée)`;
  }
}

/** Préférences de la page du babyphone, propres à chaque appareil (téléphone, tablette des parents). */
export interface BabyphonePrefs {
  /** Son de la chambre écouté à l'ouverture de la page. */
  listen: boolean;
  /** Volume de 0 à 1. */
  volume: number;
  /** Écran noir : seuls le niveau sonore et l'état restent affichés. */
  audioOnly: boolean;
  /** Empêche la mise en veille de l'écran (Screen Wake Lock). */
  keepAwake: boolean;
  /** Bip sur cet appareil au début de chaque épisode de bruit, page ouverte. */
  chime: boolean;
  /** Durée de l'enregistrement manuel (s), parmi `recordDurations`. */
  recordSeconds: number;
}

/** Durées proposées pour l'enregistrement manuel (30 min : maximum du serveur). */
export const recordDurations = [60, 300, 600, 1800];

export const defaultBabyphonePrefs: BabyphonePrefs = {
  listen: true,
  volume: 1,
  audioOnly: false,
  keepAwake: true,
  chime: false,
  recordSeconds: 300,
};

const STORAGE_KEY = 'shd-babyphone';

export function loadBabyphonePrefs(): BabyphonePrefs {
  try {
    const raw = readPref(STORAGE_KEY);
    if (!raw) return defaultBabyphonePrefs;
    const parsed = JSON.parse(raw) as Partial<BabyphonePrefs>;
    const bool = (key: Exclude<keyof BabyphonePrefs, 'volume' | 'recordSeconds'>) => (typeof parsed[key] === 'boolean' ? parsed[key] : defaultBabyphonePrefs[key]);
    const volume = typeof parsed.volume === 'number' && parsed.volume >= 0 && parsed.volume <= 1 ? parsed.volume : defaultBabyphonePrefs.volume;
    const recordSeconds = recordDurations.includes(parsed.recordSeconds as number) ? (parsed.recordSeconds as number) : defaultBabyphonePrefs.recordSeconds;
    return { listen: bool('listen'), volume, audioOnly: bool('audioOnly'), keepAwake: bool('keepAwake'), chime: bool('chime'), recordSeconds };
  } catch {
    return defaultBabyphonePrefs;
  }
}

export function saveBabyphonePrefs(prefs: BabyphonePrefs): void {
  writePref(STORAGE_KEY, JSON.stringify(prefs));
}

/** Bip court (deux notes) joué par le navigateur ; sans effet si l'audio est bloqué. */
export function playChime(volume = 0.4): void {
  const Ctx = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Ctx) return;
  try {
    const ctx = new Ctx();
    const gain = ctx.createGain();
    gain.connect(ctx.destination);
    [880, 660].forEach((freq, i) => {
      const osc = ctx.createOscillator();
      osc.frequency.value = freq;
      osc.connect(gain);
      const start = ctx.currentTime + i * 0.25;
      gain.gain.setValueAtTime(volume, start);
      gain.gain.exponentialRampToValueAtTime(0.001, start + 0.22);
      osc.start(start);
      osc.stop(start + 0.22);
    });
    window.setTimeout(() => void ctx.close().catch(() => undefined), 1000);
  } catch {
    // audio indisponible : bip ignoré
  }
}
