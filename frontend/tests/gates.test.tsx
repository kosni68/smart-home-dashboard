import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { scenarioCommandsFor } from '@/features/devices/commands';
import { GateConfigForm, emptyGateConfig } from '@/features/devices/GateConfigForm';
import { gateCommands, needsConfirmation } from '@/features/devices/GateControls';
import { GatesPage } from '@/pages/GatesPage';
import type { GateConfig, GateView, PhysicalState } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const at = (state: PhysicalState | null) => (state ? { device_id: 'garage', state, position: null, reported_at: new Date().toISOString() } : null);

const garage: GateView = {
  id: 'garage',
  name: 'Porte du garage',
  kind: 'garage_door',
  room_id: null,
  enabled: true,
  control: 'pulse',
  can_stop: false,
  pedestrian: false,
  configured: true,
  has_feedback: true,
  missing: [],
  state: at('closed'),
  last_command: null,
  pending_command: null,
};

const settings = { security: { device_commands_enabled: true }, meta: {} };
const record = (command: string) => ({ id: 'c1', device_id: 'garage', command, value: null, status: 'sent', source: 'user:admin', error: null, requested_at: new Date().toISOString(), sent_at: null, confirmed_at: null });

describe('porte de garage et portail', () => {
  it('en impulsion, ne propose que le sens permis par l’état rapporté', () => {
    expect(gateCommands(garage)).toEqual(['open', 'pulse']);
    expect(gateCommands({ ...garage, state: at('open') })).toEqual(['close', 'pulse']);
    expect(gateCommands({ ...garage, state: null })).toEqual(['pulse']);
    expect(gateCommands({ ...garage, state: at('closing') })).toEqual(['pulse']);
    expect(gateCommands({ ...garage, state: at('open'), pending_command: 'c1' })).toEqual(['pulse']);
    const gate: GateView = { ...garage, kind: 'gate', control: 'separate', can_stop: true, pedestrian: true };
    expect(gateCommands(gate)).toEqual(['open', 'stop', 'close', 'pedestrian']);
  });

  it('demande confirmation avant ce qui peut ouvrir, jamais pour arrêter', () => {
    expect(needsConfirmation('open', 'closed')).toBe(true);
    expect(needsConfirmation('pedestrian', 'closed')).toBe(true);
    expect(needsConfirmation('pulse', 'closed')).toBe(true);
    expect(needsConfirmation('pulse', null)).toBe(true);
    expect(needsConfirmation('pulse', 'closing')).toBe(false);
    expect(needsConfirmation('pulse', 'open')).toBe(false);
    expect(needsConfirmation('close', 'open')).toBe(false);
  });

  it('ouvre la porte du garage après confirmation', async () => {
    const fetch = mockFetch({ '/gates': [garage], '/settings': settings, '/rooms': [], 'POST /devices/garage/commands': record('open') });
    renderWithProviders(<GatesPage />);
    expect(await screen.findAllByText('Fermée')).not.toHaveLength(0);
    expect(screen.queryByRole('button', { name: 'Fermer « Porte du garage »' })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Ouvrir « Porte du garage »' }));
    expect(fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(false);
    await userEvent.click(await screen.findByRole('button', { name: 'Ouvrir' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true));
    const post = fetch.mock.calls.find(([, init]) => init?.method === 'POST')!;
    expect(JSON.parse(String(post[1]?.body))).toEqual({ command: 'open' });
  });

  it('ferme un portail ouvert sans confirmation', async () => {
    const gate: GateView = { ...garage, id: 'portail', name: 'Portail', kind: 'gate', state: at('open') };
    const fetch = mockFetch({ '/gates': [gate], '/settings': settings, '/rooms': [], 'POST /devices/portail/commands': record('close') });
    renderWithProviders(<GatesPage />);
    expect(await screen.findAllByText('Ouvert')).not.toHaveLength(0);
    await userEvent.click(screen.getByRole('button', { name: 'Fermer « Portail »' }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(true));
  });

  it('commandes indisponibles pour un lecteur', async () => {
    mockFetch({ '/gates': [garage], '/settings': settings, '/rooms': [] });
    renderWithProviders(<GatesPage />, { role: 'viewer' });
    expect(await screen.findByRole('button', { name: 'Actionner « Porte du garage »' })).toBeDisabled();
    expect(screen.getByText('Réservé aux administrateurs')).toBeInTheDocument();
  });

  it('préremplit un relais Shelly en impulsion avec son contact d’ouverture', async () => {
    let latest: GateConfig = emptyGateConfig;
    function Harness() {
      const [config, setConfig] = useState<GateConfig>(emptyGateConfig);
      latest = config;
      return <GateConfigForm kind="garage_door" config={config} onChange={setConfig} />;
    }
    renderWithProviders(<Harness />);
    expect(screen.queryByText('Ouverture piéton (facultatif)')).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole('textbox', { name: 'Identifiant du module' }), 'shelly1-garage');
    await userEvent.click(screen.getByRole('button', { name: 'Appliquer' }));
    expect(latest.control).toBe('pulse');
    expect(latest.command_topic).toBe('shelly1-garage/rpc');
    expect(latest.payloads.pulse).toContain('"toggle_after":1');
    expect(latest.state_topic).toBe('shelly1-garage/status/input:0');
    expect(latest.state_values.closed).toEqual(['true']);
  });

  it('scénarios : ni impulsion ni ouverture piéton, arrêt seulement s’il est configuré', () => {
    expect(scenarioCommandsFor({ kind: 'garage_door', capabilities: {}, config: { control: 'pulse' } })).toEqual(['open', 'close']);
    expect(scenarioCommandsFor({ kind: 'gate', capabilities: {}, config: { control: 'separate', payloads: { stop: 'stop' } } })).toEqual(['open', 'close', 'stop']);
  });
});
