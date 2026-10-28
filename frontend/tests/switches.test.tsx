import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { SwitchConfigForm, emptySwitchConfig } from '@/features/devices/SwitchConfigForm';
import { SwitchesPage } from '@/pages/SwitchesPage';
import type { SwitchConfig, SwitchView } from '@/types/api';
import { mockFetch, renderWithProviders, sensor } from './utils';

const plug: SwitchView = {
  id: 'plug-1',
  name: 'Prise lave-linge',
  room_id: null,
  enabled: true,
  configured: true,
  has_feedback: true,
  missing: [],
  state: { device_id: 'plug-1', state: null, position: null, on: true, reported_at: new Date().toISOString() },
  last_command: null,
  pending_command: null,
};

describe('prises et interrupteurs', () => {
  it('éteint une prise allumée et affiche sa puissance', async () => {
    const fetch = mockFetch({
      '/switches': [plug],
      '/settings': { security: { device_commands_enabled: true }, meta: {} },
      '/rooms': [],
      '/sensors': [sensor({ device_id: 'plug-1', readings: [{ kind: 'power', value: 412.4, unit: 'W', ts: new Date().toISOString(), ts_source: 'reception', received_at: new Date().toISOString(), binding_id: 'b', topic: 't' }] })],
      'POST /devices/plug-1/commands': { id: 'c1', device_id: 'plug-1', command: 'off', value: null, status: 'sent', source: 'user:admin', error: null, requested_at: new Date().toISOString(), sent_at: null, confirmed_at: null },
    });
    renderWithProviders(<SwitchesPage />);
    expect(await screen.findByText('412 W')).toBeInTheDocument();
    await userEvent.click(await screen.findByRole('button', { name: 'Éteindre « Prise lave-linge »' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true));
    const post = fetch.mock.calls.find(([, init]) => init?.method === 'POST')!;
    expect(JSON.parse(String(post[1]?.body))).toEqual({ command: 'off' });
  });

  it('propose les deux commandes quand l’état est inconnu, désactivées pour un lecteur', async () => {
    mockFetch({ '/switches': [{ ...plug, state: null }], '/settings': { security: { device_commands_enabled: true }, meta: {} }, '/rooms': [], '/sensors': [] });
    renderWithProviders(<SwitchesPage />, { role: 'viewer' });
    expect(await screen.findByRole('button', { name: 'Allumer « Prise lave-linge »' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Éteindre « Prise lave-linge »' })).toBeDisabled();
    expect(screen.getByText('Réservé aux administrateurs')).toBeInTheDocument();
  });

  it('préremplit la configuration d’une prise Shelly sur demande', async () => {
    let latest: SwitchConfig = emptySwitchConfig;
    function Harness() {
      const [config, setConfig] = useState<SwitchConfig>(emptySwitchConfig);
      latest = config;
      return <SwitchConfigForm config={config} onChange={setConfig} />;
    }
    renderWithProviders(<Harness />);
    expect(screen.getByRole('button', { name: 'Appliquer' })).toBeDisabled();
    await userEvent.type(screen.getByRole('textbox', { name: 'Identifiant du module' }), 'shellyplusplugs-a1');
    await userEvent.click(screen.getByRole('button', { name: 'Appliquer' }));
    expect(latest.command_topic).toBe('shellyplusplugs-a1/command/switch:0');
    expect(latest.state_path).toBe('output');
    expect(latest.state_on).toEqual(['true']);
  });
});
