import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { describeTrigger } from '@/features/automations/scenario';
import { AlertsPage } from '@/pages/AlertsPage';
import { AutomationsPage } from '@/pages/AutomationsPage';
import type { AlertRule } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const windowRule: AlertRule = {
  id: 'w1',
  name: 'Fenêtre ouverte probable',
  kind: 'window_open',
  enabled: true,
  device_id: null,
  camera_id: null,
  threshold: 1,
  measurement_kind: null,
  hysteresis: null,
  delay_seconds: 0,
  severity: 'warning',
  renotify_after_seconds: 600,
  created_at: '2026-11-03T09:00:00Z',
  updated_at: '2026-11-03T09:00:00Z',
};

describe('fenêtre ouverte probable', () => {
  it('décrit la règle installée par défaut', async () => {
    mockFetch({ '/alert-rules': [windowRule], '/devices': [], '/cameras': [], '/measurements/kinds': [] });
    renderWithProviders(<AlertsPage />, { route: '/alerts?tab=rules' });
    expect(await screen.findByText(/Fenêtre ouverte probable \(chute rapide de température\) · chute de 1 °C en 15 min/)).toBeInTheDocument();
    expect(screen.getByText(/rappel toutes les 10 min/)).toBeInTheDocument();
  });

  it('crée une règle pour un capteur avec rappel de 10 minutes', async () => {
    let created: unknown = null;
    mockFetch({
      '/alert-rules': [],
      'POST /alert-rules': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'r1' };
      },
      '/devices': [{ id: 'dev-chambre', name: 'Capteur chambre', kind: 'sensor' }],
      '/cameras': [],
      '/measurements/kinds': [],
    });
    renderWithProviders(<AlertsPage />, { route: '/alerts?tab=rules' });
    await userEvent.click(await screen.findByRole('button', { name: /nouvelle règle/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Chambre aérée');
    await userEvent.selectOptions(within(dialog).getByLabelText('Type'), 'window_open');
    const drop = within(dialog).getByLabelText(/Chute de température/);
    expect(drop).toHaveValue(1);
    expect(within(dialog).queryByLabelText(/Hystérésis/)).not.toBeInTheDocument();
    expect(within(dialog).getByLabelText(/Rappel/)).toHaveValue(10);
    await userEvent.selectOptions(within(dialog).getByLabelText('Capteur concerné'), 'dev-chambre');
    await userEvent.clear(drop);
    await userEvent.type(drop, '0.6');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() =>
      expect(created).toMatchObject({
        kind: 'window_open',
        device_id: 'dev-chambre',
        threshold: 0.6,
        hysteresis: null,
        delay_seconds: 0,
        renotify_after_seconds: 600,
      }),
    );
  });

  it('sert de déclencheur de scénario', async () => {
    expect(describeTrigger({ type: 'alert', kind: 'window_open' }, [])).toBe('Nouvelle alerte « Fenêtre ouverte probable (chute rapide de température) »');
    expect(describeTrigger({ type: 'alert' }, [])).toBe('Nouvelle alerte');

    let created: unknown = null;
    mockFetch({
      '/automations': [],
      'POST /automations': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'a1' };
      },
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [],
      '/cameras': [],
    });
    renderWithProviders(<AutomationsPage />);
    await userEvent.click(await screen.findByRole('button', { name: /nouveau scénario/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Fenêtre ouverte');
    await userEvent.selectOptions(within(dialog).getByLabelText('Type de déclencheur'), 'alert');
    await userEvent.selectOptions(within(dialog).getByLabelText("Type d'alerte"), 'window_open');
    await userEvent.click(within(dialog).getByRole('button', { name: /^Notification :/ }));
    await userEvent.type(within(dialog).getByLabelText('Message'), 'Pensez au chauffage');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(created).toMatchObject({ definition: { trigger: { type: 'alert', kind: 'window_open' } } }));
  });
});
