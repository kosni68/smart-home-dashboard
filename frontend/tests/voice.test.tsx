import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { VoiceSettings, formatPairingCode } from '@/features/settings/VoiceSettings';
import type { MatterStatus, SwitchView } from '@/types/api';
import { mockFetch, renderWithProviders, sensor } from './utils';

const plug: SwitchView = {
  id: 'plug-1',
  name: 'Prise salon',
  room_id: 'room-salon',
  enabled: true,
  configured: true,
  has_feedback: true,
  missing: [],
  state: null,
  last_command: null,
  pending_command: null,
};

const waiting: MatterStatus = {
  configured: true,
  online: true,
  last_seen: new Date().toISOString(),
  report: { version: '0.1.0', commissioned: false, pairing: { qr: 'MT:Y.K90AFN00KA0648G00', manual: '34970112332' }, fabrics: [], endpoints: 2 },
  ecosystems: [],
  qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"></svg>',
};

function routes(status: MatterStatus, extra: Record<string, unknown> = {}) {
  return {
    '/matter': status,
    '/settings': { matter: { expose_house_modes: false, devices: [] }, security: { device_commands_enabled: true }, meta: {} },
    '/rooms': [{ id: 'room-salon', name: 'Salon' }],
    '/switches': [plug, { ...plug, id: 'plug-2', name: 'Prise garage', configured: false }],
    '/shutters': [],
    '/sensors': [sensor(), sensor({ device_id: 'dev-cave', name: 'Cave', readings: [] })],
    ...extra,
  };
}

describe('commande vocale (pont Matter)', () => {
  it('groupe le code d’appairage comme les applications', () => {
    expect(formatPairingCode('34970112332')).toBe('3497-011-2332');
    expect(formatPairingCode('123456789012345678901')).toBe('1234-567-8901-23456-78901');
  });

  it('affiche le QR code et enregistre les équipements choisis', async () => {
    const fetch = mockFetch(routes(waiting, { 'PUT /settings/matter': (init?: RequestInit) => JSON.parse(String(init?.body)) }));
    renderWithProviders(<VoiceSettings />);
    expect(await screen.findByRole('img', { name: "QR code d'appairage Matter du pont" })).toBeInTheDocument();
    expect(screen.getByText('3497-011-2332')).toBeInTheDocument();

    const garage = await screen.findByRole('checkbox', { name: /Prise garage/ });
    expect(garage).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: /Cave/ })).toBeDisabled();
    await userEvent.click(screen.getByRole('checkbox', { name: /Prise salon/ }));
    await userEvent.click(screen.getByRole('checkbox', { name: /Capteur salon/ }));
    await userEvent.click(screen.getByRole('switch', { name: /Modes de la maison/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));

    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT')).toBe(true));
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT')!;
    expect(String(put[0])).toContain('/settings/matter');
    expect(JSON.parse(String(put[1]?.body))).toEqual({ expose_house_modes: true, devices: ['plug-1', 'dev-salon'] });
  });

  it('indique les assistants associés et l’absence de commandes', async () => {
    mockFetch(
      routes(
        { ...waiting, qr_svg: null, ecosystems: ['Amazon Alexa'], report: { ...waiting.report!, commissioned: true, pairing: null } },
        { '/settings': { matter: { expose_house_modes: true, devices: [] }, security: { device_commands_enabled: false }, meta: {} } },
      ),
    );
    renderWithProviders(<VoiceSettings />);
    expect(await screen.findByText(/associé à Amazon Alexa/)).toBeInTheDocument();
    expect(screen.queryByRole('img')).not.toBeInTheDocument();
    expect(await screen.findByText(/leurs commandes seront refusées/)).toBeInTheDocument();
  });

  it('explique l’activation quand le pont n’est pas configuré', async () => {
    mockFetch(routes({ configured: false, online: false, last_seen: null, report: null, ecosystems: [], qr_svg: null }));
    renderWithProviders(<VoiceSettings />);
    expect(await screen.findByText('Commande vocale non activée')).toBeInTheDocument();
    expect(screen.getByText('MATTER_BRIDGE_TOKEN')).toBeInTheDocument();
  });
});
