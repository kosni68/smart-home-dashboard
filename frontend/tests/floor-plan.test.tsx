import { fireEvent, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { describeItem, type PlanData } from '@/features/plan/FloorPlan';
import { FloorPlanPage } from '@/pages/FloorPlanPage';
import type { CameraView, Device, FloorPlan, SwitchView } from '@/types/api';
import { mockFetch, renderWithProviders, sensor } from './utils';

const device = (id: string, kind: Device['kind'], name: string) => ({ id, kind, name, room_id: null, enabled: true, capabilities: {}, config: {} }) as unknown as Device;

const data: PlanData = {
  devices: [device('dev-salon', 'sensor', 'Salon'), device('plug', 'switch', 'Lave-linge'), device('ghost-free', 'sensor', 'Bureau')],
  sensors: [sensor()],
  shutters: [],
  switches: [{ id: 'plug', name: 'Lave-linge', configured: true, state: { on: true } } as SwitchView],
  gates: [],
  cameras: [{ id: 'cam', name: 'Entrée', enabled: true, status: { state: 'online', activity: { person: true, motion: true } } } as unknown as CameraView],
  comfort: { temperature_min: 22, temperature_max: 24, humidity_min: 35, humidity_max: 60, night_start: '20:00', night_end: '07:00' },
  unit: 'celsius',
  commandsEnabled: true,
};

const plan: FloorPlan = {
  id: 'p1',
  name: 'Rez-de-chaussée',
  sort_order: 0,
  items: [{ kind: 'device', id: 'dev-salon', x: 0.25, y: 0.5 }],
  image_type: 'image/png',
  created_at: '2026-10-27T08:00:00Z',
  updated_at: '2026-10-27T08:00:00Z',
};

describe('plan de la maison', () => {
  it('décrit chaque élément selon son type et ses valeurs', () => {
    const salon = describeItem({ kind: 'device', id: 'dev-salon', x: 0, y: 0 }, data)!;
    expect(salon.value).toBe('21,7 °C');
    expect(salon.detail).toBe('48 %');
    expect(salon.tone).toBe('cold');
    expect(salon.live).toBe(21.7);
    expect(salon.effect).toBeUndefined();
    expect(describeItem({ kind: 'device', id: 'plug', x: 0, y: 0 }, data)).toMatchObject({ value: 'Allumé', tone: 'on', effect: 'glow' });
    expect(describeItem({ kind: 'camera', id: 'cam', x: 0, y: 0 }, data)).toMatchObject({ value: 'Personne', tone: 'hot', effect: 'ping' });
    expect(describeItem({ kind: 'device', id: 'ghost-free', x: 0, y: 0 }, data)).toMatchObject({ value: 'Aucune mesure', stale: true });
    expect(describeItem({ kind: 'camera', id: 'supprimée', x: 0, y: 0 }, data)).toBeNull();
  });

  it('place un élément au clavier et enregistre les positions', async () => {
    const fetch = mockFetch({
      '/floor-plans': [plan],
      '/devices': data.devices,
      '/sensors': data.sensors,
      '/shutters': [],
      '/switches': [],
      '/cameras': [],
      '/settings': { comfort: data.comfort, meta: {} },
      'PUT /floor-plans/p1': (init?: RequestInit) => ({ ...plan, ...JSON.parse(String(init?.body)) }),
    });
    renderWithProviders(<FloorPlanPage />);
    expect(await screen.findByRole('img', { name: /Salon : 21,7 °C/ })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Modifier le plan' }));
    await userEvent.selectOptions(screen.getByLabelText('Ajouter un élément'), 'device:ghost-free');
    const marker = screen.getByRole('button', { name: /Déplacer « Salon »/ });
    fireEvent.keyDown(marker, { key: 'ArrowRight' });
    fireEvent.keyDown(marker, { key: 'ArrowUp', shiftKey: true });
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(true));
    const body = JSON.parse(String(fetch.mock.calls.find(([, init]) => init?.method === 'PUT')![1]!.body));
    expect(body.items).toHaveLength(2);
    expect(body.items[0].x).toBeCloseTo(0.26);
    expect(body.items[0].y).toBeCloseTo(0.45);
    expect(body.items[1]).toMatchObject({ kind: 'device', id: 'ghost-free', x: 0.5, y: 0.5 });
  });

  it('envoie l’image choisie telle quelle', async () => {
    const fetch = mockFetch({
      '/floor-plans': [{ ...plan, image_type: null }],
      '/devices': [],
      '/sensors': [],
      '/shutters': [],
      '/switches': [],
      '/cameras': [],
      '/settings': { meta: {} },
      'PUT /floor-plans/p1/image': plan,
    });
    renderWithProviders(<FloorPlanPage />);
    await userEvent.click(await screen.findByRole('button', { name: 'Modifier le plan' }));
    const file = new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], 'plan.png', { type: 'image/png' });
    await userEvent.upload(screen.getByLabelText('Fichier image du plan'), file);
    await waitFor(() => expect(fetch.mock.calls.some(([url]) => String(url).endsWith('/image'))).toBe(true));
    const [, init] = fetch.mock.calls.find(([url]) => String(url).endsWith('/image'))!;
    expect(init?.method).toBe('PUT');
    expect(init?.body).toBe(file);
    expect((init?.headers as Record<string, string>)['Content-Type']).toBe('image/png');
  });
});
