import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { validateBinding, defaultBinding } from '@/features/devices/BindingEditor';
import { CameraForm } from '@/features/settings/CameraSettings';
import { isHttpStreamUrl, validateCamera, validateStreamUrl } from '@/features/settings/cameraValidation';
import type { CameraInput } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const baseCamera: CameraInput = {
  name: 'Entrée',
  location: null,
  room_id: null,
  stream_url: 'rtsp://192.168.1.196:554/stream1',
  substream_url: null,
  enabled: true,
  protocol: 'auto',
  transcode: 'none',
  always_on: false,
  onvif_enabled: false,
  onvif_port: 80,
  motion_detection: false,
  motion_sensitivity: 50,
};

describe('validation des caméras', () => {
  it('accepte une URL RTSP valide', () => {
    expect(validateStreamUrl('rtsp://192.168.1.196:554/stream1')).toBeUndefined();
    expect(validateCamera(baseCamera)).toEqual({});
  });

  it('accepte un flux HTTP (MJPEG)', () => {
    expect(validateStreamUrl('http://192.168.1.84:81/stream?t=1')).toBeUndefined();
    expect(validateStreamUrl('https://192.168.1.84/mjpg')).toBeUndefined();
    expect(isHttpStreamUrl('http://192.168.1.84:81/stream')).toBe(true);
    expect(isHttpStreamUrl('rtsp://192.168.1.84/stream')).toBe(false);
  });

  it('refuse les URL invalides ou de schéma non pris en charge', () => {
    expect(validateStreamUrl('')).toBe("L'URL est obligatoire");
    expect(validateStreamUrl('ftp://192.168.1.196/stream')).toMatch(/rtsp/);
    expect(validateStreamUrl('rtsp://192.168.1.196/a b')).toMatch(/espace/);
    expect(validateStreamUrl('pas-une-url')).toBe('URL invalide');
    expect(validateStreamUrl('', false)).toBeUndefined();
    expect(validateCamera({ ...baseCamera, name: ' ', substream_url: 'ftp://x' })).toMatchObject({ name: expect.any(String), substream_url: expect.any(String) });
  });
});

describe('formulaire caméra', () => {
  it("n'envoie rien tant que le formulaire est invalide", async () => {
    const fetchMock = mockFetch({ '/rooms': [] });
    renderWithProviders(<CameraForm camera={null} onSaved={vi.fn()} onCancel={vi.fn()} />);
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    expect(await screen.findByText('Le nom est obligatoire')).toBeInTheDocument();
    expect(screen.getByText("L'URL est obligatoire")).toBeInTheDocument();
    expect(fetchMock.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(false);
  });

  it('crée la caméra et affiche les erreurs de champ renvoyées par le serveur', async () => {
    let attempts = 0;
    const onSaved = vi.fn();
    mockFetch({
      '/rooms': [],
      'POST /cameras': () => {
        attempts += 1;
        if (attempts === 1) {
          return new Response(
            JSON.stringify({ error: { code: 'validation_error', message: 'certaines valeurs sont invalides', fields: [{ field: 'stream_url', message: "l'adresse 10.0.0.5 n'appartient à aucun réseau autorisé" }] } }),
            { status: 422 },
          );
        }
        return { id: 'c1' };
      },
    });
    renderWithProviders(<CameraForm camera={null} onSaved={onSaved} onCancel={vi.fn()} />);
    await userEvent.type(screen.getByLabelText('Nom'), 'Entrée');
    await userEvent.type(screen.getByLabelText('URL du flux principal (RTSP ou HTTP)'), 'rtsp://10.0.0.5/stream1');
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    expect(await screen.findByText(/aucun réseau autorisé/)).toBeInTheDocument();
    expect(onSaved).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
  });
});

describe('validation des liaisons MQTT', () => {
  it('exige un topic valide et des seuils cohérents', () => {
    expect(validateBinding({ ...defaultBinding(), topic: 'ShellyHTG3/salon' })).toEqual({});
    const errors = validateBinding({ ...defaultBinding(), topic: 'a/#/b', stale_after_seconds: 10, offline_after_seconds: 5 });
    expect(Object.keys(errors).sort()).toEqual(['offline_after_seconds', 'stale_after_seconds', 'topic']);
  });

  it('exige au moins un champ pour un décodage JSON', () => {
    const errors = validateBinding({ ...defaultBinding(), topic: 't', decoder: { format: 'json', fields: [] } });
    expect(errors['decoder.fields']).toBeDefined();
  });
});
