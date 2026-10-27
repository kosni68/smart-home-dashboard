import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import { AdviceContent } from '@/features/comfort/VentilationAdvice';
import { playbackUrl, recordingDuration } from '@/features/cameras/Recordings';
import { isWithin, loadKioskPrefs, saveKioskPrefs, defaultKioskPrefs } from '@/features/kiosk/kiosk';
import { mergeSeries } from '@/features/sensors/HistoryChart';
import { SensorCard } from '@/features/sensors/SensorCard';
import { formatEuro } from '@/lib/format';
import { AlertsPage } from '@/pages/AlertsPage';
import { EnergyPage } from '@/pages/EnergyPage';
import { SettingsPage } from '@/pages/SettingsPage';
import type { ComfortReport, EnergySummary, HistoryResponse, KindInfo } from '@/types/api';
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
    settings: { temperature_min: 19, temperature_max: 24, humidity_min: 35, humidity_max: 60 },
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
  it('construit l’adresse de relecture avec une marge autour de l’événement', () => {
    const r = { path_name: 'cam-abc-rec', started_at: '2026-10-27T10:00:00Z', ends_at: '2026-10-27T10:01:00Z', stopped_at: '2026-10-27T10:00:30Z' };
    expect(recordingDuration(r)).toBe(30);
    const url = new URL(playbackUrl(r), 'http://x');
    expect(url.pathname).toBe('/media/playback/get');
    expect(url.searchParams.get('path')).toBe('cam-abc-rec');
    expect(url.searchParams.get('start')).toBe('2026-10-27T09:59:58.000Z');
    expect(url.searchParams.get('duration')).toBe('34');
    expect(url.searchParams.get('format')).toBe('mp4');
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
