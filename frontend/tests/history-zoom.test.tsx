import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { bucketSecondsFor, detailWindow, fitWindow, panWindow, timeTicks, zoomWindow, type TimeWindow } from '@/features/charts/timeAxis';
import { HistoryChart, type HistoryRange } from '@/features/sensors/HistoryChart';
import { CustomRangeFields, RangePresets, rangeError } from '@/features/sensors/RangePicker';
import type { HistoryResponse } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const HOUR = 3_600_000;
const DAY = 24 * HOUR;
const extent: TimeWindow = [Date.UTC(2026, 9, 1), Date.UTC(2026, 9, 31)];

describe('fenêtre de zoom', () => {
  it('zoome autour du point visé, sans descendre sous 30 minutes ni sortir de la plage', () => {
    const anchor = extent[0] + 6 * DAY;
    const zoomed = zoomWindow(extent, 0.5, anchor, extent);
    expect(zoomed[1] - zoomed[0]).toBe(15 * DAY);
    // Le point visé garde sa position relative (20 % de la largeur).
    expect((anchor - zoomed[0]) / (zoomed[1] - zoomed[0])).toBeCloseTo(0.2);
    const tiny = zoomWindow([anchor, anchor + HOUR], 0.01, anchor, extent);
    expect(tiny[1] - tiny[0]).toBe(30 * 60_000);
    expect(zoomWindow(zoomed, 10, anchor, extent)).toEqual(extent);
  });

  it('déplace sans dépasser les bornes', () => {
    const view: TimeWindow = [extent[0] + DAY, extent[0] + 3 * DAY];
    expect(panWindow(view, -5 * DAY, extent)).toEqual([extent[0], extent[0] + 2 * DAY]);
    expect(panWindow(view, 60 * DAY, extent)).toEqual([extent[1] - 2 * DAY, extent[1]]);
    // Une sélection à l'envers ou trop étroite est remise dans l'ordre et élargie.
    const fitted = fitWindow(extent[0] + 2 * HOUR, extent[0] + 2 * HOUR + 60_000, extent);
    expect(fitted[1] - fitted[0]).toBe(30 * 60_000);
  });

  it('ne recharge en détail que si la résolution devient plus fine', () => {
    expect(bucketSecondsFor(36 * HOUR)).toBe(300);
    expect(bucketSecondsFor(7 * DAY)).toBe(1800);
    expect(bucketSecondsFor(30 * DAY)).toBe(7200);
    expect(detailWindow(null, extent, 7200)).toBeNull();
    const view: TimeWindow = [extent[0] + 10 * DAY, extent[0] + 12 * DAY];
    const detail = detailWindow(view, extent, 7200)!;
    expect(detail[0]).toBeLessThanOrEqual(view[0]);
    expect(detail[1]).toBeGreaterThanOrEqual(view[1]);
    expect(bucketSecondsFor(detail[1] - detail[0])).toBeLessThan(7200);
    // 24 h affichées en intervalles de 5 min : rien de plus fin à demander.
    expect(detailWindow([extent[0], extent[0] + 6 * HOUR], [extent[0], extent[0] + DAY], 300)).toBeNull();
  });

  it('adapte le pas des graduations à la durée affichée', () => {
    const from = new Date(2026, 9, 20, 13, 20).getTime();
    const day = timeTicks(from, from + DAY);
    expect(day.step).toEqual({ unit: 'hour', n: 3 });
    expect(new Date(day.ticks[0]!).getHours()).toBe(15);
    const week = timeTicks(from, from + 7 * DAY);
    expect(week.ticks).toHaveLength(7);
    expect(week.ticks.every((t) => new Date(t).getHours() === 0)).toBe(true);
    expect(timeTicks(from, from + 30 * DAY).ticks.every((t) => new Date(t).getDay() === 1)).toBe(true);
    expect(timeTicks(from, from + 2 * HOUR).step).toEqual({ unit: 'minute', n: 15 });
    expect(timeTicks(from, from + 365 * DAY).step.unit).toBe('month');
  });
});

const monthHistory: HistoryResponse = {
  kind: 'temperature',
  from: new Date(extent[0]).toISOString(),
  to: new Date(extent[1]).toISOString(),
  bucket_seconds: 7200,
  source: 'raw',
  series: [
    {
      device_id: 'a',
      unit: '°C',
      points: Array.from({ length: 360 }, (_, i) => ({ ts: new Date(extent[0] + i * 2 * HOUR).toISOString(), avg: 20 + Math.sin(i / 6), min: 19.5, max: 21.5, count: 4 })),
    },
  ],
};

describe('zoom du graphique', () => {
  it('zoome, recharge la zone en détail puis revient à la vue complète', async () => {
    const fetch = mockFetch({ '/measurements/history': monthHistory });
    renderWithProviders(<HistoryChart kind="temperature" range="30d" series={[{ id: 'a', label: 'Salon', colorIndex: 0 }]} />);
    const toolbar = await screen.findByRole('toolbar', { name: 'Zoom et déplacement' });
    expect(within(toolbar).getByRole('button', { name: 'Vue complète' })).toBeDisabled();
    await userEvent.click(within(toolbar).getByRole('button', { name: 'Zoom avant' }));
    await userEvent.click(within(toolbar).getByRole('button', { name: 'Zoom avant' }));
    expect(screen.getByText(/^Vue :/)).toBeInTheDocument();
    await userEvent.click(within(toolbar).getByRole('button', { name: 'Zoom avant' }));
    // 3,75 jours affichés sur 30 : la zone est redemandée par dates, en intervalles plus fins.
    await waitFor(() => expect(fetch.mock.calls.some(([url]) => String(url).includes('from=') && !String(url).includes('range='))).toBe(true));
    await userEvent.click(within(toolbar).getByRole('button', { name: 'Plus tôt' }));
    expect(within(toolbar).getByRole('button', { name: 'Plus tôt' })).toBeEnabled();
    await userEvent.click(within(toolbar).getByRole('button', { name: 'Vue complète' }));
    expect(screen.queryByText(/^Vue :/)).not.toBeInTheDocument();
  });

  it('se pilote au clavier et propose de faire de la vue la plage', async () => {
    mockFetch({ '/measurements/history': monthHistory });
    const chosen: { from: number; to: number }[] = [];
    renderWithProviders(<HistoryChart kind="temperature" range="30d" series={[{ id: 'a', label: 'Salon', colorIndex: 0 }]} onRangeChange={(r) => chosen.push(r)} />);
    const plot = await screen.findByRole('group', { name: /historique température/i });
    plot.focus();
    await userEvent.keyboard('+');
    await userEvent.keyboard('{ArrowLeft}');
    await userEvent.click(screen.getByRole('button', { name: /définir comme plage/i }));
    expect(chosen).toHaveLength(1);
    expect(chosen[0]!.to - chosen[0]!.from).toBe(15 * DAY);
    expect(chosen[0]!.from).toBeGreaterThanOrEqual(extent[0]);
    plot.focus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByText(/^Vue :/)).not.toBeInTheDocument();
  });

  it('demande une plage libre par ses dates', async () => {
    const fetch = mockFetch({ '/measurements/history': monthHistory });
    renderWithProviders(<HistoryChart kind="temperature" range={{ from: extent[0], to: extent[1] }} series={[{ id: 'a', label: 'Salon', colorIndex: 0 }]} />);
    await screen.findByRole('toolbar', { name: 'Zoom et déplacement' });
    const url = String(fetch.mock.calls[0]![0]);
    expect(url).toContain(`from=${encodeURIComponent(new Date(extent[0]).toISOString())}`);
    expect(url).not.toContain('range=');
  });
});

function RangeHarness() {
  const [range, setRange] = useState<HistoryRange>('7d');
  return (
    <>
      <RangePresets value={range} onChange={setRange} />
      {typeof range !== 'string' && <CustomRangeFields value={range} onChange={setRange} />}
      <output>{typeof range === 'string' ? range : `${range.from}-${range.to}`}</output>
    </>
  );
}

describe('plage de visualisation', () => {
  it('valide les dates saisies', () => {
    const now = Date.UTC(2026, 9, 28, 12);
    expect(rangeError('2026-10-20T10:00', '2026-10-21T10:00', now)).toBeNull();
    expect(rangeError('2026-10-21T10:00', '2026-10-20T10:00', now)).toMatch(/fin doit suivre/);
    expect(rangeError('2026-10-21T10:00', '2026-10-21T10:30', now)).toMatch(/au moins une heure/);
    expect(rangeError('2026-11-21T10:00', '2026-11-22T10:00', now)).toMatch(/passé/);
    expect(rangeError('2020-01-01T00:00', '2026-01-01T00:00', now)).toMatch(/3 ans/);
    expect(rangeError('', '2026-10-21T10:00', now)).toMatch(/Indiquez/);
  });

  it('passe en plage personnalisée et n’applique que des dates cohérentes', async () => {
    renderWithProviders(<RangeHarness />);
    await userEvent.click(screen.getByRole('button', { name: 'Personnalisée' }));
    const from = screen.getByLabelText('Du');
    const to = screen.getByLabelText('Au');
    const before = screen.getByRole('status').textContent;
    fireEvent.change(to, { target: { value: '2026-10-01T08:00' } });
    fireEvent.change(from, { target: { value: '2026-10-02T08:00' } });
    expect(screen.getByRole('alert')).toHaveTextContent('La fin doit suivre le début.');
    expect(screen.getByRole('status').textContent).toBe(before);
    fireEvent.change(to, { target: { value: '2026-10-05T20:00' } });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(screen.getByRole('status')).toHaveTextContent(`${new Date('2026-10-02T08:00').getTime()}-${new Date('2026-10-05T20:00').getTime()}`);
    await userEvent.click(screen.getByRole('button', { name: '24 h' }));
    expect(screen.queryByLabelText('Du')).not.toBeInTheDocument();
  });
});
