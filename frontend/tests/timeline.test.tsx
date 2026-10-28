import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { CameraTimelinePanel, localDate, recordingFor, shiftDate } from '@/features/cameras/Timeline';
import type { CameraDetection, CameraTimeline, CameraView, RecordingRow } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const camera = { id: 'cam-1', name: 'Entrée', enabled: true } as CameraView;

const detection = (overrides: Partial<CameraDetection>): CameraDetection => ({
  id: 1,
  camera_id: 'cam-1',
  detection: 'person',
  started_at: '2026-10-27T21:15:04Z',
  ended_at: '2026-10-27T21:15:44Z',
  house_mode: 'away',
  has_snapshot: true,
  ...overrides,
});

const recording: RecordingRow = {
  id: 'rec-1',
  camera_id: 'cam-1',
  path_name: 'entree-rec',
  started_at: '2026-10-27T21:15:06Z',
  ends_at: '2026-10-27T21:16:06Z',
  stopped_at: '2026-10-27T21:16:06Z',
  status: 'completed',
  reason: 'Scénario',
  source: 'automation:x',
  error: null,
};

describe('chronologie des caméras', () => {
  it('calcule les jours voisins et associe la vidéo à la détection', () => {
    expect(shiftDate('2026-10-31', 1)).toBe('2026-11-01');
    expect(shiftDate('2026-03-01', -1)).toBe('2026-02-28');
    expect(localDate(new Date(2026, 0, 5))).toBe('2026-01-05');
    expect(recordingFor(detection({}), [recording])).toBe(recording);
    expect(recordingFor(detection({ started_at: '2026-10-27T21:20:00Z' }), [recording])).toBeUndefined();
    expect(recordingFor(detection({ camera_id: 'autre' }), [recording])).toBeUndefined();
  });

  it('affiche les détections avec photo, mode et vidéo, filtrables par type', async () => {
    const timeline: CameraTimeline = {
      date: '2026-10-27',
      from: '2026-10-26T23:00:00Z',
      to: '2026-10-27T23:00:00Z',
      detections: [detection({}), detection({ id: 2, detection: 'motion', started_at: '2026-10-27T08:00:00Z', ended_at: null, house_mode: 'home', has_snapshot: false })],
      recordings: [recording],
    };
    mockFetch({ '/cameras/timeline': timeline });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    expect(await screen.findByText('2 détection(s) dont 1 personne(s) · 1 enregistrement(s)', { exact: false })).toBeInTheDocument();
    const cards = screen.getAllByRole('listitem');
    expect(cards).toHaveLength(2);
    const person = cards[0]!;
    expect(within(person).getByText('Absent')).toBeInTheDocument();
    expect(within(person).getByText(/40 s/)).toBeInTheDocument();
    expect(within(person).getByRole('button', { name: /agrandir la photo/i })).toBeInTheDocument();
    expect(within(person).getByRole('button', { name: /voir la vidéo/i })).toBeInTheDocument();
    expect(within(cards[1]!).getByText('Pas de photo')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Mouvements' }));
    expect(screen.getAllByRole('listitem')).toHaveLength(1);
    expect(screen.getByRole('button', { name: 'Jour suivant' })).toBeDisabled();
  });
});
