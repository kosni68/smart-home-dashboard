import { useEffect, useState, useSyncExternalStore } from 'react';
import { ApiError } from '@/api/client';
import { api } from '@/api/endpoints';
import { describeDevice } from '@/features/notifications/webPush';
import type { DisplayDevice } from '@/types/api';

/**
 * Personnalisation propre à chaque appareil : thème et style, dispositions des blocs,
 * préférences du kiosque, colonnes des caméras et de la chronologie, forme des courbes.
 * Lue et modifiée dans le stockage du navigateur, elle est enregistrée sur le serveur sous
 * l'identifiant de l'appareil (tiré au hasard) : restaurée au retour sur l'appareil, elle
 * peut aussi être copiée d'un appareil à l'autre.
 *
 * À l'ouverture, la version du serveur remplace celle du navigateur si elle a changé depuis
 * le dernier échange ; une modification locale pas encore enregistrée (hors connexion, ou
 * en mode kiosque sans compte) l'emporte et est envoyée. Chaque modification est ensuite
 * enregistrée après un court délai, si un compte est connecté.
 */

/** Clés du stockage du navigateur qui composent la personnalisation. */
export const devicePrefKeys = [
  'shd-theme',
  'shd-style',
  'shd-motion',
  'shd-night-style',
  'shd-overview-layout',
  'shd-kiosk-layout',
  'shd-kiosk',
  'shd-camera-layout',
  'shd-timeline-columns',
  'shd-history-curve',
  'shd-babyphone',
] as const;

export type DevicePrefKey = (typeof devicePrefKeys)[number];

const ID_KEY = 'shd-device-id';
const NAME_KEY = 'shd-device-name';
/** Révision du serveur connue du navigateur, et modification locale en attente. */
const SYNC_KEY = 'shd-device-sync';

const SAVE_DELAY_MS = 1500;
/** Au-delà, l'interface s'ouvre avec la personnalisation du navigateur. */
const OPEN_TIMEOUT_MS = 4000;

function getItem(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function setItem(key: string, value: string | null): void {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // stockage indisponible (navigation privée) : préférence conservée le temps de la session
  }
}

export function readPref(key: DevicePrefKey): string | null {
  return getItem(key);
}

export function writePref(key: DevicePrefKey, value: string): void {
  if (getItem(key) === value) return;
  setItem(key, value);
  changed();
}

// ---------------------------------------------------------------------------
// Identité de l'appareil

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
let currentId: string | null = null;

/** UUID v4 aléatoire (`crypto.randomUUID` n'existe qu'en HTTPS). */
function randomId(): string {
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const hex = Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

export function deviceId(): string {
  if (currentId) return currentId;
  const stored = getItem(ID_KEY);
  currentId = stored && UUID.test(stored) ? stored : randomId();
  if (currentId !== stored) setItem(ID_KEY, currentId);
  return currentId;
}

export function deviceName(): string {
  return getItem(NAME_KEY)?.trim() || describeDevice(navigator.userAgent);
}

// ---------------------------------------------------------------------------
// État de l'enregistrement

interface SyncMeta {
  /** Date du dernier enregistrement sur le serveur échangé avec ce navigateur. */
  revision: string | null;
  /** Modification locale pas encore enregistrée. */
  dirty: boolean;
}

function readMeta(): SyncMeta {
  try {
    const parsed = JSON.parse(getItem(SYNC_KEY) ?? '{}') as Partial<SyncMeta>;
    return { revision: typeof parsed.revision === 'string' ? parsed.revision : null, dirty: parsed.dirty === true };
  } catch {
    return { revision: null, dirty: false };
  }
}

export interface DevicePrefsStatus extends SyncMeta {
  /** Un compte est connecté : les modifications sont enregistrées sur le serveur. */
  canSave: boolean;
  /** Échec du dernier enregistrement. */
  error: unknown;
}

let canSave = false;
let status: DevicePrefsStatus = { ...readMeta(), canSave, error: null };
const statusListeners = new Set<() => void>();

function setStatus(patch: Partial<DevicePrefsStatus>): void {
  status = { ...status, ...patch };
  for (const listener of statusListeners) listener();
}

function writeMeta(meta: SyncMeta): void {
  setItem(SYNC_KEY, JSON.stringify(meta));
  setStatus(meta);
}

export function useDevicePrefsStatus(): DevicePrefsStatus {
  return useSyncExternalStore(
    (listener) => {
      statusListeners.add(listener);
      return () => statusListeners.delete(listener);
    },
    () => status,
  );
}

const appliedListeners = new Set<() => void>();

/** Personnalisation remplacée par celle du serveur ou d'un autre appareil : à relire. */
export function onDevicePrefsApplied(listener: () => void): () => void {
  appliedListeners.add(listener);
  return () => appliedListeners.delete(listener);
}

function applyPrefs(prefs: Record<string, string>): void {
  for (const key of devicePrefKeys) setItem(key, prefs[key] ?? null);
  for (const listener of appliedListeners) listener();
}

// ---------------------------------------------------------------------------
// Enregistrement sur le serveur

let edits = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
let saving: Promise<void> = Promise.resolve();

function markDirty(): void {
  edits += 1;
  writeMeta({ ...readMeta(), dirty: true });
}

function changed(): void {
  markDirty();
  if (!canSave) return;
  clearTimeout(timer);
  timer = setTimeout(() => void save().catch(() => undefined), SAVE_DELAY_MS);
}

function snapshot(): Record<string, string> {
  const prefs: Record<string, string> = {};
  for (const key of devicePrefKeys) {
    const value = getItem(key);
    if (value !== null) prefs[key] = value;
  }
  return prefs;
}

/** Enregistre la personnalisation du navigateur (un envoi à la fois, dans l'ordre). */
function save(): Promise<void> {
  const run = async () => {
    clearTimeout(timer);
    const at = edits;
    try {
      const device = await api.saveDisplayDevice(deviceId(), { name: deviceName(), prefs: snapshot() });
      // Modifiée pendant l'envoi : un nouvel enregistrement suivra.
      writeMeta({ revision: device.updated_at, dirty: edits !== at });
      setStatus({ error: null });
    } catch (error) {
      setStatus({ error });
      throw error;
    }
  };
  saving = saving.catch(() => undefined).then(run);
  return saving;
}

/** Version du serveur ou, à défaut, envoi de celle du navigateur. */
async function open(): Promise<void> {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), OPEN_TIMEOUT_MS);
  let remote: DisplayDevice | null;
  try {
    remote = await api.displayDevice(deviceId(), { seen: true, signal: controller.signal });
  } catch (error) {
    // Serveur injoignable ou trop lent : personnalisation du navigateur.
    if (!(error instanceof ApiError && error.status === 404)) return;
    remote = null;
  } finally {
    clearTimeout(timeout);
  }
  const meta = readMeta();
  if (remote && !meta.dirty) {
    if (remote.updated_at !== meta.revision) {
      setItem(NAME_KEY, remote.name);
      applyPrefs(remote.prefs);
      writeMeta({ revision: remote.updated_at, dirty: false });
    }
    return;
  }
  // Appareil encore inconnu du serveur, ou modification locale en attente.
  if (canSave) await save().catch(() => undefined);
}

let syncing: { identity: string; promise: Promise<void> } | null = null;
let synced: string | null = null;

/**
 * Synchronise la personnalisation pour l'identité courante (compte, ou invité du mode
 * kiosque) : une fois par identité, à l'ouverture puis à chaque connexion.
 */
export function syncDevicePrefs(identity: string, accountConnected: boolean): Promise<void> {
  canSave = accountConnected;
  setStatus({ canSave });
  if (syncing?.identity !== identity) {
    // Jamais en échec : l'interface s'ouvre quoi qu'il arrive.
    syncing = {
      identity,
      promise: open()
        .catch(() => undefined)
        .finally(() => {
          synced = identity;
        }),
    };
  }
  return syncing.promise;
}

/** Vrai une fois la personnalisation synchronisée pour `identity` (null : personne de connecté). */
export function useDevicePrefsSync(identity: string | null, accountConnected: boolean): boolean {
  const [ready, setReady] = useState<string | null>(() => (identity !== null && synced === identity ? identity : null));
  useEffect(() => {
    if (identity === null) return;
    let active = true;
    void syncDevicePrefs(identity, accountConnected).then(() => {
      if (active) setReady(identity);
    });
    return () => {
      active = false;
    };
  }, [identity, accountConnected]);
  return identity !== null && ready === identity;
}

/** Renomme cet appareil (enregistré aussitôt). */
export async function renameDevice(name: string): Promise<void> {
  setItem(NAME_KEY, name.trim());
  markDirty();
  await save();
}

/** Remplace la personnalisation de cet appareil par celle d'un autre, puis l'enregistre. */
export async function copyDevicePrefs(sourceId: string): Promise<void> {
  const source = await api.displayDevice(sourceId);
  applyPrefs(source.prefs);
  markDirty();
  await save();
}
