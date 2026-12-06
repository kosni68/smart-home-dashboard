import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { ClimateConfigForm } from '@/features/climate/ClimateConfigForm';
import { mergeRows } from '@/features/climate/ClimateHistory';
import { clampTarget, climateStateLabel, describeClimateSettings, emptyClimateConfig, faikinHostname, faikinTopics } from '@/features/climate/climate';
import { describeAction } from '@/features/automations/scenario';
import { commandText } from '@/features/devices/commands';
import { ClimatePage } from '@/pages/ClimatePage';
import type { ClimateConfig, ClimateView, CommandRecord, HistoryResponse } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const now = new Date().toISOString();

const salon: ClimateView = {
  id: 'ac-1',
  name: 'Clim salon',
  room_id: null,
  enabled: true,
  configured: true,
  has_feedback: true,
  missing: [],
  min_temperature: 16,
  max_temperature: 32,
  temperature_step: 0.5,
  record_measurements: true,
  state: {
    module_online: true,
    online: true,
    power: true,
    mode: 'heat',
    target_temperature: 21,
    fan: 'auto',
    swing_vertical: false,
    econo: false,
    room_temperature: 19.5,
    outside_temperature: 3,
    compressor_frequency: 42,
    model: 'FTXM25R',
  },
  reported_at: now,
  stale: false,
  last_command: null,
  pending_command: null,
};

const record = (details: CommandRecord['details']): CommandRecord => ({
  id: 'c1',
  device_id: 'ac-1',
  command: 'climate',
  value: null,
  status: 'sent',
  source: 'user:admin',
  error: null,
  requested_at: now,
  sent_at: now,
  confirmed_at: null,
  details,
});

function routes(view: ClimateView = salon) {
  return {
    '/climates': [view],
    '/settings': { security: { device_commands_enabled: true }, meta: {} },
    '/rooms': [],
    'POST /devices/ac-1/climate': (init?: RequestInit) => record(JSON.parse(String(init?.body))),
  };
}

const posted = (fetch: ReturnType<typeof mockFetch>) =>
  fetch.mock.calls.filter(([, init]) => init?.method === 'POST').map(([, init]) => JSON.parse(String(init?.body)) as unknown);

describe('climatiseurs Faikin', () => {
  it('affiche l’état rapporté et envoie marche, mode et options', async () => {
    const fetch = mockFetch(routes());
    renderWithProviders(<ClimatePage />);
    expect(await screen.findByText('Clim salon')).toBeInTheDocument();
    expect(screen.getByText('19,5 °C')).toBeInTheDocument();
    expect(screen.getByText('42 Hz')).toBeInTheDocument();
    expect(screen.getAllByText('Chauffage').length).toBeGreaterThan(0);

    await userEvent.click(screen.getByRole('button', { name: 'Éteindre « Clim salon »' }));
    await userEvent.click(screen.getByRole('radio', { name: /Froid/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Éco' }));
    await waitFor(() => expect(posted(fetch)).toHaveLength(3));
    expect(posted(fetch)).toEqual([{ power: false }, { mode: 'cool' }, { econo: true }]);
    // Options non rapportées par le climatiseur : pas de bouton.
    expect(screen.queryByRole('button', { name: 'Purification' })).not.toBeInTheDocument();
  });

  it('regroupe les appuis sur la consigne en une seule commande', async () => {
    const fetch = mockFetch(routes());
    renderWithProviders(<ClimatePage />);
    const plus = await screen.findByRole('button', { name: 'Monter la consigne' });
    await userEvent.click(plus);
    await userEvent.click(plus);
    expect(screen.getByText('22 °C')).toBeInTheDocument();
    await waitFor(() => expect(posted(fetch)).toEqual([{ target_temperature: 22 }]), { timeout: 3000 });
  });

  it('allume en choisissant un mode quand le climatiseur est arrêté, désactive tout pour un lecteur', async () => {
    const off: ClimateView = { ...salon, state: { ...salon.state, power: false } };
    const fetch = mockFetch(routes(off));
    const { unmount } = renderWithProviders(<ClimatePage />);
    expect(await screen.findByText('Arrêté')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('radio', { name: /Froid/ }));
    await waitFor(() => expect(posted(fetch)).toEqual([{ power: true, mode: 'cool' }]));
    unmount();

    mockFetch(routes());
    renderWithProviders(<ClimatePage />, { role: 'viewer' });
    expect(await screen.findByRole('button', { name: 'Éteindre « Clim salon »' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Monter la consigne' })).toBeDisabled();
    expect(screen.getByText('Réservé aux administrateurs')).toBeInTheDocument();
  });

  it('signale un module hors ligne et bloque les commandes', async () => {
    mockFetch(routes({ ...salon, state: { ...salon.state, module_online: false } }));
    renderWithProviders(<ClimatePage />);
    expect(await screen.findByText('Module hors ligne')).toBeInTheDocument();
    expect(screen.getByText(/déconnecté du broker MQTT/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Éteindre « Clim salon »' })).toBeDisabled();
  });

  it('remplit les topics d’un module Faikin d’après son nom', async () => {
    let latest: ClimateConfig = emptyClimateConfig;
    function Harness() {
      const [config, setConfig] = useState<ClimateConfig>(emptyClimateConfig);
      latest = config;
      return <ClimateConfigForm config={config} onChange={setConfig} />;
    }
    renderWithProviders(<Harness />);
    expect(screen.getByRole('button', { name: 'Remplir les topics' })).toBeDisabled();
    await userEvent.type(screen.getByRole('textbox', { name: 'Nom du module Faikin' }), 'ClimSalon');
    await userEvent.click(screen.getByRole('button', { name: 'Remplir les topics' }));
    expect(latest).toMatchObject(faikinTopics('ClimSalon'));
    expect(latest.state_topic).toBe('state/ClimSalon/status');
    expect(faikinHostname(latest)).toBe('ClimSalon');
  });

  it('décrit les réglages, les commandes et les actions de scénario', () => {
    expect(describeClimateSettings({ power: true, mode: 'heat', target_temperature: 21.5, fan: 'quiet' })).toBe(
      'Marche, chauffage, consigne 21,5 °C, ventilation silencieuse',
    );
    expect(commandText(record({ power: false }))).toBe('Arrêt');
    expect(clampTarget(40, salon)).toBe(32);
    expect(clampTarget(21.26, salon)).toBe(21.5);
    expect(climateStateLabel({ power: true, mode: 'auto', heating: false })).toBe('Auto (refroidit)');
    expect(climateStateLabel({ power: true, online: false })).toBe('Climatiseur injoignable');
    const devices = [{ id: 'ac-1', name: 'Clim salon', kind: 'climate' as const, room_id: null, enabled: true, capabilities: {}, config: {}, created_at: now, updated_at: now }];
    expect(describeAction({ type: 'climate_control', device_id: 'ac-1', settings: { power: false } }, devices)).toBe('« Clim salon » : arrêt');
  });

  it('aligne les courbes et les interrompt sur un trou de mesures', () => {
    const h = (kind: string, ts: string[]): HistoryResponse => ({
      kind,
      from: now,
      to: now,
      bucket_seconds: 60,
      source: 'raw',
      series: [{ device_id: 'ac-1', unit: '°C', points: ts.map((t, i) => ({ ts: t, avg: 20 + i, min: 20, max: 20, count: 1 })) }],
    });
    const rows = mergeRows([
      h('temperature', ['2026-12-05T10:00:10Z', '2026-12-05T10:02:10Z', '2026-12-05T11:00:10Z']),
      h('target_temperature', ['2026-12-05T10:00:40Z']),
      h('outdoor_temperature', ['2026-12-05T10:00:10Z']),
    ]);
    // Même case de 2 minutes : pièce, consigne et extérieur partagent la ligne.
    expect(rows[0]).toEqual({ t: Date.parse('2026-12-05T10:00:00Z'), room: 20, target: 20, outside: 20 });
    // Une ligne vide coupe la courbe avant la mesure de 11 h.
    expect(rows).toHaveLength(4);
    expect(rows[2]).toEqual({ t: Date.parse('2026-12-05T10:04:00Z') });
  });
});
