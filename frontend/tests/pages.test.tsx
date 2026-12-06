import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { AppShell, navItems } from '@/components/layout/AppShell';
import { bridgeSilences, HistoryChart, mergeSeries, yScale } from '@/features/sensors/HistoryChart';
import { formatNumber } from '@/lib/format';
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

  it('relie les capteurs à cadences différentes et relie les silences en pointillés', () => {
    const at = (hm: string) => `2026-10-27T${hm}:00Z`;
    const rows = mergeSeries(
      {
        ...history,
        series: [
          { device_id: 'a', unit: '°C', points: [{ ts: at('10:00'), avg: 20, min: 20, max: 20, count: 1 }, { ts: at('10:10'), avg: 21, min: 21, max: 21, count: 1 }, { ts: at('11:30'), avg: 22, min: 22, max: 22, count: 1 }] },
          { device_id: 'b', unit: '°C', points: [{ ts: at('10:05'), avg: 8, min: 8, max: 8, count: 1 }, { ts: at('10:20'), avg: 9, min: 9, max: 9, count: 1 }] },
        ],
      },
      [
        { id: 'a', label: 'Salon', colorIndex: 0 },
        { id: 'b', label: 'Extérieur', colorIndex: 2 },
      ],
    );
    const byTime = new Map(rows.map((r) => [new Date(r.ts).toISOString().slice(11, 16), r]));
    expect([...byTime.keys()]).toEqual(['10:00', '10:05', '10:10', '10:15', '10:20', '11:30']);
    expect(byTime.get('10:05')).toMatchObject({ a: 20.5, a__est: 1, b: 8 });
    expect(byTime.get('10:10')).toMatchObject({ a: 21, b: 8.33, b__est: 1 });
    // 80 min sans mesure pour « a » : la courbe pleine s'arrête, les pointillés relient ses deux bords.
    expect(byTime.get('10:15')).toMatchObject({ a: null, a__gap: 21.0625 });
    expect(byTime.get('10:20')).toMatchObject({ a: null, a__gap: 21.125 });
    expect(byTime.get('10:10')).toMatchObject({ a: 21, a__gap: 21 });
    expect(byTime.get('11:30')).toMatchObject({ a: 22, a__gap: 22 });
    expect(byTime.get('10:05')!.a__gap).toBeUndefined();
    // Après sa dernière mesure, « b » n'a rien à relier.
    expect(byTime.get('11:30')!.b).toBeUndefined();
    expect(byTime.get('11:30')!.b__gap).toBeUndefined();
  });

  it('relie une mesure isolée entre deux silences', () => {
    const at = (hm: string) => `2026-10-27T${hm}:00Z`;
    const point = (hm: string, avg: number) => ({ ts: at(hm), avg, min: avg, max: avg, count: 1 });
    const rows = mergeSeries(
      { ...history, series: [{ device_id: 'a', unit: '°C', points: [point('09:00', 17), point('09:05', 18), point('12:00', 19), point('16:00', 20), point('16:05', 21)] }] },
      [{ id: 'a', label: 'Buanderie', colorIndex: 0 }],
    );
    const isolated = rows.find((r) => new Date(r.ts).toISOString().slice(11, 16) === '12:00')!;
    // Seule entre deux silences, la mesure de midi ne formait aucun segment : les pointillés la rejoignent.
    expect(isolated).toMatchObject({ a: 19, a__gap: 19 });
    const timeline = rows.filter((r) => r.ts > isolated.ts - 3 * 3600_000 && r.ts < isolated.ts + 4 * 3600_000);
    for (const row of timeline) expect(typeof row.a === 'number' || typeof row.a__gap === 'number').toBe(true);
  });

  it('maintient la valeur pendant un silence en tracé en paliers', () => {
    const rows = bridgeSilences(
      [
        { ts: 0, a: 20 },
        { ts: 10, a: null },
        { ts: 20, a: 22 },
      ],
      ['a'],
      'hold',
    );
    expect(rows[1]).toMatchObject({ a: null, a__gap: 20 });
  });

  it('comble le raccord entre l’aperçu et le détail du zoom sans le modifier', () => {
    const base: Parameters<typeof bridgeSilences>[0] = [
      { ts: 0, a: 20, a__range: [19, 21] },
      { ts: 10, b: 5 },
      { ts: 20, a: 22, a__range: [21, 23] },
    ];
    const rows = bridgeSilences(base, ['a']);
    // Pas de silence, seulement un horodatage d'un autre capteur : trait plein, valeur estimée.
    expect(rows[1]).toMatchObject({ a: 21, a__est: 1, a__range: [20, 22], b: 5 });
    expect(rows[1]!.a__gap).toBeUndefined();
    expect(base[1]).toEqual({ ts: 10, b: 5 });
  });

  it('maintient la dernière mesure entre deux relevés pour le tracé en paliers', () => {
    const at = (hm: string) => `2026-10-27T${hm}:00Z`;
    const rows = mergeSeries(
      {
        ...history,
        series: [
          { device_id: 'a', unit: '°C', points: [{ ts: at('10:00'), avg: 20, min: 19.5, max: 20.5, count: 2 }, { ts: at('10:10'), avg: 21, min: 21, max: 21, count: 1 }] },
          { device_id: 'b', unit: '°C', points: [{ ts: at('10:05'), avg: 8, min: 8, max: 8, count: 1 }] },
        ],
      },
      [
        { id: 'a', label: 'Salon', colorIndex: 0 },
        { id: 'b', label: 'Extérieur', colorIndex: 2 },
      ],
      undefined,
      'hold',
    );
    const between = rows.find((r) => new Date(r.ts).toISOString().slice(11, 16) === '10:05');
    // Une valeur interpolée (20,5) dessinerait une marche que le capteur n'a jamais mesurée.
    expect(between).toMatchObject({ a: 20, a__est: 1, a__range: [19.5, 20.5], b: 8 });
  });

  it('change la forme des courbes et s’en souvient', async () => {
    localStorage.removeItem('shd-history-curve');
    mockFetch({ '/measurements/history': history });
    const chart = <HistoryChart kind="temperature" range="24h" series={[{ id: 'a', label: 'Salon', colorIndex: 0 }]} />;
    const first = renderWithProviders(chart);
    const shapes = await screen.findByRole('group', { name: 'Forme des courbes' });
    expect(within(shapes).getAllByRole('button')).toHaveLength(5);
    expect(within(shapes).getByRole('button', { name: 'Lissée' })).toHaveAttribute('aria-pressed', 'true');
    await userEvent.click(within(shapes).getByRole('button', { name: 'Paliers' }));
    expect(within(shapes).getByRole('button', { name: 'Paliers' })).toHaveAttribute('aria-pressed', 'true');
    expect(within(shapes).getByRole('button', { name: 'Lissée' })).toHaveAttribute('aria-pressed', 'false');
    expect(screen.getByText(/palier : valeur maintenue/)).toBeInTheDocument();
    expect(localStorage.getItem('shd-history-curve')).toBe('step');

    first.unmount();
    renderWithProviders(chart);
    const again = await screen.findByRole('group', { name: 'Forme des courbes' });
    expect(within(again).getByRole('button', { name: 'Paliers' })).toHaveAttribute('aria-pressed', 'true');
    await userEvent.click(within(again).getByRole('button', { name: 'Points' }));
    expect(screen.getByText(/un point par intervalle mesuré/)).toBeInTheDocument();
    expect(screen.queryByText(/pointillés/)).not.toBeInTheDocument();
    // Sans objet dans la vue tableau.
    await userEvent.click(screen.getByRole('button', { name: /tableau/i }));
    expect(within(again).getByRole('button', { name: 'Lissée' })).toBeDisabled();
    localStorage.removeItem('shd-history-curve');
  });

  it('gradue l’axe vertical sans libellés en double', () => {
    for (const values of [[20.2, 20.9], [20, 20], [18.3, 21.6], [41, 67]]) {
      const scale = yScale(values)!;
      const labels = scale.ticks.map((t) => formatNumber(t, scale.digits));
      expect(new Set(labels).size).toBe(labels.length);
      expect(scale.ticks.length).toBeLessThanOrEqual(6);
      expect(scale.domain[0]).toBeLessThanOrEqual(Math.min(...values));
      expect(scale.domain[1]).toBeGreaterThanOrEqual(Math.max(...values));
    }
    expect(yScale([20, 20])!.digits).toBeLessThanOrEqual(1);
    // Plage de confort proche : l'axe l'englobe ; lointaine (capteur extérieur) : ignorée.
    expect(yScale([20.2, 20.9], { min: 19, max: 24 })).toMatchObject({ band: true, domain: [18, 26] });
    const outdoor = yScale([3, 8], { min: 19, max: 24 })!;
    expect(outdoor.band).toBe(false);
    expect(outdoor.domain[1]).toBeLessThan(19);
  });

  it('masque une courbe depuis la légende sans pouvoir tout masquer', async () => {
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
    const salon = await screen.findByRole('button', { name: /salon/i });
    const outside = screen.getByRole('button', { name: /extérieur/i });
    await userEvent.click(salon);
    expect(salon).toHaveAttribute('aria-pressed', 'false');
    await userEvent.click(outside);
    expect(outside).toHaveAttribute('aria-pressed', 'true');
    await userEvent.click(screen.getByRole('button', { name: /tableau/i }));
    expect(within(screen.getByRole('table')).queryByText('20,5')).not.toBeInTheDocument();
  });

  it('convertit l’historique en °F selon la préférence', async () => {
    mockFetch({ '/measurements/history': history });
    renderWithProviders(<HistoryChart kind="temperature" range="24h" temperatureUnit="fahrenheit" series={[{ id: 'a', label: 'Salon', colorIndex: 0 }]} />);
    await userEvent.click(await screen.findByRole('button', { name: /tableau/i }));
    const table = screen.getByRole('table');
    expect(within(table).getByText(/Salon \(°F\)/)).toBeInTheDocument();
    expect(within(table).getByText('68,9')).toBeInTheDocument();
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
  transport: 'mqtt',
  configured: true,
  has_feedback: true,
  missing: [],
  connection: null,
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
    // Modules masquables (babyphone) absents tant qu'ils sont masqués.
    expect(within(drawer).getAllByRole('link')).toHaveLength(navItems.filter((n) => !n.module).length);
    await userEvent.click(within(drawer).getByRole('link', { name: /températures/i }));
    expect(screen.queryByRole('dialog', { name: 'Menu de navigation' })).not.toBeInTheDocument();
  });

  it('range les pages de consultation à part des réglages et du diagnostic', async () => {
    mockFetch({ '/alerts': { items: [], limit: 50, offset: 0, has_more: false }, '/settings': { meta: {} } });
    renderWithProviders(
      <AppShell>
        <p>contenu</p>
      </AppShell>,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Ouvrir le menu' }));
    const drawer = screen.getByRole('dialog', { name: 'Menu de navigation' });
    const linksOf = (group: string) => within(within(drawer).getByRole('group', { name: group })).getAllByRole('link').map((l) => l.textContent);
    expect(linksOf('Surveillance')).toEqual(['Caméras', 'Détecteurs de fumée', 'Alertes et événements']);
    expect(linksOf('Climat et énergie')).toEqual(['Températures', 'Météo', 'Pollens et allergies', 'Photovoltaïque et énergie']);
    expect(linksOf('Pilotage')).toEqual(['Volets roulants', 'Prises et interrupteurs', 'Garage et portail', 'Climatisation']);
    expect(linksOf('Réglages')).toEqual(['Scénarios', 'Pièces et équipements', 'Configuration']);
    expect(linksOf('Diagnostic')).toEqual(['Santé du système', 'Scanner réseau', 'Explorateur MQTT']);
    // Réglages et diagnostic après toutes les pages de consultation.
    const order = within(drawer).getAllByRole('link').map((l) => l.textContent);
    expect(order.indexOf('Scénarios')).toBeGreaterThan(order.indexOf('Garage et portail'));
  });
});
