import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { ActivityBadges, cameraDetects, cameraHasPhoto } from '@/features/cameras/Detection';
import { CameraForm } from '@/features/settings/CameraSettings';
import { describeTrigger, parsePhoto, photoValue } from '@/features/automations/scenario';
import { AutomationsPage } from '@/pages/AutomationsPage';
import type { CameraActivity, CameraView } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

function camera(overrides: Partial<CameraView> = {}): CameraView {
  return {
    id: 'cam-1',
    name: 'Caméra IP',
    location: null,
    room_id: null,
    enabled: true,
    protocol: 'auto',
    transcode: 'none',
    always_on: false,
    sort_order: 0,
    path_name: 'cam-f2c405c3d335',
    sub_path_name: null,
    onvif_enabled: true,
    onvif_port: 80,
    motion_detection: false,
    motion_sensitivity: 50,
    status: {
      state: 'online',
      reachable: true,
      last_check_at: null,
      last_reachable_at: null,
      gateway_ready: false,
      tracks: [],
      readers: 0,
      message: null,
    },
    created_at: '2026-10-27T10:00:00Z',
    updated_at: '2026-10-27T10:00:00Z',
    ...overrides,
  };
}

const listening: CameraActivity = {
  listening: true,
  listening_since: '2026-10-27T10:00:00Z',
  motion: false,
  person: false,
  last_motion_at: null,
  last_person_at: null,
  error: null,
};

describe('détection par la caméra', () => {
  it('signale mouvement et personne en direct', () => {
    const cam = camera();
    cam.status.activity = { ...listening, motion: true, person: true };
    renderWithProviders(<ActivityBadges camera={cam} />);
    expect(screen.getByLabelText('Mouvement détecté')).toBeInTheDocument();
    expect(screen.getByLabelText('Personne détectée')).toBeInTheDocument();
  });

  it('l’analyse de l’image détecte le mouvement et fournit une photo, pas les personnes', () => {
    const analysed = camera({ onvif_enabled: false, motion_detection: true });
    expect(cameraDetects(analysed, 'motion')).toBe(true);
    expect(cameraDetects(analysed, 'person')).toBe(false);
    expect(cameraDetects(analysed, 'offline')).toBe(true);
    expect(cameraHasPhoto(analysed)).toBe(true);
    const plain = camera({ onvif_enabled: false });
    expect(cameraDetects(plain, 'motion')).toBe(false);
    expect(cameraHasPhoto(plain)).toBe(false);
    expect(cameraDetects(camera(), 'person')).toBe(true);
  });

  it('indique une détection indisponible', () => {
    const cam = camera();
    cam.status.activity = { ...listening, listening: false, error: 'connexion impossible au service ONVIF' };
    renderWithProviders(<ActivityBadges camera={cam} />);
    expect(screen.getByText('Détection indisponible')).toHaveAttribute('title', 'connexion impossible au service ONVIF');
  });

  it('décrit les déclencheurs caméra', () => {
    const cams = [camera()];
    expect(describeTrigger({ type: 'camera', camera_id: 'cam-1', event: 'motion' }, [], cams)).toBe('Mouvement détecté — « Caméra IP »');
    expect(describeTrigger({ type: 'camera', camera_id: null, event: 'offline' }, [], cams)).toBe('Caméra hors ligne — une caméra');
    expect(photoValue(parsePhoto('trigger'))).toBe('trigger');
    expect(parsePhoto('cam-1')).toEqual({ from: 'camera', camera_id: 'cam-1' });
    expect(parsePhoto('')).toBeNull();
  });

  it('active l’écoute ONVIF dans le formulaire caméra', async () => {
    let sent: unknown = null;
    mockFetch({
      '/rooms': [],
      'PUT /cameras/cam-1': (init?: RequestInit) => {
        sent = JSON.parse(String(init?.body));
        return camera();
      },
    });
    renderWithProviders(<CameraForm camera={camera({ onvif_enabled: false, stream_url: 'rtsp://192.168.1.196:554/stream1' })} onSaved={() => {}} onCancel={() => {}} />);
    expect(screen.queryByLabelText('Port ONVIF')).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('switch', { name: /écouter les événements/i }));
    const port = screen.getByLabelText('Port ONVIF');
    await userEvent.clear(port);
    await userEvent.type(port, '2020');
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(sent).toMatchObject({ onvif_enabled: true, onvif_port: 2020 }));
  });

  it('active l’analyse de l’image, exclusive de l’écoute ONVIF', async () => {
    let sent: unknown = null;
    mockFetch({
      '/rooms': [],
      'PUT /cameras/cam-1': (init?: RequestInit) => {
        sent = JSON.parse(String(init?.body));
        return camera();
      },
    });
    renderWithProviders(<CameraForm camera={camera({ onvif_enabled: true, stream_url: 'rtsp://192.168.1.196:554/stream1' })} onSaved={() => {}} onCancel={() => {}} />);
    const analysis = screen.getByRole('switch', { name: /analyse de l'image/i });
    expect(analysis).toBeDisabled();
    await userEvent.click(screen.getByRole('switch', { name: /écouter les événements/i }));
    expect(analysis).toBeEnabled();
    expect(screen.queryByLabelText(/sensibilité/i)).not.toBeInTheDocument();
    await userEvent.click(analysis);
    const sensitivity = screen.getByLabelText('Sensibilité : 50');
    fireEvent.change(sensitivity, { target: { value: '80' } });
    expect(screen.getByLabelText('Sensibilité : 80')).toBeInTheDocument();
    // Réactiver ONVIF désactive l'analyse de l'image.
    await userEvent.click(screen.getByRole('switch', { name: /écouter les événements/i }));
    expect(analysis).not.toBeChecked();
    await userEvent.click(screen.getByRole('switch', { name: /écouter les événements/i }));
    await userEvent.click(analysis);
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(sent).toMatchObject({ onvif_enabled: false, motion_detection: true, motion_sensitivity: 80 }));
  });
});

describe('scénario sur mouvement', () => {
  it('crée « mouvement → notification avec photo »', async () => {
    let created: unknown = null;
    mockFetch({
      '/automations': [],
      'POST /automations': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'r1' };
      },
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [],
      '/cameras': [camera(), camera({ id: 'cam-2', name: 'Jardin', onvif_enabled: false })],
    });
    renderWithProviders(<AutomationsPage />);
    await userEvent.click(await screen.findByRole('button', { name: /nouveau scénario/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Mouvement la nuit');
    await waitFor(() => expect(within(dialog).getByRole('option', { name: /événement caméra/i })).toBeEnabled());
    await userEvent.selectOptions(within(dialog).getByLabelText('Type de déclencheur'), 'camera');
    expect(within(dialog).getByLabelText('Événement')).toHaveValue('motion');
    const cameraSelect = within(dialog).getByLabelText('Caméra');
    expect(cameraSelect).toHaveValue('cam-1');
    expect(within(cameraSelect).getByRole('option', { name: /Jardin \(détection désactivée\)/ })).toBeInTheDocument();
    expect(within(dialog).getByLabelText(/intervalle minimal/i)).toHaveValue(300);

    // Filtre inséré après le déclencheur depuis le graphe.
    await userEvent.click(within(dialog).getByRole('button', { name: 'Insérer une étape en position 1' }));
    await userEvent.click(within(dialog).getByRole('button', { name: /^Conditions Ne continuer/ }));
    await userEvent.click(within(dialog).getByRole('button', { name: '+ Plage horaire' }));
    await userEvent.click(within(dialog).getByRole('button', { name: '+ Activité caméra' }));
    expect(within(dialog).getByRole('button', { name: /^Conditions : Entre 22:00 et 07:00 et Aucun\(e\) mouvement sur « Caméra IP »/ })).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('button', { name: /^Notification :/ }));
    await userEvent.type(within(dialog).getByLabelText('Message'), 'Mouvement sur {{camera}');
    await userEvent.selectOptions(within(dialog).getByLabelText('Photo jointe'), 'trigger');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() =>
      expect(created).toMatchObject({
        name: 'Mouvement la nuit',
        min_interval_seconds: 300,
        definition: {
          trigger: { type: 'camera', camera_id: 'cam-1', event: 'motion' },
          conditions: [
            { type: 'time_between', start: '22:00', end: '07:00' },
            { type: 'camera_activity', camera_id: 'cam-1', detection: 'motion', within_minutes: 30, detected: false },
          ],
          actions: [{ type: 'notify', message: 'Mouvement sur {camera}', photo: { from: 'trigger' } }],
        },
      }),
    );
  });
});
