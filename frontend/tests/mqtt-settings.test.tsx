import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { MqttSettings } from '@/features/settings/MqttSettings';
import { brokerHostForModules, isLoopbackHost } from '@/lib/mqtt';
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

function routes(mode: MqttMode, extra: Record<string, unknown> = {}, publicHost: string | null = '192.168.1.20') {
  return {
    '/settings': {
      mqtt: mqtt(mode),
      meta: {
        mqtt_password_source: 'environment',
        mqtt_broker: { available: true, public_port: 1883, public_host: publicHost, dashboard_username: 'smart-home-dashboard' },
      },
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
    expect(screen.getByText(/saisissez le broker 192\.168\.1\.20:1883/)).toBeInTheDocument();
    expect(screen.queryByText(/Adresse de cette machine inconnue/)).not.toBeInTheDocument();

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

  it('n’annonce jamais localhost aux modules quand l’IP de la machine n’est pas configurée', async () => {
    // Page ouverte sur http://localhost (jsdom) et aucune IP LAN côté serveur.
    mockFetch(routes('internal', {}, null));
    renderWithProviders(<MqttSettings />);
    expect(await screen.findByText(/saisissez comme broker l'adresse IP de cette machine sur le réseau local, port 1883/)).toBeInTheDocument();
    expect(screen.queryByText(/localhost:1883/)).not.toBeInTheDocument();
    expect(screen.getByText(/Adresse de cette machine inconnue/)).toBeInTheDocument();
    expect(screen.getByText('MQTT_BROKER_PUBLIC_HOST')).toBeInTheDocument();
  });
});

describe('adresse du broker intégré pour les modules', () => {
  it('reconnaît la boucle locale', () => {
    for (const h of ['localhost', 'LOCALHOST', 'app.localhost', '127.0.0.1', '127.1.2.3', '[::1]', '::1', '0.0.0.0']) {
      expect(isLoopbackHost(h), h).toBe(true);
    }
    for (const h of ['192.168.1.20', 'maison.home', '[fe80::1]', '10.0.0.5']) {
      expect(isLoopbackHost(h), h).toBe(false);
    }
  });

  it('préfère l’adresse configurée, puis celle de la page si elle est joignable', () => {
    expect(brokerHostForModules('192.168.1.194', 'localhost')).toBe('192.168.1.194');
    expect(brokerHostForModules(' 192.168.1.194 ', 'maison.home')).toBe('192.168.1.194');
    expect(brokerHostForModules(null, '192.168.1.194')).toBe('192.168.1.194');
    expect(brokerHostForModules(undefined, 'localhost')).toBeNull();
    expect(brokerHostForModules('', '127.0.0.1')).toBeNull();
  });
});
