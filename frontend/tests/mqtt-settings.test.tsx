import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { MqttSettings } from '@/features/settings/MqttSettings';
import type { MqttMode, MqttSettings as Settings, MqttStatus } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const now = new Date().toISOString();

const mqtt = (mode: MqttMode): Settings => ({
  mode,
  enabled: true,
  host: '192.168.1.171',
  port: 1883,
  username: 'ha-mqtt',
  client_id: 'smart-home-dashboard',
  keep_alive_seconds: 30,
  reconnect_min_seconds: 1,
  reconnect_max_seconds: 60,
  discovery_filters: [],
  auto_discovery: true,
  ha_discovery_prefix: 'homeassistant',
  log_measurement_events: false,
});

const status = (bridge_connected: boolean | null): MqttStatus => ({
  state: 'connected',
  broker: 'mosquitto:1883',
  username: 'smart-home-dashboard',
  password_source: 'generated',
  detail: null,
  connected_since: now,
  last_connected_at: now,
  last_disconnected_at: null,
  last_error: null,
  last_error_at: null,
  reconnect_attempts: 0,
  next_retry_at: null,
  messages_received: 3,
  messages_dropped: 0,
  last_message_at: now,
  subscriptions: [],
  bridge_connected,
});

function routes(mode: MqttMode, extra: Record<string, unknown> = {}) {
  return {
    '/settings': {
      mqtt: mqtt(mode),
      meta: { mqtt_password_source: 'environment', mqtt_broker: { available: true, public_port: 1883, dashboard_username: 'smart-home-dashboard' } },
    },
    '/mqtt/status': status(true),
    '/mqtt/broker/accounts': [{ username: 'shelly-salon', created_at: now, updated_at: now }],
    ...extra,
  };
}

describe('configuration MQTT : broker externe, interne ou mixte', () => {
  it('passe en mode interne : champs du broker existant masqués, broker intégré proposé', async () => {
    const fetch = mockFetch(routes('external', { 'PUT /settings/mqtt': (init?: RequestInit) => JSON.parse(String(init?.body)) }));
    renderWithProviders(<MqttSettings />);
    expect(await screen.findByLabelText('Hôte')).toHaveValue('192.168.1.171');
    expect(screen.getByRole('radio', { name: /Externe/ })).toHaveAttribute('aria-checked', 'true');
    expect(screen.queryByText('Broker intégré')).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole('radio', { name: /Interne/ }));
    expect(screen.queryByLabelText('Hôte')).not.toBeInTheDocument();
    expect(screen.queryByText('Mot de passe MQTT')).not.toBeInTheDocument();
    expect(await screen.findByText('Broker intégré')).toBeInTheDocument();
    expect(screen.getByText(/Enregistrez le mode ci-dessus/)).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(fetch.mock.calls.some(([url, init]) => String(url).includes('/settings/mqtt') && init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([url, init]) => String(url).includes('/settings/mqtt') && init?.method === 'PUT')!;
    expect(JSON.parse(String(put[1]?.body))).toMatchObject({ mode: 'internal', host: '192.168.1.171' });
  });

  it('gère les comptes des modules du broker intégré', async () => {
    const fetch = mockFetch(
      routes('internal', {
        'PUT /mqtt/broker/accounts/volet-cuisine': '',
        'DELETE /mqtt/broker/accounts/shelly-salon': '',
      }),
    );
    renderWithProviders(<MqttSettings />);
    expect(await screen.findByText('shelly-salon')).toBeInTheDocument();
    expect(screen.getByText(/saisissez le broker localhost:1883/)).toBeInTheDocument();

    await userEvent.type(screen.getByLabelText("Nom d'utilisateur"), 'volet-cuisine');
    await userEvent.type(screen.getByLabelText('Mot de passe'), 'secret-module');
    await userEvent.click(screen.getByRole('button', { name: 'Ajouter le compte' }));
    await waitFor(() => expect(fetch.mock.calls.some(([url, init]) => String(url).includes('/mqtt/broker/accounts/volet-cuisine') && init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([url, init]) => String(url).includes('/mqtt/broker/accounts/volet-cuisine') && init?.method === 'PUT')!;
    expect(JSON.parse(String(put[1]?.body))).toEqual({ password: 'secret-module' });

    await userEvent.click(screen.getByRole('button', { name: 'Supprimer le compte shelly-salon' }));
    const dialog = await screen.findByRole('alertdialog');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(fetch.mock.calls.some(([url, init]) => String(url).includes('/mqtt/broker/accounts/shelly-salon') && init?.method === 'DELETE')).toBe(true));
  });

  it('montre le broker existant et l’état du pont en mode mixte', async () => {
    mockFetch(routes('mixed'));
    renderWithProviders(<MqttSettings />);
    expect(await screen.findByText('Broker existant, relié par le pont')).toBeInTheDocument();
    expect(screen.getByLabelText('Hôte')).toHaveValue('192.168.1.171');
    expect(screen.getByText('Mot de passe du broker existant')).toBeInTheDocument();
    expect(screen.getByText('Broker intégré')).toBeInTheDocument();
    const bridge = await screen.findByText(/Pont vers le broker externe/);
    expect(within(bridge).getByText('Connecté')).toBeInTheDocument();
  });
});
