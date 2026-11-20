import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { keys } from '@/api/endpoints';
import { AppShell } from '@/components/layout/AppShell';
import { defaultBabyphonePrefs, loadBabyphonePrefs, meterPercent, saveBabyphonePrefs } from '@/features/babyphone/babyphone';
import { OverviewGrid } from '@/features/overview/OverviewGrid';
import { defaultOverviewLayout } from '@/features/overview/layout';
import { BabyphoneSettings as BabyphoneSettingsCard } from '@/features/settings/BabyphoneSettings';
import { handleRealtimeMessage } from '@/hooks/useRealtime';
import { BabyphonePage } from '@/pages/BabyphonePage';
import type { BabyphoneSettings, BabyphoneView, CameraTuning, CameraTuningView, CameraView, RecordingRow } from '@/types/api';
import { createClient, mockFetch, renderWithProviders, sensor } from './utils';

const settings: BabyphoneSettings = {
  enabled: true,
  name: 'Chambre des jumeaux',
  camera_id: 'cam-1',
  camera_mqtt_prefix: null,
  use_substream: false,
  sensor_device_id: 'dev-jumeaux',
  temperature_min: 18,
  temperature_max: 21,
  humidity_min: 40,
  humidity_max: 60,
  sound_detection: true,
  sound_stream: 'sub',
  sound_threshold_db: -40,
  sound_trigger_seconds: 3,
  sound_calm_seconds: 30,
  motion_alerts: false,
  temperature_alerts: true,
  monitoring: 'manual',
  schedule_start: '19:30',
  schedule_end: '07:30',
  notifications: true,
  notification_severity: 'warning',
  notification_photo: true,
  notification_interval_minutes: 5,
  record_on_sound: false,
  record_seconds: 60,
};

const view: BabyphoneView = {
  enabled: true,
  arm: { armed: false, since: '2026-11-01T19:00:00Z', changed_by: 'system' },
  monitoring_active: false,
  sound: { listening: true, level_db: -32, noise: true, noise_since: new Date(Date.now() - 90_000).toISOString(), last_noise_at: null, error: null },
  temperature_zone: 'high',
  humidity_zone: 'ok',
  journal: [
    {
      id: 2,
      ts: '2026-11-01T22:14:00Z',
      category: 'camera',
      severity: 'info',
      source: 'babyphone',
      device_id: null,
      camera_id: 'cam-1',
      message: 'Chambre des jumeaux : pleurs ou bruit détectés',
      details: { kind: 'sound', level_db: -30 },
    },
    {
      id: 1,
      ts: '2026-11-01T21:00:00Z',
      category: 'sensor',
      severity: 'warning',
      source: 'babyphone',
      device_id: 'dev-jumeaux',
      camera_id: null,
      message: 'Chambre des jumeaux : Température trop haute dans la chambre : 21,6 °C (maximum 21 °C)',
      details: { kind: 'temperature', zone: 'high' },
    },
  ],
};

const camera = {
  id: 'cam-1',
  name: 'Caméra chambre',
  location: null,
  enabled: true,
  protocol: 'auto',
  path_name: 'cam-1',
  sub_path_name: null,
  onvif_enabled: false,
  motion_detection: false,
  status: { state: 'online', tracks: ['H264', 'G711'] },
} as unknown as CameraView;

const twinsSensor = sensor({
  device_id: 'dev-jumeaux',
  name: 'Capteur jumeaux',
  room_name: 'Chambre des jumeaux',
  readings: [
    { kind: 'temperature', value: 21.6, unit: '°C', ts: new Date().toISOString(), ts_source: 'reception', received_at: new Date().toISOString(), binding_id: 'b1', topic: 't' },
    { kind: 'humidity', value: 50, unit: '%', ts: new Date().toISOString(), ts_source: 'reception', received_at: new Date().toISOString(), binding_id: 'b1', topic: 't' },
  ],
});

function routes(babyphone: BabyphoneSettings = settings) {
  return {
    'GET /settings': { babyphone, general: { temperature_unit: 'celsius' }, cameras: { recording_enabled: false }, meta: {} },
    'GET /babyphone': babyphone.enabled ? view : { ...view, enabled: false, journal: [] },
    'GET /cameras': [camera],
    'GET /sensors': [twinsSensor],
    'GET /alerts': { items: [], limit: 50, offset: 0, has_more: false },
    'GET /house': { mode: 'home', since: '2026-11-01T08:00:00Z', changed_by: 'system' },
    'GET /recordings': { items: [], limit: 10, offset: 0, has_more: false },
  };
}

const roomVideo: RecordingRow = {
  id: 'rec-1',
  camera_id: 'cam-1',
  path_name: 'cam-1-rec',
  started_at: '2026-11-01T22:14:00Z',
  ends_at: '2026-11-01T22:24:00Z',
  stopped_at: '2026-11-01T22:16:00Z',
  status: 'completed',
  reason: 'Chambre des jumeaux : enregistrement manuel par lecteur',
  source: 'babyphone',
  error: null,
  saved_bytes: null,
};

afterEach(() => {
  localStorage.removeItem('shd-babyphone');
});

describe('babyphone : masquer ou afficher le module', () => {
  it('n’apparaît dans le menu que lorsque le module est affiché', async () => {
    mockFetch(routes({ ...settings, enabled: false }));
    const { unmount } = renderWithProviders(
      <AppShell>
        <p>contenu</p>
      </AppShell>,
    );
    await screen.findAllByRole('link', { name: /caméras/i });
    await waitFor(() => expect(screen.queryByRole('link', { name: 'Babyphone' })).not.toBeInTheDocument());
    unmount();

    mockFetch(routes());
    renderWithProviders(
      <AppShell>
        <p>contenu</p>
      </AppShell>,
    );
    expect(await screen.findByRole('link', { name: 'Babyphone' })).toHaveAttribute('href', '/babyphone');
  });

  it('propose à un administrateur de réafficher le module masqué', async () => {
    const fetch = mockFetch({ ...routes({ ...settings, enabled: false }), 'PUT /settings/babyphone': (init?: RequestInit) => JSON.parse(String(init?.body)) });
    renderWithProviders(<BabyphonePage />);
    expect(await screen.findByText('Module babyphone masqué')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: /afficher le module/i }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT');
    expect(JSON.parse(String(put?.[1]?.body))).toMatchObject({ enabled: true, name: 'Chambre des jumeaux' });
    // Aucune donnée du babyphone n'est demandée tant qu'il est masqué.
    expect(fetch.mock.calls.some(([url]) => String(url).includes('/api/babyphone'))).toBe(false);
  });

  it('indique seulement à un lecteur que le module est masqué', async () => {
    mockFetch(routes({ ...settings, enabled: false }));
    renderWithProviders(<BabyphonePage />, { role: 'viewer' });
    expect(await screen.findByText(/un administrateur peut l'afficher/i)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /afficher le module/i })).not.toBeInTheDocument();
  });

  it('masque le module après confirmation', async () => {
    const fetch = mockFetch({ ...routes(), 'PUT /settings/babyphone': (init?: RequestInit) => JSON.parse(String(init?.body)) });
    renderWithProviders(<BabyphonePage />);
    await userEvent.click(await screen.findByRole('button', { name: /masquer le module/i }));
    const dialog = await screen.findByRole('alertdialog');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Masquer' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT');
    expect(JSON.parse(String(put?.[1]?.body))).toMatchObject({ enabled: false, camera_id: 'cam-1' });
  });

  it('retire le bloc de la vue d’ensemble, y compris de la liste des blocs masqués', () => {
    const layout = defaultOverviewLayout.map((w) => (w.id === 'babyphone' || w.id === 'plan' ? { ...w, hidden: true } : w));
    renderWithProviders(<OverviewGrid layout={layout} widgets={{}} editing onChange={vi.fn()} exclude={['babyphone']} />);
    expect(screen.getByRole('button', { name: 'Afficher le bloc « Plan de la maison »' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Afficher le bloc « Babyphone »' })).not.toBeInTheDocument();
  });
});

describe('babyphone : page de surveillance', () => {
  it('affiche les pleurs en cours, le niveau sonore, la température et le journal', async () => {
    mockFetch(routes());
    renderWithProviders(<BabyphonePage />);
    expect(await screen.findByRole('heading', { name: 'Chambre des jumeaux' })).toBeInTheDocument();
    expect(await screen.findByText(/pleurs ou bruit depuis 1 min/i)).toBeInTheDocument();
    const meter = screen.getByRole('meter', { name: 'Niveau sonore de la chambre' });
    expect(meter).toHaveAttribute('aria-valuetext', '-32 dB');
    expect(await screen.findByText('trop haute')).toBeInTheDocument();
    expect(screen.getByText('1 épisode de pleurs ou de bruit.')).toBeInTheDocument();
    expect(screen.getByText('Chambre des jumeaux : pleurs ou bruit détectés')).toBeInTheDocument();
    expect(screen.getByText(/surveillance en pause \(désarmée\)/i)).toBeInTheDocument();
  });

  it('arme la surveillance manuelle pour un lecteur connecté', async () => {
    const fetch = mockFetch({
      ...routes(),
      'PUT /babyphone/armed': (init?: RequestInit) => ({ ...view, arm: { ...view.arm, armed: JSON.parse(String(init?.body)).armed }, monitoring_active: true }),
    });
    renderWithProviders(<BabyphonePage />, { role: 'viewer' });
    await userEvent.click(await screen.findByRole('button', { name: /armer la surveillance/i }));
    await waitFor(() => expect(screen.getByRole('button', { name: /désarmer/i })).toBeInTheDocument());
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT');
    expect(JSON.parse(String(put?.[1]?.body))).toEqual({ armed: true });
    expect(screen.queryByRole('button', { name: /masquer le module/i })).not.toBeInTheDocument();
  });

  it('mémorise les réglages de l’appareil (son, écran noir)', async () => {
    mockFetch(routes());
    renderWithProviders(<BabyphonePage />);
    await userEvent.click(await screen.findByRole('button', { name: /écran noir/i }));
    expect(screen.getByRole('button', { name: /écran noir : toucher pour afficher l'image/i })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: /son activé/i }));
    expect(screen.getByRole('button', { name: /son coupé/i })).toHaveAttribute('aria-pressed', 'false');
    expect(loadBabyphonePrefs().audioOnly).toBe(true);
  });

  it('enregistre la chambre à la demande d’un lecteur connecté, pour la durée choisie', async () => {
    let until: string | null = null;
    const fetch = mockFetch({
      ...routes(),
      'GET /settings': { babyphone: settings, general: { temperature_unit: 'celsius' }, cameras: { recording_enabled: true, recording_retention_days: 7 }, meta: {} },
      'GET /cameras': () => [{ ...camera, status: { ...camera.status, recording_until: until } }],
      'POST /babyphone/record': (init?: RequestInit) => {
        until = new Date(Date.now() + Number(JSON.parse(String(init?.body)).seconds) * 1000).toISOString();
        return { ...roomVideo, status: 'recording', ends_at: until, stopped_at: null };
      },
      'DELETE /babyphone/record': () => {
        until = null;
        return new Response(null, { status: 202 });
      },
    });
    renderWithProviders(<BabyphonePage />, { role: 'viewer' });
    await userEvent.selectOptions(await screen.findByRole('combobox', { name: 'Durée de l’enregistrement' }), '10 min');
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(screen.getByRole('button', { name: /arrêter l’enregistrement/i })).toBeInTheDocument());
    const post = fetch.mock.calls.find(([url, init]) => url === '/api/babyphone/record' && init?.method === 'POST');
    expect(JSON.parse(String(post?.[1]?.body))).toEqual({ seconds: 600 });
    expect(screen.getByLabelText('Enregistrement en cours')).toHaveTextContent(/REC · (10|9) min/);
    expect(loadBabyphonePrefs().recordSeconds, 'durée mémorisée sur l’appareil').toBe(600);

    await userEvent.click(screen.getByRole('button', { name: /arrêter l’enregistrement/i }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Enregistrer' })).toBeInTheDocument());
    expect(fetch).toHaveBeenCalledWith('/api/babyphone/record', expect.objectContaining({ method: 'DELETE' }));
  });

  it('signale l’enregistrement désactivé sur la page', async () => {
    mockFetch(routes());
    renderWithProviders(<BabyphonePage />);
    expect(await screen.findByText(/enregistrement vidéo désactivé/i)).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /l’activer dans configuration › caméras/i })).toHaveAttribute('href', '/settings?tab=cameras');
    expect(screen.queryByRole('button', { name: 'Enregistrer' })).toBeNull();
  });

  it('liste les vidéos de la chambre, lisibles depuis la page', async () => {
    const fetch = mockFetch({ ...routes(), 'GET /recordings': { items: [roomVideo], limit: 10, offset: 0, has_more: false } });
    renderWithProviders(<BabyphonePage />, { role: 'viewer' });
    const card = (await screen.findByRole('heading', { name: 'Vidéos de la chambre' })).closest('section, div[class*="rounded"]') as HTMLElement;
    expect(await within(card).findByText(/2 min · Chambre des jumeaux : enregistrement manuel par lecteur/)).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledWith('/api/recordings?camera_id=cam-1&limit=10', expect.anything());
    expect(within(card).getByRole('link', { name: 'Toutes les caméras' })).toHaveAttribute('href', '/cameras');
    expect(within(card).queryByRole('button', { name: /supprimer/i })).toBeNull();
    await userEvent.click(within(card).getByRole('button', { name: /voir la vidéo de caméra chambre/i }));
    expect((await screen.findByRole('dialog')).querySelector('video')).toHaveAttribute('src', '/api/recordings/rec-1/video');
  });

  it('invite à choisir une caméra', async () => {
    mockFetch(routes({ ...settings, camera_id: null }));
    renderWithProviders(<BabyphonePage />);
    expect(await screen.findByText(/choisissez la caméra de la chambre/i)).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /configurer le babyphone/i })).toHaveAttribute('href', '/settings?tab=babyphone');
  });
});

describe('babyphone : configuration', () => {
  it('affiche le module et enregistre les réglages', async () => {
    const fetch = mockFetch({
      ...routes({ ...settings, enabled: false }),
      'PUT /settings/babyphone': (init?: RequestInit) => JSON.parse(String(init?.body)),
    });
    renderWithProviders(<BabyphoneSettingsCard />);
    await userEvent.click(await screen.findByRole('switch', { name: /afficher le module babyphone/i }));
    const start = screen.queryByLabelText('Début');
    expect(start).not.toBeInTheDocument();
    await userEvent.selectOptions(screen.getByLabelText('Surveillance'), 'schedule');
    expect(screen.getByLabelText('Début')).toHaveValue('19:30');
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT');
    expect(JSON.parse(String(put?.[1]?.body))).toMatchObject({ enabled: true, monitoring: 'schedule', camera_id: 'cam-1' });
  });

  it('signale l’enregistrement vidéo désactivé', async () => {
    mockFetch(routes({ ...settings, record_on_sound: true }));
    renderWithProviders(<BabyphoneSettingsCard />);
    expect(await screen.findByText(/l'enregistrement vidéo est désactivé/i)).toBeInTheDocument();
  });
});

describe('babyphone : caméra Shelly', () => {
  const tuning: CameraTuningView = {
    prefix: 'shellycamera-a0b1c2',
    settings: { night_vision_mode: 'auto', ir_leds: true, light_threshold: 50, day_night_sensitivity: 50, motion_sensitivity: 'medium' },
    unsupported: [],
    restart_required: false,
  };
  const shelly = { ...settings, camera_mqtt_prefix: 'shellycamera-a0b1c2' };
  const shellyRoutes = (commands = true) => ({
    ...routes(shelly),
    'GET /settings': { babyphone: shelly, general: { temperature_unit: 'celsius' }, cameras: { recording_enabled: false }, security: { device_commands_enabled: commands }, meta: {} },
    'GET /babyphone/camera-settings': tuning,
  });

  it('n’interroge pas la caméra sans préfixe MQTT', async () => {
    const fetch = mockFetch(routes());
    renderWithProviders(<BabyphoneSettingsCard />);
    await userEvent.type(await screen.findByLabelText('Préfixe MQTT de la caméra'), 'shellycamera-a0b1c2');
    expect(screen.getByText(/enregistrez les réglages pour lire la vision de nuit/i)).toBeInTheDocument();
    expect(fetch.mock.calls.some(([url]) => String(url).includes('camera-settings'))).toBe(false);
  });

  it('lit les réglages et n’envoie que ceux modifiés', async () => {
    const fetch = mockFetch({
      ...shellyRoutes(),
      'PUT /babyphone/camera-settings': (init?: RequestInit) => ({
        ...tuning,
        settings: { ...tuning.settings, ...(JSON.parse(String(init?.body)) as Partial<CameraTuning>) },
      }),
    });
    renderWithProviders(<BabyphoneSettingsCard />);
    expect(await screen.findByLabelText('Vision de nuit')).toHaveValue('auto');
    expect(screen.getByText(/seuil de luminosité jour\/nuit : 50/i)).toBeInTheDocument();
    const apply = screen.getByRole('button', { name: 'Appliquer à la caméra' });
    expect(apply).toBeDisabled();

    await userEvent.click(screen.getByRole('switch', { name: /led infrarouges en mode nuit/i }));
    await userEvent.selectOptions(screen.getByLabelText('Sensibilité du mouvement'), 'high');
    await userEvent.selectOptions(screen.getByLabelText('Vision de nuit'), 'night');
    expect(screen.queryByText(/seuil de luminosité jour\/nuit/i)).not.toBeInTheDocument();
    await userEvent.click(apply);
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT');
    expect(String(put?.[0])).toContain('/babyphone/camera-settings');
    expect(JSON.parse(String(put?.[1]?.body))).toEqual({ ir_leds: false, motion_sensitivity: 'high', night_vision_mode: 'night' });
    expect(await screen.findByText('Réglages appliqués à la caméra')).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole('button', { name: 'Appliquer à la caméra' })).toBeDisabled());
  });

  it('reste en lecture seule si les commandes MQTT sont désactivées', async () => {
    mockFetch(shellyRoutes(false));
    renderWithProviders(<BabyphoneSettingsCard />);
    await userEvent.click(await screen.findByRole('switch', { name: /led infrarouges en mode nuit/i }));
    expect(screen.getByRole('button', { name: 'Appliquer à la caméra' })).toBeDisabled();
    expect(screen.getByRole('link', { name: 'Sécurité' })).toHaveAttribute('href', '/settings?tab=security');
  });

  it('explique une caméra muette et masque les réglages non annoncés', async () => {
    mockFetch({
      ...shellyRoutes(),
      'GET /babyphone/camera-settings': new Response(
        JSON.stringify({ error: { code: 'unavailable', message: "la caméra n'a pas répondu en 5 s", fields: [] } }),
        { status: 503 },
      ),
    });
    const { unmount } = renderWithProviders(<BabyphoneSettingsCard />);
    expect(await screen.findByText(/la caméra n'a pas répondu en 5 s/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /relire les réglages/i })).toBeInTheDocument();
    unmount();

    mockFetch({
      ...shellyRoutes(),
      'GET /babyphone/camera-settings': { ...tuning, settings: { ...tuning.settings, ir_leds: null }, unsupported: ['LED infrarouges'] },
    });
    renderWithProviders(<BabyphoneSettingsCard />);
    expect(await screen.findByText('Non annoncés par la caméra : LED infrarouges.')).toBeInTheDocument();
    expect(screen.queryByRole('switch', { name: /led infrarouges/i })).not.toBeInTheDocument();
  });
});

describe('babyphone : temps réel et préférences', () => {
  it('met à jour le niveau sonore sans recharger', () => {
    const qc = createClient();
    qc.setQueryData(keys.babyphone, view);
    const invalidate = vi.fn();
    const sound = { ...view.sound, level_db: -55, noise: false };
    handleRealtimeMessage(qc, { type: 'babyphone_sound', data: sound }, invalidate, vi.fn());
    expect(qc.getQueryData<BabyphoneView>(keys.babyphone)?.sound.level_db).toBe(-55);
    expect(invalidate).not.toHaveBeenCalled();
    handleRealtimeMessage(qc, { type: 'babyphone', data: { ...view, arm: { ...view.arm, armed: true } } }, invalidate, vi.fn());
    expect(qc.getQueryData<BabyphoneView>(keys.babyphone)?.arm.armed).toBe(true);
    expect(invalidate).toHaveBeenCalledWith(keys.babyphone);
  });

  it('place le niveau sur l’indicateur', () => {
    expect(meterPercent(null)).toBe(0);
    expect(meterPercent(-80)).toBe(0);
    expect(meterPercent(-45)).toBe(50);
    expect(meterPercent(0)).toBe(100);
  });

  it('ignore les préférences invalides', () => {
    localStorage.setItem('shd-babyphone', JSON.stringify({ volume: 3, chime: 'oui', audioOnly: true, recordSeconds: 45 }));
    expect(loadBabyphonePrefs()).toEqual({ ...defaultBabyphonePrefs, audioOnly: true });
    saveBabyphonePrefs({ ...defaultBabyphonePrefs, volume: 0.5, recordSeconds: 1800 });
    expect(loadBabyphonePrefs().volume).toBe(0.5);
    expect(loadBabyphonePrefs().recordSeconds).toBe(1800);
  });
});
