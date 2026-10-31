import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { describeTrigger, formatOffset, shiftTime } from '@/features/automations/scenario';
import { isoDay } from '@/lib/pollen';
import { AutomationsPage } from '@/pages/AutomationsPage';
import { mockFetch, renderWithProviders } from './utils';

describe('déclencheur soleil', () => {
  it('décrit le moment et le décalage', () => {
    expect(describeTrigger({ type: 'sun', event: 'sunset', offset_minutes: 0, days: [] }, [])).toBe('Au coucher du soleil');
    expect(describeTrigger({ type: 'sun', event: 'sunrise', offset_minutes: -30, days: [] }, [])).toBe('30 min avant le lever du soleil');
    expect(describeTrigger({ type: 'sun', event: 'sunset', offset_minutes: 90, days: [6, 7] }, [])).toBe('1 h 30 après le coucher du soleil (sam, dim)');
    expect(formatOffset(-120)).toBe('2 h');
  });

  it('décale une heure en signalant le changement de jour', () => {
    expect(shiftTime('17:35', 30)).toEqual({ time: '18:05', dayShift: 0 });
    expect(shiftTime('21:58', 180)).toEqual({ time: '00:58', dayShift: 1 });
    expect(shiftTime('01:10', -90)).toEqual({ time: '23:40', dayShift: -1 });
  });

  it('crée « 30 min avant le lever du soleil, s’il fait nuit »', async () => {
    let created: unknown = null;
    const today = isoDay(new Date());
    mockFetch({
      '/automations': [],
      'POST /automations': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'r1' };
      },
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [],
      '/cameras': [],
      '/weather': { enabled: true, configured: true, snapshot: { data: { daily: [{ date: today, sunrise: `${today}T07:33`, sunset: `${today}T17:35` }] } } },
    });
    renderWithProviders(<AutomationsPage />);
    await userEvent.click(await screen.findByRole('button', { name: /nouveau scénario/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Volets avant l’aube');
    await userEvent.selectOptions(within(dialog).getByLabelText('Type de déclencheur'), 'sun');
    expect(within(dialog).getByLabelText('Moment')).toHaveValue('sunset');

    // « avant » choisi alors que le décalage vaut encore 0 : il doit rester choisi.
    await userEvent.selectOptions(within(dialog).getByLabelText('Avant ou après'), 'before');
    await userEvent.type(within(dialog).getByLabelText('Décalage (minutes)'), '30');
    await userEvent.selectOptions(within(dialog).getByLabelText('Moment'), 'sunrise');
    expect(await within(dialog).findByText(/lever du soleil à 07:33, déclenchement vers 07:03/)).toBeInTheDocument();

    await userEvent.click(within(dialog).getByRole('button', { name: 'Insérer une étape en position 1' }));
    await userEvent.click(within(dialog).getByRole('button', { name: /^Conditions Ne continuer/ }));
    await userEvent.click(within(dialog).getByRole('button', { name: '+ Jour ou nuit' }));
    expect(within(dialog).getByLabelText('Jour ou nuit')).toHaveValue('night');
    await userEvent.click(within(dialog).getByRole('button', { name: /^Notification :/ }));
    await userEvent.type(within(dialog).getByLabelText('Message'), 'Bientôt le jour');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() =>
      expect(created).toMatchObject({
        name: 'Volets avant l’aube',
        definition: {
          trigger: { type: 'sun', event: 'sunrise', offset_minutes: -30, days: [] },
          conditions: [{ type: 'daylight', daylight: false }],
        },
      }),
    );
  });

  it('demande la position de la maison si elle manque', async () => {
    mockFetch({
      '/automations': [],
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [],
      '/cameras': [],
      '/weather': { enabled: false, configured: false, snapshot: null },
    });
    renderWithProviders(<AutomationsPage />);
    await userEvent.click(await screen.findByRole('button', { name: /nouveau scénario/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.selectOptions(within(dialog).getByLabelText('Type de déclencheur'), 'sun');
    expect(await within(dialog).findByText(/Renseignez d’abord la position de la maison/)).toBeInTheDocument();
  });
});
