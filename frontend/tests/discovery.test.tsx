import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { DiscoveryCard } from '@/features/devices/DiscoveryCard';
import { emptyShutterConfig } from '@/features/devices/ShutterConfigForm';
import type { DiscoveredDevice, DiscoveryResponse, Room } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const now = new Date().toISOString();

function discovered(overrides: Partial<DiscoveredDevice> = {}): DiscoveredDevice {
  return {
    key: '0123456789abcdef',
    source: 'shelly',
    name: 'ShellyHTG3 garage',
    model: null,
    manufacturer: null,
    bindings: [
      {
        topic: 'ShellyHTG3/garage',
        include_subtopics: true,
        decoder: { format: 'auto', kind: null },
        kinds: ['humidity', 'temperature'],
        stale_after_seconds: null,
        offline_after_seconds: null,
      },
    ],
    shutter: null,
    samples: [{ kind: 'temperature', value: 12.5, unit: '°C' }],
    issues: [],
    first_seen: now,
    last_seen: now,
    configured: false,
    ignored: false,
    ...overrides,
  };
}

function response(devices: DiscoveredDevice[], overrides: Partial<DiscoveryResponse> = {}): DiscoveryResponse {
  return { auto_discovery: true, scan_ends_at: null, devices, ...overrides };
}

const rooms: Room[] = [{ id: 'r1', name: 'Garage', icon: null } as Room];

describe('découverte des capteurs', () => {
  it('propose les nouveaux capteurs et masque ceux déjà configurés', async () => {
    mockFetch({
      'GET /discovery': response([
        discovered(),
        discovered({
          key: 'fedcba9876543210',
          source: 'home_assistant',
          name: 'Bureau',
          manufacturer: 'Aqara',
          model: 'WSDCGQ11LM',
          configured: true,
          issues: ['« Tension » : unité « dV » incompatible'],
        }),
      ]),
    });
    renderWithProviders(<DiscoveryCard rooms={rooms} />);
    expect(await screen.findByText('ShellyHTG3 garage')).toBeInTheDocument();
    expect(screen.getByText(/Température 12,5/)).toBeInTheDocument();
    expect(screen.getByText('ShellyHTG3/garage/#')).toBeInTheDocument();
    expect(screen.queryByText('Bureau')).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: /Afficher aussi les capteurs déjà configurés ou ignorés \(1\)/ }));
    const row = screen.getByText('Bureau').closest('li')!;
    expect(within(row).getByText('Déjà configuré')).toBeInTheDocument();
    expect(within(row).getByText('Aqara · WSDCGQ11LM')).toBeInTheDocument();
    expect(within(row).getByText(/unité « dV » incompatible/)).toBeInTheDocument();
    expect(within(row).queryByRole('button', { name: /Ajouter/ })).not.toBeInTheDocument();
  });

  it('présente un détecteur de fumée qui ne se réveille qu’une fois par jour', async () => {
    mockFetch({
      'GET /discovery': response([
        discovered({
          name: 'detecteurs cuisine',
          bindings: [
            {
              topic: 'detecteurs/cuisine',
              include_subtopics: true,
              decoder: { format: 'auto', kind: null },
              kinds: ['battery', 'smoke'],
              stale_after_seconds: 95_040,
              offline_after_seconds: 181_440,
            },
          ],
          samples: [
            { kind: 'battery', value: 93, unit: '%' },
            { kind: 'smoke', value: 0, unit: '' },
          ],
        }),
      ]),
    });
    renderWithProviders(<DiscoveryCard rooms={rooms} />);
    const row = (await screen.findByText('detecteurs cuisine')).closest('li')!;
    expect(within(row).getByText('Fumée Aucune fumée')).toBeInTheDocument();
    expect(within(row).getByText(/hors ligne présumé après 2 jours sans message/)).toBeInTheDocument();
  });

  it('ajoute un capteur dans une pièce', async () => {
    const fetch = mockFetch({
      'GET /discovery': response([discovered()]),
      'POST /discovery/0123456789abcdef/adopt': { id: 'd1', name: 'Capteur garage', kind: 'sensor', room_id: 'r1' },
    });
    renderWithProviders(<DiscoveryCard rooms={rooms} />);
    await userEvent.click(await screen.findByRole('button', { name: /Ajouter/ }));
    const name = screen.getByLabelText('Nom');
    await userEvent.clear(name);
    await userEvent.type(name, 'Capteur garage');
    await userEvent.selectOptions(screen.getByLabelText('Pièce'), 'r1');
    expect(screen.getByText('Mesures : Humidité, Température')).toBeInTheDocument();
    await userEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Ajouter' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    const post = fetch.mock.calls.find(([url]) => String(url).endsWith('/adopt'));
    expect(JSON.parse(String(post![1]!.body))).toEqual({ name: 'Capteur garage', room_id: 'r1' });
    expect(await screen.findByText('Capteur ajouté')).toBeInTheDocument();
  });

  it('permet d’ajouter un module hors ligne dont les mesures sont inconnues', async () => {
    mockFetch({
      'GET /discovery': response([
        discovered({
          name: 'shellySmoke salon',
          samples: [],
          issues: ['module hors ligne : le broker conserve son dernier état « online = false »'],
          bindings: [
            {
              topic: 'shellySmoke/salon',
              include_subtopics: true,
              decoder: { format: 'auto', kind: null },
              kinds: [],
              stale_after_seconds: 95_040,
              offline_after_seconds: 181_440,
            },
          ],
        }),
      ]),
    });
    renderWithProviders(<DiscoveryCard rooms={rooms} />);
    await userEvent.click(await screen.findByRole('button', { name: /Ajouter/ }));
    expect(screen.getByText(/détectées dès que le module sera en ligne/)).toBeInTheDocument();
  });

  it('ajoute un volet Shelly découvert', async () => {
    const shutter = discovered({
      key: 'aaaabbbbccccdddd',
      name: 'shellyshutter cuisine',
      bindings: [],
      samples: [],
      shutter: {
        capabilities: { open: true, close: true, stop: true, position: true },
        config: {
          ...emptyShutterConfig,
          command_topic: 'shellyshutter/cuisine/command/cover:0',
          payloads: { open: 'open', close: 'close', stop: 'stop', position: 'pos,{{position}}' },
          state_topic: 'shellyshutter/cuisine/status/cover:0',
          state_path: 'state',
          position_path: 'current_pos',
        },
        state: 'stopped',
        position: 42,
      },
    });
    const fetch = mockFetch({
      'GET /discovery': response([shutter]),
      'POST /discovery/aaaabbbbccccdddd/adopt': { id: 'd2', name: 'Volet cuisine', kind: 'shutter', room_id: null },
    });
    renderWithProviders(<DiscoveryCard rooms={rooms} />);
    const row = (await screen.findByText('shellyshutter cuisine')).closest('li')!;
    expect(within(row).getByText('Volet')).toBeInTheDocument();
    expect(within(row).getByText('Arrêté')).toBeInTheDocument();
    expect(within(row).getByText('Position 42 %')).toBeInTheDocument();
    expect(within(row).getByText('shellyshutter/cuisine/command/cover:0')).toBeInTheDocument();
    await userEvent.click(within(row).getByRole('button', { name: /Ajouter/ }));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText('Ajouter le volet')).toBeInTheDocument();
    expect(within(dialog).getByText('Commandes : ouvrir, fermer, arrêter, positionner (%)')).toBeInTheDocument();
    const name = screen.getByLabelText('Nom');
    await userEvent.clear(name);
    await userEvent.type(name, 'Volet cuisine');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Ajouter' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    const post = fetch.mock.calls.find(([url]) => String(url).endsWith('/adopt'));
    expect(JSON.parse(String(post![1]!.body))).toEqual({ name: 'Volet cuisine', room_id: null });
    expect(await screen.findByText('Volet ajouté')).toBeInTheDocument();
  });

  it('ignore une proposition et lance une recherche', async () => {
    const fetch = mockFetch({
      'GET /discovery': response([discovered()]),
      'PUT /discovery/0123456789abcdef/ignored': new Response(null, { status: 204 }),
      'POST /discovery/scan': { ends_at: new Date(Date.now() + 30_000).toISOString() },
    });
    renderWithProviders(<DiscoveryCard rooms={rooms} />);
    await userEvent.click(await screen.findByRole('button', { name: 'Ignorer' }));
    await waitFor(() =>
      expect(fetch).toHaveBeenCalledWith('/api/discovery/0123456789abcdef/ignored', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ ignored: true }) })),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Rechercher (30 s)' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/discovery/scan', expect.objectContaining({ method: 'POST' })));
  });

  it('affiche la recherche en cours et la découverte désactivée', async () => {
    mockFetch({ 'GET /discovery': response([], { auto_discovery: false, scan_ends_at: new Date(Date.now() + 20_000).toISOString() }) });
    renderWithProviders(<DiscoveryCard rooms={rooms} />);
    expect(await screen.findByText(/Découverte permanente désactivée/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Recherche… \d+ s/ })).toBeDisabled();
    expect(screen.getByText(/Aucun nouveau capteur/)).toBeInTheDocument();
  });
});
