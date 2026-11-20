import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CameraTimelinePanel, PREVIEW_RATE, covers, detectionsOnlyIn, formatSize, previewStart, shiftDate, timelineVideos } from '@/features/cameras/Timeline';
import { localDate, videoFileName } from '@/features/cameras/Videos';
import type { CameraDetection, CameraFavorites, CameraTimeline, CameraView, RecordingRow } from '@/types/api';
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
  favorite: false,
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
  saved_bytes: null,
};

/** Vidéo du matin, qui couvre une détection de 8 h. */
const morning: RecordingRow = { ...recording, id: 'rec-2', started_at: '2026-10-27T07:59:58Z', ends_at: '2026-10-27T08:01:00Z', stopped_at: '2026-10-27T08:01:00Z' };

const manual: RecordingRow = {
  ...recording,
  id: 'rec-manuel',
  started_at: '2026-10-27T06:00:00Z',
  ends_at: '2026-10-27T06:05:00Z',
  stopped_at: '2026-10-27T06:05:00Z',
  reason: 'Chambre : enregistrement manuel par lecteur',
  source: 'babyphone',
};
const running: RecordingRow = { ...manual, id: 'rec-cours', started_at: '2026-10-27T22:00:00Z', ends_at: '2026-10-27T22:05:00Z', stopped_at: null, status: 'recording' };
const failed: RecordingRow = { ...manual, id: 'rec-echec', started_at: '2026-10-27T05:00:00Z', status: 'failed', error: 'aucune vidéo reçue' };

const day = (detections: CameraDetection[], recordings: RecordingRow[] = [recording]): CameraTimeline => ({
  date: '2026-10-27',
  from: '2026-10-26T23:00:00Z',
  to: '2026-10-27T23:00:00Z',
  detections,
  recordings,
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  localStorage.clear();
});

describe('chronologie des caméras', () => {
  it('calcule les jours voisins, les vidéos et les détections qu’elles couvrent', () => {
    expect(shiftDate('2026-10-31', 1)).toBe('2026-11-01');
    expect(shiftDate('2026-03-01', -1)).toBe('2026-02-28');
    expect(localDate(new Date(2026, 0, 5))).toBe('2026-01-05');
    expect(covers(recording, detection({})), 'la vidéo démarre après la détection').toBe(true);
    expect(covers(recording, detection({ started_at: '2026-10-27T21:20:00Z' }))).toBe(false);
    expect(covers(recording, detection({ camera_id: 'autre' }))).toBe(false);

    const late = detection({ id: 2, started_at: '2026-10-27T21:15:30Z' });
    const alone = detection({ id: 3, started_at: '2026-10-27T03:00:00Z' });
    expect(timelineVideos([manual, recording], [late, detection({}), alone]), 'la plus récente d’abord, détections dans l’ordre').toEqual([
      { recording, detections: [detection({}), late] },
      { recording: manual, detections: [] },
    ]);

    // Une vidéo plus courte couvre aussi la première détection : elle la garde.
    const overlap: RecordingRow = { ...recording, id: 'rec-court', started_at: '2026-10-27T21:15:00Z', stopped_at: '2026-10-27T21:15:20Z' };
    const all = timelineVideos([recording, overlap], [detection({}), late]);
    expect(detectionsOnlyIn([all.find((v) => v.recording.id === 'rec-1')!], all)).toEqual([2]);
    expect(detectionsOnlyIn(all, all)).toEqual([1, 2]);

    expect(previewStart(detection({}), recording), 'détection avant le début de la vidéo').toBe(0);
    expect(previewStart(detection({ started_at: '2026-10-27T21:15:36Z' }), recording)).toBe(30);
    expect(videoFileName('Entrée Jardin', '2026-01-05T08:04:09')).toBe('entree-jardin-2026-01-05-08h04m09s.mp4');
    expect(videoFileName('§', '2026-01-05T08:04:09')).toBe('camera-2026-01-05-08h04m09s.mp4');
    expect(formatSize(350 * 1024 * 1024)).toBe('350 Mo');
    expect(formatSize(1.5 * 1024 * 1024 * 1024)).toBe('1,5 Go');
  });

  it('affiche une carte par vidéo, détections sans vidéo exclues, filtrables par type', async () => {
    const detections = [
      detection({ has_snapshot: false }),
      detection({ id: 4, started_at: '2026-10-27T21:15:20Z' }),
      detection({ id: 3, detection: 'motion', started_at: '2026-10-27T21:15:40Z', house_mode: 'home' }),
      detection({ id: 2, detection: 'motion', started_at: '2026-10-27T08:00:00Z', ended_at: null, house_mode: 'home' }),
    ];
    mockFetch({ '/cameras/timeline': day(detections, [recording, manual, running, failed]) });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />, { role: 'viewer' });
    expect(await screen.findByText('4 vidéo(s) · 4 détection(s) dont 2 personne(s)', { exact: false })).toBeInTheDocument();
    const cards = screen.getAllByRole('listitem');
    expect(cards, 'aucune carte pour la détection de 8 h, sans vidéo').toHaveLength(4);
    const [live, onDetection, babyphone, broken] = cards as [HTMLElement, HTMLElement, HTMLElement, HTMLElement];

    expect(onDetection.querySelector('img')).toHaveAttribute('src', '/api/cameras/detections/4/snapshot');
    expect(within(onDetection).getByText('2 personnes')).toBeInTheDocument();
    expect(within(onDetection).getByText('Mouvement')).toBeInTheDocument();
    expect(within(onDetection).getByText('Absent')).toBeInTheDocument();
    expect(within(onDetection).getByText('1 min')).toBeInTheDocument();
    expect(within(onDetection).getByText('Entrée · Scénario')).toBeInTheDocument();
    expect(within(onDetection).getByRole('link', { name: /Télécharger la vidéo/ })).toHaveAttribute('href', '/api/recordings/rec-1/video');
    expect(within(onDetection).getByRole('button', { name: 'Favori' })).toBeInTheDocument();

    expect(within(live).getByText('En cours')).toBeInTheDocument();
    expect(within(live).queryByRole('link', { name: /Télécharger/ }), 'en cours : pas encore de fichier').toBeNull();
    expect(babyphone.querySelector('img'), 'sans détection : pas de photo').toBeNull();
    expect(within(babyphone).getByText('Entrée · Chambre : enregistrement manuel par lecteur')).toBeInTheDocument();
    expect(within(babyphone).getByText('5 min')).toBeInTheDocument();
    expect(within(babyphone).queryByRole('button', { name: 'Favori' }), 'favori réservé aux vidéos de détection').toBeNull();
    expect(within(broken).getByText('Échec')).toBeInTheDocument();
    expect(within(broken).getByText('aucune vidéo reçue')).toBeInTheDocument();
    expect(within(broken).queryByRole('button', { name: /Voir la vidéo/ }), 'échec : aucune vidéo').toBeNull();
    expect(screen.queryByRole('button', { name: /Supprimer/ }), 'lecteur : pas de suppression').toBeNull();

    await userEvent.click(within(babyphone).getByRole('button', { name: /Lire la vidéo/ }));
    const dialog = await screen.findByRole('dialog');
    expect(dialog.querySelector('video')).toHaveAttribute('src', '/api/recordings/rec-manuel/video');
    await userEvent.keyboard('{Escape}');

    await userEvent.click(screen.getByRole('button', { name: 'Personnes' }));
    expect(screen.getAllByRole('listitem')).toHaveLength(1);
    expect(screen.getByRole('button', { name: 'Jour suivant' })).toBeDisabled();
  });

  it('signale une journée sans vidéo', async () => {
    mockFetch({ '/cameras/timeline': day([detection({})], []) });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    expect(await screen.findByText('Aucune vidéo')).toBeInTheDocument();
    expect(screen.getByText('0 vidéo(s) · 1 détection(s) dont 1 personne(s)', { exact: false })).toBeInTheDocument();
  });
});

describe('favoris, suppression, colonnes et aperçu de la chronologie', () => {
  it('met une vidéo en favoris et la retrouve dans la vue des favoris', async () => {
    let favorite = false;
    const fetch = mockFetch({
      'GET /cameras/timeline': () => day([detection({ favorite })]),
      'PUT /cameras/detections/favorite': (init?: RequestInit) => {
        const body = JSON.parse(String(init?.body)) as { ids: number[]; favorite: boolean };
        favorite = body.favorite;
        return body.ids.map((id) => detection({ id, favorite }));
      },
      'GET /cameras/favorites': (): CameraFavorites => (favorite ? { detections: [detection({ favorite })], recordings: [recording] } : { detections: [], recordings: [] }),
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />, { role: 'viewer' });
    const star = await screen.findByRole('button', { name: 'Favori' });
    expect(star).toHaveAttribute('aria-pressed', 'false');
    expect(screen.queryByRole('button', { name: /Supprimer la vidéo/ }), 'suppression réservée aux administrateurs').toBeNull();
    await userEvent.click(star);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Favori' })).toHaveAttribute('aria-pressed', 'true'));
    expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/favorite', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ ids: [1], favorite: true }) }));

    await userEvent.click(screen.getByRole('button', { name: 'Favoris' }));
    expect(await screen.findByText(/1 vidéo\(s\) en favoris/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Favoris' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.queryByRole('button', { name: 'Jour précédent' }), 'pas de navigation par jour').toBeNull();
    expect(within(screen.getByRole('listitem')).getByText(/27\/10\/2026/), 'date affichée').toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Favori' }));
    expect(await screen.findByText('Aucun favori')).toBeInTheDocument();
  });

  it("n'affiche que l'étoile d'un favori à l'invité du mode kiosque", async () => {
    mockFetch({ 'GET /cameras/timeline': day([detection({ favorite: true })]) });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />, { role: null });
    expect(await screen.findByLabelText('Favori')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Favori' })).toBeNull();
    expect(screen.queryByRole('button', { name: /Supprimer/ })).toBeNull();
  });

  it('supprime une vidéo et ses détections après confirmation (administrateurs)', async () => {
    let recordings = [recording, manual];
    let detections = [detection({})];
    const fetch = mockFetch({
      'GET /cameras/timeline': () => day(detections, recordings),
      'DELETE /recordings/rec-1': () => {
        recordings = recordings.filter((r) => r.id !== 'rec-1');
        return new Response(null, { status: 204 });
      },
      'POST /cameras/detections/delete': () => {
        detections = [];
        return { deleted: 1, videos: 0 };
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    const remove = await screen.findAllByRole('button', { name: /Supprimer la vidéo de Entrée/ });
    expect(remove).toHaveLength(2);
    await userEvent.click(remove[0]!);
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('la vidéo et les photos de ses détections seront effacées définitivement');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/delete', expect.objectContaining({ method: 'POST', body: JSON.stringify({ ids: [1] }) })));
    expect(fetch).toHaveBeenCalledWith('/api/recordings/rec-1', expect.objectContaining({ method: 'DELETE' }));
    expect(await screen.findByText('Vidéo supprimée')).toBeInTheDocument();
    await waitFor(() => expect(screen.getAllByRole('button', { name: /Supprimer la vidéo de Entrée/ })).toHaveLength(1));
  });

  it('supprime une vidéo sans détection sans toucher aux détections', async () => {
    let recordings = [recording, manual];
    const fetch = mockFetch({
      'GET /cameras/timeline': () => day([detection({})], recordings),
      'DELETE /recordings/rec-manuel': () => {
        recordings = [recording];
        return new Response(null, { status: 204 });
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    const cards = await screen.findAllByRole('listitem');
    await userEvent.click(within(cards[1]!).getByRole('button', { name: /Supprimer la vidéo de Entrée/ }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('la vidéo sera effacée définitivement');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/recordings/rec-manuel', expect.objectContaining({ method: 'DELETE' })));
    expect(await screen.findByText('Vidéo supprimée')).toBeInTheDocument();
    await waitFor(() => expect(screen.getAllByRole('listitem')).toHaveLength(1));
    expect(fetch).not.toHaveBeenCalledWith('/api/cameras/detections/delete', expect.anything());
  });

  it("règle le nombre de colonnes et le conserve sur l'appareil", async () => {
    mockFetch({ 'GET /cameras/timeline': day([detection({})]) });
    const { unmount } = renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    const columns = await screen.findByRole('combobox', { name: 'Colonnes' });
    expect(within(columns).getAllByRole('option').map((o) => o.textContent)).toEqual(['Auto', '1', '2', '3', '4', '5', '6', '8']);
    expect(await screen.findByRole('list')).toHaveClass('xl:grid-cols-4');
    await userEvent.selectOptions(columns, '6');
    expect(screen.getByRole('list')).toHaveClass('lg:grid-cols-6');
    unmount();
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    expect(await screen.findByRole('combobox', { name: 'Colonnes' })).toHaveValue('6');
    expect(await screen.findByRole('list')).toHaveClass('lg:grid-cols-6');
  });

  it('lance un aperçu accéléré de la vidéo au survol de la vignette', async () => {
    mockFetch({ 'GET /cameras/timeline': day([detection({})], [recording, running]) });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    const [live, done] = await screen.findAllByRole('button', { name: /Lire la vidéo/ });
    await userEvent.hover(live!.parentElement!);
    await userEvent.hover(done!.parentElement!);
    const preview = await screen.findByTestId('preview');
    expect(screen.getAllByTestId('preview'), 'pas d’aperçu accéléré d’un enregistrement en cours').toHaveLength(1);
    const video = preview.querySelector('video')!;
    expect(video).toHaveAttribute('src', '/api/recordings/rec-1/video');
    expect(video.muted).toBe(true);
    video.dispatchEvent(new Event('loadedmetadata'));
    expect(video.playbackRate).toBe(PREVIEW_RATE);
    await userEvent.unhover(done!.parentElement!);
    expect(screen.queryByTestId('preview')).toBeNull();
  });
});

describe('sélection de vidéos de la chronologie', () => {
  const two = () => day([detection({}), detection({ id: 2, detection: 'motion', started_at: '2026-10-27T08:00:00Z' })], [recording, morning]);

  it('met une sélection en favoris et vide la sélection', async () => {
    const fetch = mockFetch({
      'GET /cameras/timeline': two,
      'PUT /cameras/detections/favorite': (init?: RequestInit) => {
        const { ids } = JSON.parse(String(init?.body)) as { ids: number[] };
        return ids.map((id) => detection({ id, favorite: true }));
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />, { role: 'viewer' });
    const boxes = await screen.findAllByRole('checkbox', { name: /Sélectionner la vidéo/ });
    expect(screen.queryByRole('toolbar'), 'barre affichée seulement avec une sélection').toBeNull();
    await userEvent.click(boxes[0]!);
    const bar = screen.getByRole('toolbar', { name: 'Actions sur la sélection' });
    expect(bar).toHaveTextContent('1 sélectionnée(s)');
    expect(within(bar).queryByRole('button', { name: /Supprimer/ }), 'suppression réservée aux administrateurs').toBeNull();
    await userEvent.click(within(bar).getByRole('button', { name: 'Tout sélectionner' }));
    expect(bar).toHaveTextContent('2 sélectionnée(s)');
    expect(within(bar).getByRole('button', { name: /Télécharger 2 vidéo/ })).toBeEnabled();
    await userEvent.click(within(bar).getByRole('button', { name: /Ajouter aux favoris/ }));
    await waitFor(() =>
      expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/favorite', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ ids: [1, 2], favorite: true }) })),
    );
    expect(await screen.findByText('2 vidéo(s) ajoutée(s) aux favoris')).toBeInTheDocument();
    expect(screen.queryByRole('toolbar')).toBeNull();
    for (const star of screen.getAllByRole('button', { name: 'Favori' })) expect(star).toHaveAttribute('aria-pressed', 'true');
  });

  it('supprime une sélection après confirmation (administrateurs)', async () => {
    let timeline = two();
    const fetch = mockFetch({
      'GET /cameras/timeline': () => timeline,
      'DELETE /recordings/rec-1': () => new Response(null, { status: 204 }),
      'DELETE /recordings/rec-2': () => new Response(null, { status: 204 }),
      'POST /cameras/detections/delete': () => {
        timeline = day([], []);
        return { deleted: 2, videos: 0 };
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    for (const box of await screen.findAllByRole('checkbox', { name: /Sélectionner la vidéo/ })) await userEvent.click(box);
    await userEvent.click(within(screen.getByRole('toolbar')).getByRole('button', { name: /Supprimer/ }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('Supprimer 2 vidéo(s) ?');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/delete', expect.objectContaining({ method: 'POST', body: JSON.stringify({ ids: [1, 2] }) })));
    expect(fetch).toHaveBeenCalledWith('/api/recordings/rec-1', expect.objectContaining({ method: 'DELETE' }));
    expect(fetch).toHaveBeenCalledWith('/api/recordings/rec-2', expect.objectContaining({ method: 'DELETE' }));
    expect(await screen.findByText('2 vidéo(s) supprimée(s)')).toBeInTheDocument();
    expect(await screen.findByText('Aucune vidéo')).toBeInTheDocument();
  });

  it('télécharge les vidéos terminées de la sélection', async () => {
    mockFetch({ 'GET /cameras/timeline': { ...two(), recordings: [recording, morning, manual, running] } });
    const clicked: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
      clicked.push(`${this.getAttribute('href')} ${this.download}`);
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    for (const box of await screen.findAllByRole('checkbox', { name: /Sélectionner la vidéo/ })) await userEvent.click(box);
    await userEvent.click(screen.getByRole('button', { name: 'Télécharger 3 vidéo(s)' }));
    await waitFor(() => expect(clicked).toHaveLength(3));
    expect(clicked[0]).toMatch(/^\/api\/recordings\/rec-1\/video entree-\d{4}-\d\d-\d\d-\d\dh15m06s\.mp4$/);
    expect(clicked[1]).toMatch(/^\/api\/recordings\/rec-2\/video entree-/);
    expect(clicked[2]).toMatch(/^\/api\/recordings\/rec-manuel\/video entree-/);
    expect(await screen.findByText('Téléchargement de 3 vidéo(s)')).toBeInTheDocument();
    expect(screen.getByText(/1 vidéo\(s\) en cours ou en échec ignorée\(s\)/)).toBeInTheDocument();
  });

  it('vide la sélection quand le filtre change', async () => {
    mockFetch({ 'GET /cameras/timeline': two });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    await userEvent.click((await screen.findAllByRole('checkbox', { name: /Sélectionner la vidéo/ }))[0]!);
    expect(screen.getByRole('toolbar')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Personnes' }));
    expect(screen.queryByRole('toolbar')).toBeNull();
    expect(screen.getByRole('checkbox', { name: /Sélectionner la vidéo/ })).not.toBeChecked();
  });

  it('signale la vidéo sauvegardée des favoris et la place occupée', async () => {
    const saved = { ...recording, saved_bytes: 42 * 1024 * 1024 };
    mockFetch({
      'GET /cameras/timeline': day([detection({ favorite: true })], [saved]),
      'GET /cameras/favorites': { detections: [detection({ favorite: true })], recordings: [saved] },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    expect(await screen.findByText('Vidéo sauvegardée')).toHaveAttribute('title', expect.stringContaining('42 Mo'));
    await userEvent.click(screen.getByRole('button', { name: 'Favoris' }));
    expect(await screen.findByText(/1 vidéo\(s\) sauvegardée\(s\), 42 Mo/)).toBeInTheDocument();
  });

  it('propose le téléchargement de la vidéo en cours de lecture', async () => {
    mockFetch({ 'GET /cameras/timeline': day([detection({})]) });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    await userEvent.click(await screen.findByRole('button', { name: /Voir la vidéo/ }));
    const link = await within(await screen.findByRole('dialog')).findByRole('link', { name: 'Télécharger' });
    expect(link).toHaveAttribute('href', '/api/recordings/rec-1/video');
    expect(link.getAttribute('download')).toMatch(/^entree-\d{4}-\d\d-\d\d-\d\dh\d\dm\d\ds\.mp4$/);
  });
});
