import { screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { SmokeDetectorsPage } from '@/pages/SmokeDetectorsPage';
import { mockFetch, renderWithProviders, sensor } from './utils';

const now = new Date().toISOString();
const reading = (kind: string, value: number, unit = '') => ({ kind, value, unit, ts: now, ts_source: 'reception' as const, received_at: now, binding_id: 'b1', topic: 'detecteurs/sous-sol' });
const detector = (value: number) =>
  sensor({ device_id: 'smoke1', name: 'shellySmoke sous sol', room_name: 'Sous-sol', readings: [reading('smoke', value), reading('battery', 80, '%')] });

describe('page des détecteurs de fumée', () => {
  it('ne liste que les capteurs qui mesurent de la fumée', async () => {
    mockFetch({ '/sensors': [detector(0), sensor()], '/settings': { meta: {} } });
    renderWithProviders(<SmokeDetectorsPage />);
    expect(await screen.findByTestId('sensor-smoke1')).toBeInTheDocument();
    expect(screen.getByText('Aucune fumée détectée — 1 détecteur surveillé')).toBeInTheDocument();
    expect(screen.queryByTestId('sensor-dev-salon')).not.toBeInTheDocument();
  });

  it('signale une alarme en cours en tête de page', async () => {
    mockFetch({ '/sensors': [detector(1)], '/settings': { meta: {} } });
    renderWithProviders(<SmokeDetectorsPage />);
    const alerts = await screen.findAllByRole('alert');
    expect(alerts[0]).toHaveTextContent('Fumée détectée : Sous-sol');
  });

  it('explique comment ajouter un détecteur quand il n’y en a aucun', async () => {
    mockFetch({ '/sensors': [sensor()], '/settings': { meta: {} } });
    renderWithProviders(<SmokeDetectorsPage />);
    expect(await screen.findByText(/Aucun détecteur de fumée/)).toBeInTheDocument();
  });
});
