import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { ShutterConfigForm, emptyShutterConfig, normalizeShutterConfig } from '@/features/devices/ShutterConfigForm';
import { ShuttersPage } from '@/pages/ShuttersPage';
import type { ShellyProbe, ShutterCapabilities, ShutterConfig, ShutterView } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

/** Dernière configuration produite par le formulaire. */
let latest: { config: ShutterConfig; caps: ShutterCapabilities } | null = null;

function Harness({ initial }: { initial: ShutterConfig }) {
  const [config, setConfig] = useState(initial);
  const [caps, setCaps] = useState<ShutterCapabilities>({ open: false, close: false, stop: false, position: false });
  latest = { config, caps };
  return (
    <ShutterConfigForm
      config={config}
      capabilities={caps}
      onChange={(c, k) => {
        setConfig(c);
        setCaps(k);
      }}
    />
  );
}

const probe: ShellyProbe = {
  address: '192.168.1.22',
  model: 'SHSW-25',
  generation: 1,
  mac: '8CAAB5617FA0',
  auth: false,
  mode: 'roller',
  name: 'Volet bureau',
  rollers: [{ channel: 0, state: 'open', position: 100, calibrated: true }],
  problems: [],
};

describe('volet piloté en HTTP (Shelly 2.5)', () => {
  it('lit une configuration antérieure comme une configuration MQTT', () => {
    const config = normalizeShutterConfig({ command_topic: 'volets/salon/set' });
    expect(config.transport).toBe('mqtt');
    expect(config.shelly).toEqual({ host: null, mac: null, channel: 0, poll_interval_seconds: 5 });
  });

  it('interroge le module, retient sa MAC et ses capacités, et masque les champs MQTT', async () => {
    const fetch = mockFetch({ 'POST /shelly/probe': probe });
    renderWithProviders(<Harness initial={emptyShutterConfig} />);
    expect(screen.getByLabelText('Topic de commande')).toBeInTheDocument();
    await userEvent.selectOptions(screen.getByLabelText('Pilotage'), 'shelly_http');
    expect(screen.queryByLabelText('Topic de commande')).not.toBeInTheDocument();
    expect(screen.getByLabelText("Relevé de l'état (s)")).toHaveValue(5);

    const button = screen.getByRole('button', { name: /interroger le module/i });
    expect(button).toBeDisabled();
    await userEvent.type(screen.getByLabelText('Adresse du module'), '192.168.1.22');
    await userEvent.click(button);
    expect(await screen.findByText('Volet bureau — Shelly 2.5 (SHSW-25)')).toBeInTheDocument();
    expect(screen.getByText(/MAC 8C:AA:B5:61:7F:A0/)).toBeInTheDocument();
    expect(screen.getByText('Calibré : position en %')).toBeInTheDocument();
    expect(screen.getByLabelText('Adresse MAC du module')).toHaveValue('8CAAB5617FA0');
    expect(latest?.config.shelly).toMatchObject({ host: '192.168.1.22', mac: '8CAAB5617FA0' });
    expect(latest?.caps).toEqual({ open: true, close: true, stop: true, position: true });
    const call = fetch.mock.calls.find(([url]) => String(url).includes('/shelly/probe'));
    expect(JSON.parse(String(call?.[1]?.body))).toEqual({ host: '192.168.1.22' });
  });

  it('signale un module inutilisable sans rien retenir', async () => {
    mockFetch({
      'POST /shelly/probe': {
        ...probe,
        model: 'SNSW-102P16EU',
        generation: 2,
        rollers: [],
        problems: ['module de génération 2 : le pilotage HTTP couvre la 1re génération (Shelly 2.5) ; utilisez MQTT'],
      },
    });
    renderWithProviders(<Harness initial={{ ...emptyShutterConfig, transport: 'shelly_http', shelly: { ...emptyShutterConfig.shelly, host: '192.168.1.30' } }} />);
    await userEvent.click(screen.getByRole('button', { name: /interroger le module/i }));
    expect(await screen.findByText(/module de génération 2/)).toBeInTheDocument();
    expect(latest?.config.shelly.mac).toBeNull();
    expect(latest?.caps.open).toBe(false);
  });

  it('signale un module injoignable sur la page des volets', async () => {
    const now = new Date().toISOString();
    const shutter: ShutterView = {
      id: 's1',
      name: 'Volet bureau',
      room_id: null,
      enabled: true,
      capabilities: { open: true, close: true, stop: true, position: true },
      transport: 'shelly_http',
      configured: true,
      has_feedback: true,
      missing: [],
      connection: { address: '192.168.1.22', reachable: false, error: 'le module ne répond pas (délai dépassé)', last_seen: now },
      state: { device_id: 's1', state: 'open', position: 100, reported_at: now },
      last_command: null,
      pending_command: null,
    };
    mockFetch({ '/shutters': [shutter], '/settings': { security: { device_commands_enabled: true }, meta: {} }, '/rooms': [] });
    renderWithProviders(<ShuttersPage />);
    expect(await screen.findByText('Injoignable')).toBeInTheDocument();
    expect(screen.getByText(/Module injoignable : le module ne répond pas/)).toBeInTheDocument();
  });
});
