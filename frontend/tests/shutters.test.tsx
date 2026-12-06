import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { commandText, scenarioCommandsFor } from '@/features/devices/commands';
import { closedFraction, groupCommandToast, groupShuttersByRoom } from '@/features/devices/ShutterControls';
import { PlanCanvas, type PlanData } from '@/features/plan/FloorPlan';
import { ShuttersPage } from '@/pages/ShuttersPage';
import type { CommandRecord, Device, FloorPlan, Room, ShutterView } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const now = new Date().toISOString();
const settings = { security: { device_commands_enabled: true }, meta: {} };

const salon: ShutterView = {
  id: 's1',
  name: 'Volet salon',
  room_id: 'r1',
  enabled: true,
  capabilities: { open: true, close: true, stop: true, position: true },
  transport: 'mqtt',
  configured: true,
  has_feedback: true,
  missing: [],
  connection: null,
  state: { device_id: 's1', state: 'stopped', position: 30, reported_at: now },
  last_command: null,
  pending_command: null,
};

const cuisine: ShutterView = { ...salon, id: 's2', name: 'Volet cuisine', room_id: 'r2', capabilities: { open: true, close: true, stop: false, position: false }, state: null };

const room = (id: string, name: string, sort_order: number): Room => ({ id, name, icon: null, sort_order, created_at: now, updated_at: now });
const rooms = [room('r1', 'Salon', 0), room('r2', 'Cuisine', 1)];

const record = (overrides: Partial<CommandRecord>): CommandRecord => ({
  id: 'c1',
  device_id: 's1',
  command: 'open',
  value: null,
  status: 'sent',
  source: 'user:admin',
  error: null,
  requested_at: now,
  sent_at: now,
  confirmed_at: null,
  ...overrides,
});

describe('pilotage des volets', () => {
  it('positionne un volet avec le curseur', async () => {
    const fetch = mockFetch({
      '/shutters': [salon],
      '/settings': settings,
      '/rooms': rooms,
      'POST /devices/s1/commands': (init?: RequestInit) => record({ command: 'set_position', value: JSON.parse(String(init?.body)).value }),
    });
    renderWithProviders(<ShuttersPage />);
    expect(await screen.findByText('Arrêté')).toBeInTheDocument();
    const slider = screen.getByRole('slider', { name: /position cible/i });
    expect(slider).toHaveValue('30');
    fireEvent.change(slider, { target: { value: '40' } });
    await userEvent.click(screen.getByRole('button', { name: 'Positionner « Volet salon » à 40 %' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true));
    const post = fetch.mock.calls.find(([, init]) => init?.method === 'POST')!;
    expect(JSON.parse(String(post[1]?.body))).toEqual({ command: 'set_position', value: 40 });
    expect(await screen.findByText('Commande « positionner à 40 % »')).toBeInTheDocument();
  });

  it('positionne en un geste avec un préréglage', async () => {
    const fetch = mockFetch({ '/shutters': [salon], '/settings': settings, '/rooms': [], 'POST /devices/s1/commands': record({ command: 'set_position', value: 75 }) });
    renderWithProviders(<ShuttersPage />);
    await userEvent.click(await screen.findByRole('button', { name: 'Positionner « Volet salon » à 75 %' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true));
    const post = fetch.mock.calls.find(([, init]) => init?.method === 'POST')!;
    expect(JSON.parse(String(post[1]?.body))).toEqual({ command: 'set_position', value: 75 });
  });

  it('ne propose pas de positionnement sans la capacité déclarée', async () => {
    mockFetch({ '/shutters': [cuisine], '/settings': settings, '/rooms': [] });
    renderWithProviders(<ShuttersPage />);
    expect(await screen.findByRole('button', { name: 'Ouvrir « Volet cuisine »' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Arrêter « Volet cuisine »' })).toBeDisabled();
    expect(screen.queryByRole('slider')).not.toBeInTheDocument();
  });

  it('regroupe les volets par pièce et commande tous les volets', async () => {
    const fetch = mockFetch({
      '/shutters': [salon, cuisine],
      '/settings': settings,
      '/rooms': rooms,
      'POST /shutters/commands': {
        results: [
          { device_id: 's1', name: 'Volet salon', record: record({ command: 'close' }), error: null },
          { device_id: 's2', name: 'Volet cuisine', record: null, error: 'commande trop rapprochée de la précédente' },
        ],
      },
    });
    renderWithProviders(<ShuttersPage />);
    expect(await screen.findByRole('heading', { name: 'Salon' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Cuisine' })).toBeInTheDocument();
    const group = screen.getByRole('group', { name: 'Commandes groupées : tous les volets' });
    expect(within(group).getByRole('button', { name: 'Arrêter tous les volets' })).toBeEnabled();
    await userEvent.click(within(group).getByRole('button', { name: 'Fermer tous les volets' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true));
    const post = fetch.mock.calls.find(([, init]) => init?.method === 'POST')!;
    expect(String(post[0])).toContain('/shutters/commands');
    expect(JSON.parse(String(post[1]?.body))).toEqual({ command: 'close', device_ids: ['s1', 's2'] });
    expect(await screen.findByText('Envoyée à 1 volet sur 2. Volet cuisine : commande trop rapprochée de la précédente')).toBeInTheDocument();
  });

  it('masque les commandes groupées pour un lecteur', async () => {
    mockFetch({ '/shutters': [salon, cuisine], '/settings': settings, '/rooms': rooms });
    renderWithProviders(<ShuttersPage />, { role: 'viewer' });
    expect(await screen.findByRole('button', { name: 'Ouvrir « Volet salon »' })).toBeDisabled();
    expect(screen.queryByRole('group', { name: /commandes groupées/i })).not.toBeInTheDocument();
  });

  it('ouvre les commandes d’un volet depuis le plan', async () => {
    const device = { id: 's1', kind: 'shutter', name: 'Volet salon', room_id: null, enabled: true, capabilities: {}, config: {} } as unknown as Device;
    const data: PlanData = { devices: [device], sensors: [], shutters: [salon], switches: [], gates: [], cameras: [], comfort: undefined, unit: 'celsius', commandsEnabled: true };
    const plan: FloorPlan = { id: 'p1', name: 'Étage', sort_order: 0, items: [], image_type: null, created_at: now, updated_at: now };
    renderWithProviders(<PlanCanvas plan={plan} items={[{ kind: 'device', id: 's1', x: 0.5, y: 0.5 }]} data={data} />);
    await userEvent.click(screen.getByRole('button', { name: /Volet salon : Arrêté 30 % \(commander\)/ }));
    const dialog = await screen.findByRole('dialog');
    expect(within(dialog).getByRole('button', { name: 'Fermer « Volet salon »' })).toBeEnabled();
    expect(within(dialog).getByRole('slider')).toBeInTheDocument();
  });
});

describe('outils des volets', () => {
  it('décrit une commande de positionnement avec sa cible', () => {
    expect(commandText({ command: 'set_position', value: 42.4 })).toBe('Positionner à 42 %');
    expect(commandText({ command: 'close', value: null })).toBe('Fermer');
  });

  it('ne propose le positionnement en scénario qu’aux volets qui le gèrent', () => {
    expect(scenarioCommandsFor({ kind: 'shutter', capabilities: { position: true } })).toContain('set_position');
    expect(scenarioCommandsFor({ kind: 'shutter', capabilities: {} })).toEqual(['open', 'close', 'stop']);
    expect(scenarioCommandsFor({ kind: 'sensor', capabilities: {} })).toEqual([]);
  });

  it('résume une commande groupée selon les refus', () => {
    const ok = { device_id: 's1', name: 'Volet salon', record: record({}), error: null };
    const refused = { device_id: 's2', name: 'Volet cuisine', record: null, error: 'équipement désactivé' };
    expect(groupCommandToast('open', 'tous les volets', [ok])).toEqual({ title: 'Ouvrir tous les volets', message: 'Envoyée à 1 volet sur 1.', tone: 'info' });
    expect(groupCommandToast('open', 'tous les volets', [ok, refused]).tone).toBe('warning');
    expect(groupCommandToast('open', 'tous les volets', [refused]).tone).toBe('error');
  });

  it('déduit la part fermée illustrée de la position, à défaut de l’état', () => {
    const at = (state: ShutterView['state']) => closedFraction({ ...salon, state });
    expect(at({ device_id: 's1', state: 'stopped', position: 30, reported_at: now })).toBeCloseTo(0.7);
    expect(at({ device_id: 's1', state: 'closed', position: null, reported_at: now })).toBe(1);
    expect(at({ device_id: 's1', state: 'open', position: null, reported_at: now })).toBe(0);
    expect(at({ device_id: 's1', state: 'stopped', position: null, reported_at: now })).toBeNull();
    expect(at(null)).toBeNull();
  });

  it('range les volets sans pièce connue à la fin', () => {
    const orphan = { ...salon, id: 's3', room_id: 'supprimée' };
    expect(groupShuttersByRoom([orphan, cuisine, salon], rooms).map((g) => [g.name, g.shutters.map((s) => s.id)])).toEqual([
      ['Salon', ['s1']],
      ['Cuisine', ['s2']],
      ['Sans pièce', ['s3']],
    ]);
  });
});
