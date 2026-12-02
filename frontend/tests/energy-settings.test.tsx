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

    // Le choix d’un topic est conservé tel quel dans la valeur du sélecteur.
    const value = JSON.stringify({ device_id: 'dev-wattmetre', kind: 'power', topic: 'wattmetre/solaire' });
    await userEvent.selectOptions(select, value);
    expect(select.value).toBe(value);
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
