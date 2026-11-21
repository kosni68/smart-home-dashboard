import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import { AdviceContent } from '@/features/comfort/VentilationAdvice';
import { api } from '@/api/endpoints';
import { recordingDuration } from '@/features/cameras/Recordings';
import { isWithin, loadKioskPrefs, saveKioskPrefs, defaultKioskPrefs } from '@/features/kiosk/kiosk';
import { defaultKioskLayout, defaultOverviewLayout, loadKioskLayout, loadOverviewLayout, moveWidget, stepRows, stepSize, type OverviewLayout } from '@/features/overview/layout';
import { mergeSeries } from '@/features/sensors/HistoryChart';
import { SensorCard } from '@/features/sensors/SensorCard';
import { formatEuro } from '@/lib/format';
import { AlertsPage } from '@/pages/AlertsPage';
import { EnergyPage } from '@/pages/EnergyPage';
import { KioskPage } from '@/pages/KioskPage';
import { OverviewPage } from '@/pages/OverviewPage';
import { SettingsPage } from '@/pages/SettingsPage';
import type { ComfortReport, EnergySummary, HistoryResponse, KindInfo, Overview } from '@/types/api';
import { mockFetch, renderWithProviders, sensor } from './utils';

afterEach(() => localStorage.clear());

describe('minimums et maximums', () => {
  it('conserve min et max de chaque intervalle pour la bande du graphique', () => {
    const history: HistoryResponse = {
      kind: 'temperature',
      from: '2026-10-26T12:00:00Z',
      to: '2026-10-27T12:00:00Z',
      bucket_seconds: 1800,
      source: 'raw',
      series: [{ device_id: 'a', unit: '°C', points: [{ ts: '2026-10-27T10:00:00Z', avg: 20.456, min: 19.8, max: 21.04, count: 6 }] }],
    };
    const [row] = mergeSeries(history, [{ id: 'a', label: 'Salon', colorIndex: 0 }]);
    expect(row).toMatchObject({ a: 20.46, a__min: 19.8, a__max: 21.04, a__range: [19.8, 21.04] });
  });

  it('affiche les extrêmes du jour sur la carte capteur', () => {
    renderWithProviders(
      <SensorCard
        sensor={sensor()}
        extremes={{ device_id: 'dev-salon', min: 18.24, min_ts: '2026-10-27T05:40:00Z', max: 22.06, max_ts: '2026-10-27T14:10:00Z', count: 40 }}
      />,
    );
    const line = screen.getByLabelText('Minimum et maximum du jour');
    expect(line).toHaveTextContent('18,2 °C');
    expect(line).toHaveTextContent('22,1 °C');
  });
});

describe('aération', () => {
  const report: ComfortReport = {
    settings: { temperature_min: 19, temperature_max: 24, humidity_min: 35, humidity_max: 60, night_start: '20:00', night_end: '07:00' },
    outdoor: { source: 'sensor', air: { temperature: 3, humidity: 90, absolute_humidity: 5.4, dew_point: 1.5 }, raining: false, wind_gusts: null },
    rooms: [
      {
        device_id: 'd1',
        name: 'Capteur chambre',
        room_name: 'Chambre des jumeaux',
        indoor: { temperature: 21, humidity: 68, absolute_humidity: 12.4, dew_point: 14.8 },
        advice: { verdict: 'brief', summary: 'Aérez brièvement (5 à 10 min)', pros: ["évacuer l'humidité (68 %)"], cons: [] },
      },
    ],
    reason: null,
  };

  it('présente le verdict, les arguments et l’air extérieur', () => {
    renderWithProviders(<AdviceContent report={report} unit="celsius" />);
    expect(screen.getByText('Chambre des jumeaux')).toBeInTheDocument();
    expect(screen.getByText('Aérez brièvement (5 à 10 min)')).toBeInTheDocument();
    expect(screen.getByText(/évacuer l'humidité/)).toBeInTheDocument();
    expect(screen.getByText(/Dehors \(capteur\)/)).toHaveTextContent('5,4 g/m³');
  });

  it('explique l’absence de conseil', () => {
    renderWithProviders(<AdviceContent report={{ ...report, outdoor: null, rooms: [], reason: 'aucune donnée extérieure récente' }} unit="celsius" />);
    expect(screen.getByText('Conseil indisponible')).toBeInTheDocument();
    expect(screen.getByText(/aucune donnée extérieure récente/)).toBeInTheDocument();
  });
});

describe('enregistrements vidéo', () => {
  it('mesure la durée et relit la vidéo via le backend', () => {
    const r = { started_at: '2026-10-27T10:00:00Z', ends_at: '2026-10-27T10:01:00Z', stopped_at: '2026-10-27T10:00:30Z' };
    expect(recordingDuration(r)).toBe(30);
    expect(recordingDuration({ ...r, stopped_at: null })).toBe(60);
    // Le backend choisit le début réellement enregistré (MediaMTX répond 404 sinon).
    expect(api.recordingVideoUrl('abc')).toBe('/api/recordings/abc/video');
  });
});

describe('mode kiosque', () => {
  const at = (h: number, m: number) => new Date(2026, 9, 27, h, m);

  it('gère une veille de nuit qui passe minuit', () => {
    expect(isWithin(at(23, 0), '22:30', '06:30')).toBe(true);
    expect(isWithin(at(3, 15), '22:30', '06:30')).toBe(true);
    expect(isWithin(at(6, 30), '22:30', '06:30')).toBe(false);
    expect(isWithin(at(12, 0), '22:30', '06:30')).toBe(false);
    expect(isWithin(at(13, 0), '12:00', '14:00')).toBe(true);
    expect(isWithin(at(13, 0), '12:00', '12:00')).toBe(false);
    expect(isWithin(at(13, 0), 'n/a', '14:00')).toBe(false);
  });

  it('conserve des préférences valides par appareil', () => {
    expect(loadKioskPrefs()).toEqual(defaultKioskPrefs);
    saveKioskPrefs({ ...defaultKioskPrefs, cameraId: 'cam-1', nightStart: '23:00' });
    expect(loadKioskPrefs()).toMatchObject({ cameraId: 'cam-1', nightStart: '23:00' });
    localStorage.setItem('shd-kiosk', JSON.stringify({ nightStart: '25:99', keepAwake: 'oui' }));
    expect(loadKioskPrefs()).toMatchObject({ nightStart: defaultKioskPrefs.nightStart, keepAwake: true });
    localStorage.setItem('shd-kiosk', '{pas du json');
    expect(loadKioskPrefs()).toEqual(defaultKioskPrefs);
  });
});

describe('styles d’affichage', () => {
  afterEach(() => {
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.style;
  });

  it('applique et mémorise le style choisi, en imposant le sombre si le style l’exige', async () => {
    localStorage.setItem('shd-theme', 'light');
    renderWithProviders(<SettingsPage />, { role: 'viewer' });
    const styles = screen.getByRole('radiogroup', { name: 'Style' });
    const modes = screen.getByRole('radiogroup', { name: 'Mode' });
    expect(within(styles).getByRole('radio', { name: 'Classique' })).toHaveAttribute('aria-checked', 'true');
    // Les styles sont rangés par catégorie.
    const tech = within(styles).getByRole('group', { name: 'Informatique et geek' });
    expect(within(tech).getByRole('radio', { name: 'Geek' })).toBeInTheDocument();
    expect(within(tech).queryByRole('radio', { name: 'Classique' })).not.toBeInTheDocument();

    await userEvent.click(within(styles).getByRole('radio', { name: 'Geek' }));
    expect(within(styles).getByRole('radio', { name: 'Geek' })).toHaveAttribute('aria-checked', 'true');
    expect(document.documentElement.dataset.style).toBe('geek');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(localStorage.getItem('shd-style')).toBe('geek');
    expect(within(modes).getByRole('radio', { name: 'Clair' })).toBeDisabled();

    // Un style clair ou sombre reprend le mode choisi.
    await userEvent.click(within(styles).getByRole('radio', { name: 'Militaire' }));
    expect(document.documentElement.dataset.style).toBe('military');
    expect(document.documentElement.dataset.theme).toBe('light');
    await userEvent.click(within(modes).getByRole('radio', { name: 'Sombre' }));
    expect(document.documentElement.dataset.theme).toBe('dark');
  });

  it('retombe sur le style Classique si la valeur enregistrée est inconnue', () => {
    localStorage.setItem('shd-style', 'fluo');
    renderWithProviders(<SettingsPage />, { role: 'viewer' });
    expect(document.documentElement.dataset.style).toBe('classic');
  });
});

describe('vue d’ensemble personnalisable', () => {
  const ids = (layout: OverviewLayout) => layout.map((w) => w.id);

  it('valide la disposition enregistrée et y ajoute les blocs manquants', () => {
    expect(loadOverviewLayout()).toEqual(defaultOverviewLayout);
    localStorage.setItem(
      'shd-overview-layout',
      JSON.stringify({
        version: 1,
        widgets: [
          { id: 'events', size: 'half', hidden: true },
          { id: 'inconnu', size: 'full', hidden: false },
          { id: 'events', size: 'full', hidden: false },
          { id: 'cameras', size: 'géante', rows: 9, hidden: 'non' },
          { id: 'plan', size: 'five-sixths', rows: 3, hidden: false },
          // Bloc du kiosque : inconnu de la vue d'ensemble.
          { id: 'house-mode', size: 'third', rows: 1, hidden: false },
        ],
      }),
    );
    const layout = loadOverviewLayout();
    expect(layout).toHaveLength(defaultOverviewLayout.length);
    // Disposition d'une version antérieure, sans hauteur : une ligne.
    expect(layout.find((w) => w.id === 'events')).toEqual({ id: 'events', size: 'half', rows: 1, hidden: true });
    expect(layout.find((w) => w.id === 'cameras')).toEqual({ id: 'cameras', size: 'two-thirds', rows: 1, hidden: false });
    expect(layout.find((w) => w.id === 'plan')).toEqual({ id: 'plan', size: 'five-sixths', rows: 3, hidden: false });
    expect(ids(layout)).not.toContain('house-mode');
    expect(ids(layout).indexOf('events')).toBeLessThan(ids(layout).indexOf('cameras'));
    // Un bloc absent reprend sa place après son prédécesseur par défaut.
    expect(ids(layout)[0]).toBe('stat-outdoor');
    expect(ids(layout).indexOf('alerts')).toBe(ids(layout).indexOf('cameras') + 1);

    localStorage.setItem('shd-overview-layout', JSON.stringify({ version: 99, widgets: [] }));
    expect(loadOverviewLayout()).toEqual(defaultOverviewLayout);
    localStorage.setItem('shd-overview-layout', '{pas du json');
    expect(loadOverviewLayout()).toEqual(defaultOverviewLayout);
  });

  it('déplace un bloc et borne sa largeur', () => {
    const forward = ids(moveWidget(defaultOverviewLayout, 'stat-outdoor', 'temperatures'));
    expect(forward.slice(0, 5)).toEqual(['stat-weather', 'stat-sensors', 'stat-alerts', 'temperatures', 'stat-outdoor']);
    const backward = ids(moveWidget(defaultOverviewLayout, 'events', 'stat-outdoor'));
    expect(backward.slice(0, 2)).toEqual(['events', 'stat-outdoor']);
    expect(moveWidget(defaultOverviewLayout, 'events', 'events')).toBe(defaultOverviewLayout);
    expect(stepSize('quarter', -1)).toBe('sixth');
    expect(stepSize('sixth', -1)).toBe('sixth');
    expect(stepSize('third', 1)).toBe('half');
    expect(stepSize('two-thirds', 1)).toBe('three-quarters');
    expect(stepSize('five-sixths', 1)).toBe('full');
    expect(stepSize('full', 1)).toBe('full');
    expect(stepRows(1, -1)).toBe(1);
    expect(stepRows(1, 1)).toBe(2);
    expect(stepRows(4, 1)).toBe(4);
  });

  it('masque, élargit et réinitialise les blocs depuis la page', async () => {
    const overview = {
      server_time: new Date().toISOString(),
      sensors: [],
      mqtt: { state: 'connected', last_message_at: null },
      cameras: [],
      weather: { enabled: false, configured: false, location_name: null, refresh_minutes: 15, snapshot: null, status: { last_attempt_at: null, last_error: null, last_error_at: null }, stale: false },
      energy_configured: false,
      active_alerts: [],
      active_alert_count: 0,
      recent_events: [],
      gateway: { enabled: false, reachable: false, version: null, last_check_at: null, last_error: null, last_sync_at: null, managed_paths: 0 },
    } as unknown as Overview;
    mockFetch({ '/overview': overview, '/settings': { meta: {} }, '/measurements/extremes': { items: [] } });
    renderWithProviders(<OverviewPage />, { role: 'viewer' });
    expect(await screen.findByRole('heading', { name: 'Énergie' })).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Personnaliser' }));
    expect(screen.getByRole('button', { name: /disposition par défaut/i })).toBeDisabled();
    // Rien à afficher sans capteur : le bloc Aération reste disponible en personnalisation.
    expect(screen.getByRole('button', { name: 'Déplacer le bloc « Aération »' })).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Masquer le bloc « Énergie »' }));
    await userEvent.click(screen.getByRole('button', { name: 'Élargir le bloc « Système »' }));
    expect(screen.getByRole('button', { name: 'Réduire la hauteur du bloc « Système »' })).toBeDisabled();
    await userEvent.click(screen.getByRole('button', { name: 'Augmenter la hauteur du bloc « Système »' }));
    const tray = screen.getByRole('region', { name: 'Blocs masqués' });
    expect(within(tray).getByRole('button', { name: 'Afficher le bloc « Énergie »' })).toBeInTheDocument();
    expect(loadOverviewLayout().find((w) => w.id === 'energy')?.hidden).toBe(true);
    expect(loadOverviewLayout().find((w) => w.id === 'system')).toMatchObject({ size: 'half', rows: 2 });

    await userEvent.click(screen.getByRole('button', { name: 'Terminer' }));
    expect(screen.queryByRole('heading', { name: 'Énergie' })).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Aération' })).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Système' })).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Personnaliser' }));
    await userEvent.click(screen.getByRole('button', { name: /disposition par défaut/i }));
    await userEvent.click(screen.getByRole('button', { name: 'Terminer' }));
    expect(screen.getByRole('heading', { name: 'Énergie' })).toBeInTheDocument();
    expect(loadOverviewLayout()).toEqual(defaultOverviewLayout);
  });
});

describe('kiosque personnalisable', () => {
  const overview = {
    server_time: new Date().toISOString(),
    sensors: [sensor()],
    mqtt: { state: 'connected', last_message_at: null },
    cameras: [],
    weather: { enabled: false, configured: false, location_name: null, refresh_minutes: 15, snapshot: null, status: { last_attempt_at: null, last_error: null, last_error_at: null }, stale: false },
    energy_configured: false,
    active_alerts: [],
    active_alert_count: 0,
    recent_events: [],
    gateway: { enabled: false, reachable: false, version: null, last_check_at: null, last_error: null, last_sync_at: null, managed_paths: 0 },
  } as unknown as Overview;

  it('propose les blocs de la vue d’ensemble, masqués, dans une disposition distincte', () => {
    expect(loadKioskLayout()).toEqual(defaultKioskLayout);
    const visible = defaultKioskLayout.filter((w) => !w.hidden).map((w) => w.id);
    // Le babyphone n'apparaît que si le module est affiché (exclu sinon).
    expect(visible).toEqual(['kiosk-rooms', 'house-mode', 'ventilation', 'kiosk-camera', 'babyphone']);
    expect(defaultKioskLayout.find((w) => w.id === 'kiosk-rooms')?.rows).toBe(2);
    expect(defaultKioskLayout.find((w) => w.id === 'plan')?.hidden).toBe(true);
    // Chaque bloc de la vue d'ensemble y figure une seule fois.
    expect(new Set(defaultKioskLayout.map((w) => w.id)).size).toBe(defaultKioskLayout.length);
    expect(defaultOverviewLayout.every((w) => defaultKioskLayout.some((k) => k.id === w.id))).toBe(true);
  });

  it('masque et affiche des blocs du kiosque sans toucher à la vue d’ensemble', async () => {
    localStorage.setItem('shd-kiosk', JSON.stringify({ nightEnabled: false }));
    mockFetch({ '/overview': overview, '/settings': { meta: {} }, '/measurements/extremes': { items: [] } });
    renderWithProviders(<KioskPage />, { role: 'viewer' });
    expect(await screen.findByRole('heading', { name: 'Mode de la maison' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Températures' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Système' })).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Personnaliser la disposition' }));
    expect(screen.getByRole('button', { name: /disposition par défaut/i })).toBeDisabled();
    // Sans caméra choisie, le bloc explique où la sélectionner.
    expect(screen.getByText(/sélectionnez-la dans les réglages du kiosque/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Masquer le bloc « Mode de la maison »' }));
    await userEvent.click(within(screen.getByRole('region', { name: 'Blocs masqués' })).getByRole('button', { name: 'Afficher le bloc « Système »' }));
    await userEvent.click(screen.getByRole('button', { name: 'Terminer' }));

    expect(screen.queryByRole('heading', { name: 'Mode de la maison' })).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Système' })).toBeInTheDocument();
    expect(loadKioskLayout().find((w) => w.id === 'system')?.hidden).toBe(false);
    expect(localStorage.getItem('shd-overview-layout')).toBeNull();
  });
});

describe('règles d’alerte sur une mesure', () => {
  const kinds: KindInfo[] = [
    { key: 'temperature', label: 'Température', unit: '°C', min: -80, max: 100 },
    { key: 'humidity', label: 'Humidité', unit: '%', min: 0, max: 100 },
    { key: 'battery', label: 'Batterie', unit: '%', min: 0, max: 100 },
    { key: 'energy', label: 'Énergie', unit: 'Wh', min: 0, max: 1e12 },
  ];

  it('propose le type de mesure, le seuil dans son unité et l’hystérésis', async () => {
    let created: unknown = null;
    mockFetch({
      '/alert-rules': [],
      'POST /alert-rules': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'r1' };
      },
      '/devices': [],
      '/cameras': [],
      '/measurements/kinds': kinds,
    });
    renderWithProviders(<AlertsPage />, { route: '/alerts?tab=rules' });
    await userEvent.click(await screen.findByRole('button', { name: /nouvelle règle/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Batterie faible');
    await userEvent.selectOptions(within(dialog).getByLabelText('Type'), 'measurement_low');
    const measure = within(dialog).getByLabelText('Type de mesure');
    expect(within(measure).queryByRole('option', { name: /énergie/i })).not.toBeInTheDocument();
    expect(within(measure).queryByRole('option', { name: /température/i })).not.toBeInTheDocument();
    expect(within(dialog).getByLabelText('Seuil (%)')).toHaveValue(15);
    expect(within(dialog).getByLabelText('Hystérésis (%)')).toHaveValue(5);
    await userEvent.selectOptions(measure, 'humidity');
    expect(within(dialog).getByLabelText('Seuil (%)')).toHaveValue(35);
    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(created).toMatchObject({ kind: 'measurement_low', measurement_kind: 'humidity', threshold: 35, hysteresis: 3 }));
  });
});

describe('coût et prévision photovoltaïque', () => {
  const base: EnergySummary = {
    configured: true,
    roles: {
      pv_power: null,
      consumption_power: null,
      grid_import_power: null,
      grid_export_power: null,
      pv_energy_total: null,
      consumption_energy_total: null,
      grid_import_energy_total: { device_id: 'm', kind: 'grid_import_energy' },
      grid_export_energy_total: null,
    },
    current: [],
    today: { pv_wh: null, consumption_wh: null, grid_import_wh: 5200, grid_export_wh: null },
    self_consumption: { rate: null, self_consumed_wh: null, reason: 'x' },
    tariff_mode: 'peak_offpeak',
    cost: {
      mode: 'peak_offpeak',
      basis: 'grid_import',
      today: { energy_wh: 5200, peak_wh: 3000, offpeak_wh: 2200, cost: 1.25 },
      month: { energy_wh: 250_000, peak_wh: 150_000, offpeak_wh: 100_000, cost: 60.5 },
      export_today: null,
      export_month: null,
    },
    cost_reason: null,
    pv_forecast: {
      peak_power_kw: 3,
      days: [{ date: '2099-01-01', energy_wh: 9600 }],
      hourly: [{ time: '2099-01-01T12:00', power_w: 1500 }],
    },
  };

  it('affiche le coût en euros et la production estimée', async () => {
    mockFetch({ '/energy/summary': base, '/energy/history': { role: 'grid_import_energy_total', period: 'day', unit: 'Wh', series: [] } });
    renderWithProviders(<EnergyPage />);
    expect(await screen.findByText(/^1,25\s?€$/)).toBeInTheDocument();
    expect(screen.getByText(/^60,50\s?€$/)).toBeInTheDocument();
    expect(screen.getByText(/HP 3,00\s?kWh, HC 2,20\s?kWh/)).toBeInTheDocument();
    const days = screen.getByRole('list', { name: 'Production estimée par jour' });
    expect(within(days).getByText(/9,60\s?kWh/)).toBeInTheDocument();
  });

  it('explique pourquoi le coût n’est pas calculable', async () => {
    mockFetch({
      '/energy/summary': { ...base, configured: false, cost: null, cost_reason: 'un compteur cumulé est nécessaire', pv_forecast: null },
    });
    renderWithProviders(<EnergyPage />);
    expect(await screen.findByText(/coût non calculable : un compteur cumulé est nécessaire/i)).toBeInTheDocument();
  });

  it('formate les euros', () => {
    expect(formatEuro(12.3)).toMatch(/^12,30\s?€$/);
    expect(formatEuro(null)).toBe('—');
  });
});
