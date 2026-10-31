import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { RecordingsList } from '@/features/cameras/Recordings';
import type { CameraView, Page, RecordingRow } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const camera = { id: 'cam-1', name: 'Entrée', enabled: true } as CameraView;

const row = (overrides: Partial<RecordingRow>): RecordingRow => ({
  id: 'rec-1',
  camera_id: 'cam-1',
  path_name: 'cam-1-rec',
  started_at: '2026-10-27T21:15:06Z',
  ends_at: '2026-10-27T21:16:06Z',
  stopped_at: '2026-10-27T21:16:06Z',
  status: 'completed',
  reason: 'Mouvement',
  source: 'automation:x',
  error: null,
  ...overrides,
});

const page = (items: RecordingRow[]): Page<RecordingRow> => ({ items, limit: 10, offset: 0, has_more: false });

afterEach(() => vi.unstubAllGlobals());

describe('liste des enregistrements', () => {
  it('relit la vidéo via le backend et supprime un enregistrement après confirmation', async () => {
    let items = [row({}), row({ id: 'rec-2', status: 'recording', stopped_at: null })];
    const fetch = mockFetch({
      'GET /recordings': () => page(items),
      'DELETE /recordings/rec-1': () => {
        items = items.filter((r) => r.id !== 'rec-1');
        return new Response(null, { status: 204 });
      },
    });
    renderWithProviders(<RecordingsList cameras={[camera]} />);
    const list = await screen.findByRole('list');
    expect(within(list).getAllByRole('listitem')).toHaveLength(2);

    await userEvent.click(screen.getByRole('button', { name: 'Lire' }));
    expect(document.querySelector('video')).toHaveAttribute('src', '/api/recordings/rec-1/video');

    // Un enregistrement en cours ne peut pas être supprimé.
    const remove = screen.getAllByRole('button', { name: /Supprimer l'enregistrement de Entrée/ });
    expect(remove).toHaveLength(1);
    await userEvent.click(remove[0]!);
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('la vidéo sera effacée définitivement');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer' }));

    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/recordings/rec-1', expect.objectContaining({ method: 'DELETE' })));
    expect(await screen.findByText('Enregistrement supprimé')).toBeInTheDocument();
    await waitFor(() => expect(within(screen.getByRole('list')).getAllByRole('listitem')).toHaveLength(1));
    expect(document.querySelector('video'), 'lecteur fermé').toBeNull();
  });

  it('ne propose pas la suppression à un lecteur', async () => {
    mockFetch({ 'GET /recordings': page([row({})]) });
    renderWithProviders(<RecordingsList cameras={[camera]} />, { role: 'viewer' });
    expect(await screen.findByRole('button', { name: 'Lire' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Supprimer/ })).toBeNull();
  });
});
