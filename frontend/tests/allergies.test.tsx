import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { addDays, correlate, dominant, formatDay, isoDay, levelOf, monthGrid } from '@/lib/pollen';
import { AllergiesPage } from '@/pages/AllergiesPage';
import type { AllergyEntry, AllergyJournal, PollenDay, PollenLevels, WeatherResponse } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const none: PollenLevels = { alder: 0, birch: 0, grass: 0, mugwort: 0, olive: 0, ragweed: 0 };
const today = isoDay(new Date());

const weather = (levels: PollenLevels | null): WeatherResponse => ({
  enabled: true,
  configured: true,
  location_name: 'Mulhouse',
  refresh_minutes: 15,
  stale: false,
  status: { last_attempt_at: null, last_error: null, last_error_at: null, pollen_error: levels ? null : 'service des pollens injoignable' },
  snapshot: {
    provider: 'open-meteo',
    attribution: 'Open-Meteo',
    location: { name: 'Mulhouse', latitude: 47.75, longitude: 7.34 },
    fetched_at: new Date().toISOString(),
    data: {
      timezone: 'Europe/Paris',
      current: { time: null, temperature: 12, apparent_temperature: 11, humidity: 70, precipitation: 0, weather_code: 1, wind_speed: 5, wind_gusts: 10, wind_direction: 180, is_day: true },
      hourly: [],
      daily: [],
      pollen: levels && {
        attribution: 'Pollens : Open-Meteo.com, CAMS',
        current: levels,
        daily: [
          { date: addDays(today, -1), levels: none },
          { date: today, levels },
          { date: addDays(today, 1), levels: { ...levels, grass: 90 } },
        ],
      },
    },
  },
});

const entry = (day: string, severity: number, overrides: Partial<AllergyEntry> = {}): AllergyEntry => ({
  day,
  severity,
  symptoms: [],
  medication: false,
  note: null,
  updated_at: new Date().toISOString(),
  ...overrides,
});

describe('niveaux de pollens', () => {
  it('classe les concentrations selon les seuils de chaque taxon', () => {
    expect(levelOf('grass', null)).toBeNull();
    expect(levelOf('grass', 0.4)).toBe(0);
    expect(levelOf('grass', 12)).toBe(2);
    expect(levelOf('birch', 12)).toBe(2);
    expect(levelOf('grass', 35)).toBe(3);
    expect(levelOf('birch', 35)).toBe(2);
    expect(levelOf('ragweed', 30)).toBe(4);
    expect(dominant({ ...none, birch: 60, grass: 31 })).toMatchObject({ level: 3, taxon: { id: 'birch' } });
    expect(dominant({ ...none, alder: null, birch: null, grass: null, mugwort: null, olive: null, ragweed: null })).toBeNull();
  });

  it('découpe un mois en semaines commençant le lundi', () => {
    const weeks = monthGrid(2026, 9); // octobre 2026 : commence un jeudi
    expect(weeks).toHaveLength(5);
    expect(weeks[0]).toEqual([null, null, null, '2026-10-01', '2026-10-02', '2026-10-03', '2026-10-04']);
    expect(weeks[4]!.filter(Boolean)).toHaveLength(6); // du 26 au 31
    expect(addDays('2026-03-01', -1)).toBe('2026-02-28');
  });

  it('rapproche le ressenti des jours de pollens', () => {
    const days = ['2026-05-01', '2026-05-02', '2026-05-03', '2026-05-04', '2026-05-05', '2026-05-06', '2026-05-07'];
    const pollen: PollenDay[] = days.map((date, i) => ({ date, levels: { ...none, grass: i < 3 ? 60 : 2, birch: i % 2 ? 60 : 1 } }));
    const entries = days.map((d, i) => entry(d, i < 3 ? 3 : 1));
    const [first, ...rest] = correlate(entries, pollen);
    expect(first).toMatchObject({ taxon: { id: 'grass' }, highDays: 3, lowDays: 4, highAvg: 3, lowAvg: 1 });
    expect(rest.map((c) => c.taxon.id)).toEqual(['birch']);
    expect(correlate(entries.slice(0, 4), pollen), 'trop peu de jours sans graminées').toEqual([]);
  });
});

describe('page pollens et allergies', () => {
  const journal = (entries: AllergyEntry[]): AllergyJournal => ({
    from: today,
    to: today,
    entries,
    pollen: [{ date: today, levels: { ...none, grass: 45 } }],
  });

  it('affiche les pollens prévus et enregistre le ressenti du jour', async () => {
    const fetch = mockFetch({
      '/weather': weather({ ...none, grass: 45, birch: 4.2 }),
      '/allergies': journal([]),
      [`PUT /allergies/${today}`]: entry(today, 3),
    });
    renderWithProviders(<AllergiesPage />, { role: 'viewer' });

    const now = await screen.findByRole('list', { name: 'Pollens actuels' });
    const grass = within(now).getByText('Graminées').closest('li')!;
    expect(within(grass).getByText('Élevé')).toBeInTheDocument();
    expect(within(grass).getByText('45 grains/m³')).toBeInTheDocument();
    expect(within(now).getByText('4,2 grains/m³')).toBeInTheDocument();
    const forecast = screen.getByRole('table', { name: 'Pic de pollens prévu par jour' });
    expect(within(forecast).getAllByRole('columnheader')).toHaveLength(3); // taxon, aujourd'hui, demain
    expect(within(forecast).getByText('Très élevé')).toBeInTheDocument();

    const cell = await screen.findByRole('button', { name: new RegExp(`^${formatDay(today)} — non noté — pollens : élevé \\(graminées\\)`) });
    await userEvent.click(cell);
    const dialog = await screen.findByRole('dialog', { name: `Ressenti du ${formatDay(today)}` });
    expect(within(dialog).getByText(/graminées élevé \(45 grains\/m³\)/)).toBeInTheDocument();
    const save = within(dialog).getByRole('button', { name: 'Enregistrer' });
    expect(save).toBeDisabled();
    await userEvent.click(within(dialog).getByRole('radio', { name: /Forte/ }));
    await userEvent.click(within(dialog).getByRole('checkbox', { name: 'Éternuements' }));
    await userEvent.click(within(dialog).getByRole('checkbox', { name: 'Yeux qui piquent' }));
    await userEvent.click(within(dialog).getByRole('checkbox', { name: 'Éternuements' }));
    await userEvent.click(within(dialog).getByRole('switch', { name: /traitement pris/i }));
    await userEvent.type(within(dialog).getByRole('textbox', { name: 'Note' }), '  Tonte de la pelouse ');
    await userEvent.click(save);

    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT')!;
    expect(String(put[0])).toContain(`/allergies/${today}`);
    expect(JSON.parse(String(put[1]?.body))).toEqual({ severity: 3, symptoms: ['itchy_eyes'], medication: true, note: 'Tonte de la pelouse' });
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('montre les jours notés et l’erreur de récupération des pollens', async () => {
    mockFetch({ '/weather': weather(null), '/allergies': journal([entry(today, 4, { medication: true })]) });
    renderWithProviders(<AllergiesPage />, { role: 'viewer' });
    expect(await screen.findByText('service des pollens injoignable')).toBeInTheDocument();
    expect(await screen.findByRole('button', { name: new RegExp(`^${formatDay(today)} — ressenti : Très forte — traitement pris`) })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Mois suivant' })).toBeDisabled();
    expect(screen.getByText(/1 jour noté ce mois-ci · traitement pris 1 jour/)).toBeInTheDocument();
  });

  it('réserve le journal aux comptes connectés', async () => {
    mockFetch({ '/weather': weather(none) });
    renderWithProviders(<AllergiesPage />, { role: null });
    expect(await screen.findByText('Journal réservé aux comptes')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /noter aujourd/i })).not.toBeInTheDocument();
  });
});
