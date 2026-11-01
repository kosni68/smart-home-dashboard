import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { DevicePersonalizationCard } from '@/features/personalization/DevicePersonalizationCard';
import type { DisplayDevice, DisplayDeviceInput } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

afterEach(() => localStorage.clear());

const ID = '0b9d3c8e-5a1f-4c2b-9d7e-1f2a3b4c5d6e';
const OTHER = '7c1e2d3f-4a5b-4c6d-8e7f-9a0b1c2d3e4f';
const R1 = '2026-11-01T10:00:00.000001Z';
const R2 = '2026-11-01T10:05:00.000002Z';

function device(overrides: Partial<DisplayDevice> = {}): DisplayDevice {
  return { id: ID, name: 'PC bureau', user_agent: null, prefs: {}, created_at: R1, updated_at: R1, last_seen_at: R1, ...overrides };
}

/** Module neuf : son état (identité synchronisée, enregistrement en attente) ne passe pas d'un test à l'autre. */
async function load() {
  vi.resetModules();
  return import('@/features/personalization/devicePrefs');
}

function meta() {
  return JSON.parse(localStorage.getItem('shd-device-sync') ?? '{}') as { revision?: string; dirty?: boolean };
}

/** Simule l'enregistrement et garde les corps envoyés. */
function saveRoute(saved: DisplayDeviceInput[], revision = R2) {
  return (init?: RequestInit) => {
    const body = JSON.parse(String(init?.body)) as DisplayDeviceInput;
    saved.push(body);
    return device({ ...body, updated_at: revision });
  };
}

describe('personnalisation enregistrée par appareil', () => {
  beforeEach(() => localStorage.setItem('shd-device-id', ID));
  afterEach(() => vi.useRealTimers());

  it('restaure la version du serveur quand elle a changé', async () => {
    localStorage.setItem('shd-theme', 'light');
    localStorage.setItem('shd-camera-layout', '2');
    localStorage.setItem('shd-device-sync', JSON.stringify({ revision: R1, dirty: false }));
    const fetch = mockFetch({ [`GET /display-devices/${ID}`]: device({ name: 'Tablette cuisine', prefs: { 'shd-theme': 'dark', 'shd-style': 'geek' }, updated_at: R2 }) });
    const prefs = await load();
    const applied = vi.fn();
    prefs.onDevicePrefsApplied(applied);

    await prefs.syncDevicePrefs('u1', true);
    expect(localStorage.getItem('shd-theme')).toBe('dark');
    expect(localStorage.getItem('shd-style')).toBe('geek');
    expect(localStorage.getItem('shd-camera-layout')).toBeNull();
    expect(prefs.deviceName()).toBe('Tablette cuisine');
    expect(meta()).toEqual({ revision: R2, dirty: false });
    expect(applied).toHaveBeenCalledOnce();
    // Lue par l'appareil lui-même, une seule fois par identité.
    expect(String(fetch.mock.calls[0]![0])).toBe(`/api/display-devices/${ID}?seen=true`);
    await prefs.syncDevicePrefs('u1', true);
    expect(fetch).toHaveBeenCalledOnce();
  });

  it('enregistre la personnalisation du navigateur sur un appareil encore inconnu', async () => {
    localStorage.removeItem('shd-device-id');
    localStorage.setItem('shd-kiosk', '{"cameraId":"cam-1"}');
    localStorage.setItem('autre-cle', 'ignorée');
    const prefs = await load();
    // Identifiant tiré au hasard puis conservé.
    const id = prefs.deviceId();
    expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    expect(localStorage.getItem('shd-device-id')).toBe(id);
    const saved: DisplayDeviceInput[] = [];
    // Lecture non simulée : 404, appareil inconnu du serveur.
    mockFetch({ [`PUT /display-devices/${id}`]: saveRoute(saved) });

    await prefs.syncDevicePrefs('u1', true);
    expect(saved).toEqual([{ name: expect.any(String), prefs: { 'shd-kiosk': '{"cameraId":"cam-1"}' } }]);
    expect(meta()).toEqual({ revision: R2, dirty: false });
  });

  it('préfère une modification locale pas encore enregistrée à la version du serveur', async () => {
    localStorage.setItem('shd-theme', 'light');
    localStorage.setItem('shd-device-sync', JSON.stringify({ revision: R1, dirty: true }));
    const saved: DisplayDeviceInput[] = [];
    mockFetch({ [`GET /display-devices/${ID}`]: device({ prefs: { 'shd-theme': 'dark' }, updated_at: R1 }), [`PUT /display-devices/${ID}`]: saveRoute(saved) });
    const prefs = await load();

    await prefs.syncDevicePrefs('u1', true);
    expect(localStorage.getItem('shd-theme')).toBe('light');
    expect(saved.map((s) => s.prefs)).toEqual([{ 'shd-theme': 'light' }]);
    expect(meta()).toEqual({ revision: R2, dirty: false });
  });

  it('regroupe les modifications rapprochées en un seul enregistrement', async () => {
    localStorage.setItem('shd-device-sync', JSON.stringify({ revision: R1, dirty: false }));
    const saved: DisplayDeviceInput[] = [];
    mockFetch({ [`GET /display-devices/${ID}`]: device(), [`PUT /display-devices/${ID}`]: saveRoute(saved) });
    const prefs = await load();
    await prefs.syncDevicePrefs('u1', true);

    vi.useFakeTimers();
    prefs.writePref('shd-history-curve', 'linear');
    prefs.writePref('shd-history-curve', 'step');
    expect(meta().dirty).toBe(true);
    await vi.advanceTimersByTimeAsync(1000);
    expect(saved).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1000);
    expect(saved.map((s) => s.prefs)).toEqual([{ 'shd-history-curve': 'step' }]);
    expect(meta()).toEqual({ revision: R2, dirty: false });

    // Valeur inchangée : rien à enregistrer.
    prefs.writePref('shd-history-curve', 'step');
    await vi.advanceTimersByTimeAsync(5000);
    expect(saved).toHaveLength(1);
  });

  it('sans compte connecté, garde les modifications dans le navigateur jusqu’à la connexion', async () => {
    localStorage.setItem('shd-device-sync', JSON.stringify({ revision: R1, dirty: false }));
    const saved: DisplayDeviceInput[] = [];
    mockFetch({ [`GET /display-devices/${ID}`]: device({ prefs: { 'shd-theme': 'dark' } }), [`PUT /display-devices/${ID}`]: saveRoute(saved) });
    const prefs = await load();
    await prefs.syncDevicePrefs('invité', false);

    vi.useFakeTimers();
    prefs.writePref('shd-theme', 'light');
    await vi.advanceTimersByTimeAsync(5000);
    vi.useRealTimers();
    expect(saved).toHaveLength(0);
    expect(meta()).toEqual({ revision: R1, dirty: true });

    // Connexion d'un compte : la modification en attente est envoyée.
    await prefs.syncDevicePrefs('u1', true);
    expect(saved.map((s) => s.prefs)).toEqual([{ 'shd-theme': 'light' }]);
    expect(localStorage.getItem('shd-theme')).toBe('light');
  });

  it('s’ouvre avec la personnalisation du navigateur si le serveur ne répond pas', async () => {
    localStorage.setItem('shd-theme', 'light');
    vi.stubGlobal('fetch', vi.fn(async () => Promise.reject(new TypeError('Failed to fetch'))));
    const prefs = await load();
    await prefs.syncDevicePrefs('u1', true);
    expect(localStorage.getItem('shd-theme')).toBe('light');
    expect(meta()).toEqual({});
  });
});

describe('carte « Personnalisation des appareils »', () => {
  beforeEach(() => localStorage.setItem('shd-device-id', ID));
  afterEach(() => {
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.style;
  });

  const other = device({
    id: OTHER,
    name: 'Tablette entrée',
    user_agent: 'Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/130.0 Safari/537.36',
    prefs: { 'shd-theme': 'dark', 'shd-kiosk-layout': '{"version":1,"widgets":[]}' },
  });

  it('copie la personnalisation d’un autre appareil sur celui-ci', async () => {
    localStorage.setItem('shd-theme', 'light');
    localStorage.setItem('shd-style', 'geek');
    const saved: DisplayDeviceInput[] = [];
    mockFetch({
      'GET /display-devices': [device(), { ...other, prefs: undefined }],
      [`GET /display-devices/${OTHER}`]: other,
      [`PUT /display-devices/${ID}`]: saveRoute(saved),
    });
    renderWithProviders(<DevicePersonalizationCard />, { role: 'viewer' });

    const row = (await screen.findByText('Tablette entrée')).closest('li')!;
    expect(within(row).getByText(/Chrome sur Android/)).toBeInTheDocument();
    expect(within(screen.getByText('PC bureau').closest('li')!).getByText('Cet appareil')).toBeInTheDocument();
    // Lecteur : pas de suppression.
    expect(screen.queryByRole('button', { name: 'Supprimer Tablette entrée' })).not.toBeInTheDocument();

    await userEvent.click(within(row).getByRole('button', { name: /Copier sur cet appareil/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Copier' }));
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0]!.prefs).toEqual(other.prefs);
    // Le nom de cet appareil est conservé, le thème copié s'applique aussitôt.
    expect(saved[0]!.name).not.toBe('Tablette entrée');
    expect(localStorage.getItem('shd-style')).toBeNull();
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.documentElement.dataset.style).toBe('classic');
    expect(await screen.findByText('Personnalisation copiée')).toBeInTheDocument();
  });

  it('renomme cet appareil et permet aux administrateurs de supprimer les autres', async () => {
    const saved: DisplayDeviceInput[] = [];
    const fetch = mockFetch({
      'GET /display-devices': [device(), other],
      [`PUT /display-devices/${ID}`]: saveRoute(saved),
      [`DELETE /display-devices/${OTHER}`]: new Response(null, { status: 204 }),
    });
    renderWithProviders(<DevicePersonalizationCard />, { role: 'admin' });

    const input = screen.getByLabelText('Nom de cet appareil');
    await userEvent.clear(input);
    await userEvent.type(input, 'Tablette cuisine');
    await userEvent.click(screen.getByRole('button', { name: 'Renommer' }));
    await waitFor(() => expect(saved.map((s) => s.name)).toEqual(['Tablette cuisine']));

    await userEvent.click(await screen.findByRole('button', { name: 'Supprimer Tablette entrée' }));
    await userEvent.click(screen.getByRole('button', { name: 'Confirmer' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'DELETE')).toBe(true));
  });
});
