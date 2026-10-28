import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { AppShell, navItems } from '@/components/layout/AppShell';
import { HistoryChart, mergeSeries } from '@/features/sensors/HistoryChart';
import { ShuttersPage } from '@/pages/ShuttersPage';
import { EnergyPage } from '@/pages/EnergyPage';
import type { HistoryResponse, ShutterView } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const history: HistoryResponse = {
  kind: 'temperature',
  from: '2026-10-26T12:00:00Z',
  to: '2026-10-27T12:00:00Z',
  bucket_seconds: 300,
  source: 'raw',
  series: [
    { device_id: 'a', unit: '°C', points: [{ ts: '2026-10-27T10:00:00Z', avg: 20.5, min: 20, max: 21, count: 3 }] },
    { device_id: 'b', unit: '°C', points: [{ ts: '2026-10-27T10:00:00Z', avg: 8.25, min: 8, max: 8.5, count: 2 }, { ts: '2026-10-27T10:05:00Z', avg: 8.5, min: 8.5, max: 8.5, count: 1 }] },
  ],
};

describe('graphique historique', () => {
  it('fusionne les séries par horodatage', () => {
    const rows = mergeSeries(history, [
      { id: 'a', label: 'Salon', colorIndex: 0 },
      { id: 'b', label: 'Extérieur', colorIndex: 2 },
    ]);
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatchObject({ a: 20.5, b: 8.25 });
    expect(rows[1]!.a).toBeUndefined();
  });

  it('affiche légende et vue tableau accessible', async () => {
    mockFetch({ '/measurements/history': history });
    renderWithProviders(
      <HistoryChart
        kind="temperature"
        range="24h"
        series={[
          { id: 'a', label: 'Salon', colorIndex: 0 },
          { id: 'b', label: 'Extérieur', colorIndex: 2 },
        ]}
      />,
    );
    const legend = await screen.findByRole('list', { name: 'Légende' });
    expect(within(legend).getByText('Salon')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: /tableau/i }));
    const table = screen.getByRole('table');
    expect(within(table).getByText('20,5')).toBeInTheDocument();
    expect(within(table).getByText('8,3')).toBeInTheDocument();
  });

  it('indique l’absence de données', async () => {
    mockFetch({ '/measurements/history': { ...history, series: [] } });
    renderWithProviders(<HistoryChart kind="humidity" range="7d" series={[{ id: 'a', label: 'Salon', colorIndex: 0 }]} />);
    expect(await screen.findByText(/aucune donnée « humidité » sur cette période/i)).toBeInTheDocument();
  });
});

const shutter: ShutterView = {
  id: 's1',
  name: 'Volet salon',
  room_id: null,
  enabled: true,
  capabilities: { open: true, close: true, stop: true, position: false },
  configured: true,
  has_feedback: true,
  missing: [],
  state: null,
  last_command: null,
  pending_command: null,
};

describe('volets roulants', () => {
  it('désactive les commandes pour un lecteur', async () => {
    mockFetch({ '/shutters': [shutter], '/settings': { security: { device_commands_enabled: true }, meta: {} }, '/rooms': [] });
    renderWithProviders(<ShuttersPage />, { role: 'viewer' });
    const open = await screen.findByRole('button', { name: /ouvrir/i });
    expect(open).toBeDisabled();
    expect(screen.getByText('Réservé aux administrateurs')).toBeInTheDocument();
  });

  it('n’invente aucun état : affiche l’absence de retour d’état', async () => {
    mockFetch({ '/shutters': [shutter], '/settings': { security: { device_commands_enabled: true }, meta: {} }, '/rooms': [] });
    renderWithProviders(<ShuttersPage />, { role: 'admin' });
    expect(await screen.findByText(/aucun retour d’état reçu/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /ouvrir/i })).toBeEnabled();
  });

  it('affiche « non configuré » sans volet', async () => {
    mockFetch({ '/shutters': [], '/settings': { meta: {} }, '/rooms': [] });
    renderWithProviders(<ShuttersPage />);
    expect(await screen.findByText('Non configuré')).toBeInTheDocument();
  });
});

describe('énergie', () => {
  it('reste en attente de configuration sans source', async () => {
    mockFetch({
      '/energy/summary': {
        configured: false,
        roles: {},
        current: [],
        today: { pv_wh: null, consumption_wh: null, grid_import_wh: null, grid_export_wh: null },
        self_consumption: { rate: null, self_consumed_wh: null, reason: 'x' },
      },
    });
    renderWithProviders(<EnergyPage />);
    expect(await screen.findByText('En attente de configuration')).toBeInTheDocument();
    expect(screen.queryByText(/\d\s?kWh/)).not.toBeInTheDocument();
  });
});

describe('navigation responsive', () => {
  it('ouvre et ferme le menu mobile', async () => {
    mockFetch({ '/alerts': { items: [], limit: 50, offset: 0, has_more: false }, '/settings': { meta: {} } });
    renderWithProviders(
      <AppShell>
        <p>contenu</p>
      </AppShell>,
    );
    expect(screen.queryByRole('dialog', { name: 'Menu de navigation' })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Ouvrir le menu' }));
    const drawer = screen.getByRole('dialog', { name: 'Menu de navigation' });
    expect(within(drawer).getAllByRole('link')).toHaveLength(navItems.length);
    await userEvent.click(within(drawer).getByRole('link', { name: /températures/i }));
    expect(screen.queryByRole('dialog', { name: 'Menu de navigation' })).not.toBeInTheDocument();
  });
});
