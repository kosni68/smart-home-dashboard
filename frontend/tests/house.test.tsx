import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { keys } from '@/api/endpoints';
import { describeTrigger } from '@/features/automations/scenario';
import { HouseModeButton, HouseModeSelector } from '@/features/house/HouseMode';
import { handleRealtimeMessage } from '@/hooks/useRealtime';
import type { HouseState, Overview } from '@/types/api';
import { createClient, mockFetch, renderWithProviders } from './utils';

const home: HouseState = { mode: 'home', since: '2026-10-27T08:00:00Z', changed_by: 'system' };

describe('mode de la maison', () => {
  it('passe en mode Absent depuis l’en-tête', async () => {
    const fetch = mockFetch({
      'GET /house': home,
      'PUT /house': (init?: RequestInit) => ({ ...home, mode: JSON.parse(String(init?.body)).mode, changed_by: 'user:admin' }),
    });
    renderWithProviders(<HouseModeButton />);
    await userEvent.click(await screen.findByRole('button', { name: /mode de la maison : présent/i }));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByRole('radio', { name: 'Présent' })).toHaveAttribute('aria-checked', 'true');
    await userEvent.click(within(dialog).getByRole('radio', { name: 'Absent' }));
    await waitFor(() => expect(screen.getByRole('button', { name: /mode de la maison : absent/i })).toBeInTheDocument());
    const put = fetch.mock.calls.find(([, init]) => init?.method === 'PUT');
    expect(JSON.parse(String(put?.[1]?.body))).toEqual({ mode: 'away' });
  });

  it('reste en lecture seule pour un lecteur', async () => {
    mockFetch({ 'GET /house': { ...home, mode: 'vacation' } });
    renderWithProviders(<HouseModeSelector />, { role: 'viewer' });
    const vacation = await screen.findByRole('radio', { name: 'Vacances' });
    await waitFor(() => expect(vacation).toHaveAttribute('aria-checked', 'true'));
    for (const radio of screen.getAllByRole('radio')) expect(radio).toBeDisabled();
  });

  it('suit les changements en temps réel', () => {
    const qc = createClient();
    qc.setQueryData(keys.overview, { house: home } as Overview);
    const away: HouseState = { ...home, mode: 'away' };
    handleRealtimeMessage(qc, { type: 'house_mode', data: away }, vi.fn(), vi.fn());
    expect(qc.getQueryData(keys.house)).toEqual(away);
    expect(qc.getQueryData<Overview>(keys.overview)?.house.mode).toBe('away');
  });

  it('décrit les déclencheurs de changement de mode', () => {
    expect(describeTrigger({ type: 'house_mode', mode: 'vacation' }, [])).toBe('Passage en mode « Vacances »');
    expect(describeTrigger({ type: 'house_mode' }, [])).toBe('Changement de mode de la maison');
  });
});
