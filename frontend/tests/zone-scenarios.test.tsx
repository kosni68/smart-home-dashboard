import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { describeCondition, describeTrigger } from '@/features/automations/scenario';
import type { ZoneMapProps } from '@/features/location/ZoneMap';
import { AutomationsPage } from '@/pages/AutomationsPage';
import type { AutomationRule, Device, LocationTracker } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

// Leaflet a besoin d'un vrai navigateur (canvas, tailles) : carte simulée.
vi.mock('@/features/location/ZoneMap', () => ({
  ZoneMap: ({ center, radiusMeters, onPick }: ZoneMapProps) => (
    <button type="button" data-testid="carte-zone" onClick={() => onPick?.({ latitude: 47.8, longitude: 7.4 })}>
      zone {center ? `${center.latitude},${center.longitude}` : 'sans centre'} de {radiusMeters} m
    </button>
  ),
}));

afterEach(() => vi.unstubAllGlobals());

const HOME = { latitude: 47.75, longitude: 7.34 };

function tracker(overrides: Partial<LocationTracker> = {}): LocationTracker {
  return {
    id: 't1',
    name: 'Téléphone de Léa',
    enabled: true,
    created_at: '2026-12-01T10:00:00Z',
    last_seen_at: new Date().toISOString(),
    app_version: '0.1.0',
    // ~3,3 km au nord de la maison.
    last_point: { recorded_at: new Date(Date.now() - 60_000).toISOString(), latitude: 47.78, longitude: 7.34, altitude: null, speed: 12, bearing: 180, accuracy: 9, battery: 70 },
    ...overrides,
  };
}

const gate: Device = {
  id: 'portail',
  name: 'Portail',
  kind: 'gate',
  room_id: null,
  enabled: true,
  capabilities: {},
  config: {},
  created_at: '2026-12-01T10:00:00Z',
  updated_at: '2026-12-01T10:00:00Z',
} as unknown as Device;

describe('scénarios de géolocalisation', () => {
  it('décrit les arrivées, départs et présences', () => {
    const trackers = [tracker()];
    expect(describeTrigger({ type: 'zone', tracker_id: 't1', event: 'enter', center: null, radius_meters: 300 }, [], [], trackers)).toBe(
      '« Téléphone de Léa » arrive à moins de 300 m de la maison',
    );
    expect(describeTrigger({ type: 'zone', tracker_id: null, event: 'leave', center: HOME, radius_meters: 2_000 }, [])).toBe('Un téléphone s’éloigne à plus de 2 km du lieu choisi');
    expect(describeCondition({ type: 'zone', tracker_id: null, radius_meters: 200, inside: false }, [])).toBe('Aucun téléphone à moins de 200 m de la maison');
    expect(describeCondition({ type: 'zone', tracker_id: 't1', radius_meters: 200, inside: true }, [], [], trackers)).toBe('« Téléphone de Léa » à moins de 200 m de la maison');
  });

  it('crée « ouvrir le portail quand Léa arrive à la maison »', async () => {
    let created: unknown = null;
    mockFetch({
      '/automations': [],
      'POST /automations': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'r1' };
      },
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [gate],
      '/cameras': [],
      '/location/trackers': [tracker()],
      '/settings': { weather: { enabled: true, provider: 'open-meteo', latitude: HOME.latitude, longitude: HOME.longitude, location_name: null, refresh_minutes: 30 }, meta: {} },
    });
    renderWithProviders(<AutomationsPage />);
    await userEvent.click(await screen.findByRole('button', { name: /nouveau scénario/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Portail à l’arrivée');
    await userEvent.selectOptions(within(dialog).getByLabelText('Type de déclencheur'), 'zone');

    expect(within(dialog).getByLabelText('Téléphone')).toHaveValue('t1');
    expect(within(dialog).getByLabelText('Événement de zone')).toHaveValue('enter');
    expect(within(dialog).getByLabelText('Centre de la zone')).toHaveValue('home');
    expect(within(dialog).getByLabelText('Intervalle minimal entre deux exécutions (s)')).toHaveValue(300);
    expect(await within(dialog).findByTestId('carte-zone')).toHaveTextContent('zone 47.75,7.34 de 300 m');
    expect(within(dialog).getByText(/« Téléphone de Léa » à 3,3 km — hors de la zone/)).toBeInTheDocument();

    await userEvent.clear(within(dialog).getByLabelText('Rayon (m)'));
    await userEvent.type(within(dialog).getByLabelText('Rayon (m)'), '500');
    expect(within(dialog).getByTestId('carte-zone')).toHaveTextContent('de 500 m');

    // Remplace la notification par l'ouverture du portail.
    await userEvent.click(within(dialog).getByRole('button', { name: /^Notification :/ }));
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer l’étape' }));
    await userEvent.click(within(dialog).getByRole('button', { name: 'Ajouter une étape à la fin' }));
    await userEvent.click(within(dialog).getByRole('button', { name: /^Commande d’équipement/ }));
    await userEvent.selectOptions(within(dialog).getByLabelText('Commande'), 'open');

    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() =>
      expect(created).toMatchObject({
        name: 'Portail à l’arrivée',
        min_interval_seconds: 300,
        definition: {
          trigger: { type: 'zone', tracker_id: 't1', event: 'enter', center: null, radius_meters: 500 },
          actions: [{ type: 'device_command', device_id: 'portail', command: 'open' }],
        },
      }),
    );
  });

  it('place une zone autour d’un autre lieu et filtre sur la présence', async () => {
    let created: { definition: { trigger: unknown; conditions: unknown[] } } | null = null;
    mockFetch({
      '/automations': [],
      'POST /automations': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'r1' };
      },
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [],
      '/cameras': [],
      '/location/trackers': [tracker(), tracker({ id: 't2', name: 'Téléphone de Tom', last_point: null })],
      '/settings': { weather: { enabled: false, provider: 'open-meteo', latitude: null, longitude: null, location_name: null, refresh_minutes: 30 }, meta: {} },
    });
    renderWithProviders(<AutomationsPage />);
    await userEvent.click(await screen.findByRole('button', { name: /nouveau scénario/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Départ du travail');
    await userEvent.selectOptions(within(dialog).getByLabelText('Type de déclencheur'), 'zone');
    expect(await within(dialog).findByText(/Renseignez d'abord la position de la maison/)).toBeInTheDocument();

    await userEvent.selectOptions(within(dialog).getByLabelText('Téléphone'), '');
    await userEvent.selectOptions(within(dialog).getByLabelText('Événement de zone'), 'leave');
    await userEvent.selectOptions(within(dialog).getByLabelText('Centre de la zone'), 'point');
    // Sans maison : départ de la dernière position connue, puis clic sur la carte.
    expect(within(dialog).getByLabelText('Latitude')).toHaveValue(47.78);
    await userEvent.click(await within(dialog).findByTestId('carte-zone'));
    expect(within(dialog).getByLabelText('Latitude')).toHaveValue(47.8);
    expect(within(dialog).getByLabelText('Longitude')).toHaveValue(7.4);

    await userEvent.click(within(dialog).getByRole('button', { name: 'Insérer une étape en position 1' }));
    await userEvent.click(within(dialog).getByRole('button', { name: /^Conditions Ne continuer/ }));
    await userEvent.click(within(dialog).getByRole('button', { name: '+ Position d’un téléphone' }));
    await userEvent.selectOptions(within(dialog).getByLabelText('Présence dans la zone'), 't2:out');
    await userEvent.selectOptions(within(dialog).getAllByLabelText('Centre de la zone')[0]!, 'point');

    await userEvent.click(within(dialog).getByRole('button', { name: /^Notification :/ }));
    await userEvent.type(within(dialog).getByLabelText('Message'), '{{phone} quitte le travail');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(created).not.toBeNull());
    expect(created!.definition.trigger).toEqual({ type: 'zone', tracker_id: null, event: 'leave', center: { latitude: 47.8, longitude: 7.4 }, radius_meters: 300 });
    expect(created!.definition.conditions).toEqual([{ type: 'zone', tracker_id: 't2', center: { latitude: 47.78, longitude: 7.34 }, radius_meters: 300, inside: false }]);
  });

  it('affiche le téléphone d’un scénario existant sans exposer les positions à l’invité', async () => {
    const rule: AutomationRule = {
      id: 'r1',
      name: 'Arrivée',
      description: null,
      enabled: true,
      min_interval_seconds: 300,
      last_run_at: null,
      created_at: '2026-12-01T10:00:00Z',
      updated_at: '2026-12-01T10:00:00Z',
      definition: { trigger: { type: 'zone', tracker_id: 't1', event: 'enter', center: null, radius_meters: 300 }, conditions: [], actions: [{ type: 'log_event', message: '{phone} arrive' }] },
    };
    const routes = {
      '/automations': [rule],
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [],
      '/cameras': [],
      '/location/trackers': [tracker()],
    };
    mockFetch(routes);
    const { unmount } = renderWithProviders(<AutomationsPage />, { role: 'viewer' });
    expect(await screen.findByText('« Téléphone de Léa » arrive à moins de 300 m de la maison')).toBeInTheDocument();
    unmount();

    const fetch = mockFetch(routes);
    renderWithProviders(<AutomationsPage />, { role: null });
    expect(await screen.findByText('« téléphone inconnu » arrive à moins de 300 m de la maison')).toBeInTheDocument();
    expect(fetch.mock.calls.some(([url]) => String(url).includes('/location/'))).toBe(false);
  });
});
