import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { SettingsPage } from '@/pages/SettingsPage';
import { mockFetch, renderWithProviders } from './utils';

const energySettings = {
  roles: {
    pv_power: null,
    consumption_power: null,
    grid_import_power: null,
    grid_export_power: null,
    pv_energy_total: null,
    consumption_energy_total: null,
    grid_import_energy_total: null,
    grid_export_energy_total: null,
  },
  tariff: { mode: 'none', base_price: null, peak_price: null, offpeak_price: null, offpeak_hours: [], export_price: null },
  pv_system: { peak_power_kw: null, tilt: 30, azimuth: 0, performance_ratio: 0.8 },
};

describe('configuration énergie : sources de mesure', () => {
  it('propose chaque topic d’un même équipement comme option distincte', async () => {
    mockFetch({
      '/settings': { energy: energySettings, meta: {} },
      '/measurements/sources': [
        { device_id: 'dev-wattmetre', device_name: 'wattmetre', kind: 'power', unit: 'W', topic: 'wattmetre/solaire' },
        { device_id: 'dev-wattmetre', device_name: 'wattmetre', kind: 'power', unit: 'W', topic: 'wattmetre/Victron' },
        { device_id: 'dev-wattmetre', device_name: 'wattmetre', kind: 'energy', unit: 'Wh', topic: 'wattmetre/Linky' },
      ],
    });
    renderWithProviders(<SettingsPage />, { role: 'admin', route: '/settings?tab=energy' });

    const select = (await screen.findByLabelText(/Puissance photovoltaïque/i)) as HTMLSelectElement;
    const options = within(select).getAllByRole('option').map((o) => o.textContent);
    expect(options).toContain('wattmetre — Puissance (W) · wattmetre/solaire');
    expect(options).toContain('wattmetre — Puissance (W) · wattmetre/Victron');
    // Les mesures d'une autre unité ne sont pas proposées pour une puissance.
    expect(options).not.toContain('wattmetre — Énergie (Wh) · wattmetre/Linky');

    // Le choix d’un topic est conservé tel quel dans la valeur du sélecteur.
    const value = JSON.stringify({ device_id: 'dev-wattmetre', kind: 'power', topic: 'wattmetre/solaire' });
    await userEvent.selectOptions(select, value);
    expect(select.value).toBe(value);
  });

  it('ne propose que les mesures de l’unité attendue par la grandeur', async () => {
    mockFetch({
      '/settings': { energy: energySettings, meta: {} },
      '/measurements/sources': [
        { device_id: 'dev-w', device_name: 'wattmetre', kind: 'power', unit: 'W', topic: 'w/p' },
        { device_id: 'dev-w', device_name: 'wattmetre', kind: 'energy', unit: 'Wh', topic: 'w/e' },
        { device_id: 'dev-w', device_name: 'wattmetre', kind: 'voltage', unit: 'V', topic: 'w/v' },
        { device_id: 'dev-clim', device_name: 'CLIM', kind: 'temperature', unit: '°C', topic: 'state/CLIM' },
      ],
    });
    renderWithProviders(<SettingsPage />, { role: 'admin', route: '/settings?tab=energy' });

    const power = (await screen.findByLabelText(/Puissance photovoltaïque/i)) as HTMLSelectElement;
    expect(within(power).getAllByRole('option').map((o) => o.textContent)).toEqual([
      'Non configuré',
      'wattmetre — Puissance (W) · w/p',
    ]);
    const energy = screen.getByLabelText(/Production cumulée/i) as HTMLSelectElement;
    expect(within(energy).getAllByRole('option').map((o) => o.textContent)).toEqual([
      'Non configuré',
      'wattmetre — Énergie (Wh) · w/e',
    ]);
  });

  it('signale une mesure configurée d’unité incompatible', async () => {
    mockFetch({
      '/settings': {
        energy: {
          ...energySettings,
          roles: { ...energySettings.roles, pv_power: { device_id: 'dev-w', kind: 'voltage', topic: 'w/v' } },
        },
        meta: {},
      },
      '/measurements/sources': [{ device_id: 'dev-w', device_name: 'wattmetre', kind: 'voltage', unit: 'V', topic: 'w/v' }],
    });
    renderWithProviders(<SettingsPage />, { role: 'admin', route: '/settings?tab=energy' });

    const select = (await screen.findByLabelText(/Puissance photovoltaïque/i)) as HTMLSelectElement;
    expect(select.value).toBe(JSON.stringify({ device_id: 'dev-w', kind: 'voltage', topic: 'w/v' }));
    expect(within(select).getByText('wattmetre — Tension (V) · w/v — unité incompatible')).toBeInTheDocument();
  });

  it('conserve une mesure configurée dont aucune donnée n’est plus reçue', async () => {
    mockFetch({
      '/settings': {
        energy: {
          ...energySettings,
          roles: { ...energySettings.roles, pv_power: { device_id: 'dev-absent', kind: 'power', topic: 'vieux/topic' } },
        },
        meta: {},
      },
      '/measurements/sources': [],
    });
    renderWithProviders(<SettingsPage />, { role: 'admin', route: '/settings?tab=energy' });

    const select = (await screen.findByLabelText(/Puissance photovoltaïque/i)) as HTMLSelectElement;
    expect(select.value).toBe(JSON.stringify({ device_id: 'dev-absent', kind: 'power', topic: 'vieux/topic' }));
    expect(within(select).getByText('Mesure configurée (aucune donnée reçue)')).toBeInTheDocument();
  });
});
