import { screen, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { ComfortInsightsPanel, describeNight } from '@/features/comfort/ComfortInsights';
import type { ComfortInsights } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const insights: ComfortInsights = {
  settings: { temperature_min: 19, temperature_max: 24, humidity_min: 35, humidity_max: 60, night_start: '20:00', night_end: '07:00' },
  night: { from: '2026-10-26T19:00:00Z', to: '2026-10-27T06:00:00Z' },
  rooms: [
    {
      device_id: 'jumeaux',
      name: 'Capteur',
      room_name: 'Chambre des jumeaux',
      night: {
        temperature: { min: 17.4, max: 20.1, avg: 18.6, below_seconds: 4800, above_seconds: 0, covered_seconds: 39600, samples: 60 },
        humidity: { min: 55, max: 68, avg: 61, below_seconds: 0, above_seconds: 7200, covered_seconds: 39600, samples: 60 },
      },
      mold: { level: 'moderate', avg_humidity_7d: 63, humid_hours_7d: 20, observed_hours_7d: 168, cold_spot_humidity: 82, reasons: ['humidité moyenne de 63 % sur 7 jours'] },
    },
    {
      device_id: 'salon',
      name: 'Salon',
      room_name: null,
      night: { temperature: null, humidity: null },
      mold: { level: null, avg_humidity_7d: null, humid_hours_7d: null, observed_hours_7d: 3, cold_spot_humidity: null, reasons: [] },
    },
  ],
};

describe('nuit et humidité', () => {
  it('résume la nuit et le risque de moisissure de chaque pièce', async () => {
    mockFetch({ '/comfort/insights': insights });
    renderWithProviders(<ComfortInsightsPanel unit="celsius" />);
    const twins = await screen.findByRole('article', { name: 'Chambre des jumeaux' });
    expect(within(twins).getByText(/1 h 20 min sous 19/)).toBeInTheDocument();
    expect(within(twins).getByText(/jamais au-dessus de 24/)).toBeInTheDocument();
    expect(within(twins).getByText('Risque modéré')).toBeInTheDocument();
    expect(within(twins).getByText(/≈ 82 % estimés/)).toBeInTheDocument();
    const salon = screen.getByRole('article', { name: 'Salon' });
    expect(within(salon).getByText('Aucune mesure cette nuit-là.')).toBeInTheDocument();
    expect(within(salon).getByText('Données insuffisantes')).toBeInTheDocument();
  });

  it('nomme la nuit couverte', () => {
    expect(describeNight({ from: '2026-10-26T19:00:00Z', to: '2026-10-27T06:00:00Z' })).toMatch(/^Nuit du 26 au 27 octobre, \d\d:00 → \d\d:00$/);
  });
});
