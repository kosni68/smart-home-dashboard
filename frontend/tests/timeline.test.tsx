import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CameraTimelinePanel, PREVIEW_RATE, formatSize, otherVideos, previewStart, recordingFor, selectedVideos, shiftDate } from '@/features/cameras/Timeline';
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

const day = (detections: CameraDetection[]): CameraTimeline => ({
  date: '2026-10-27',
  from: '2026-10-26T23:00:00Z',
  to: '2026-10-27T23:00:00Z',
  detections,
  recordings: [recording],
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  localStorage.clear();
});

describe('chronologie des caméras', () => {
  it('calcule les jours voisins et associe la vidéo à la détection', () => {
    expect(shiftDate('2026-10-31', 1)).toBe('2026-11-01');
    expect(shiftDate('2026-03-01', -1)).toBe('2026-02-28');
    expect(localDate(new Date(2026, 0, 5))).toBe('2026-01-05');
    expect(recordingFor(detection({}), [recording])).toBe(recording);
    expect(recordingFor(detection({ started_at: '2026-10-27T21:20:00Z' }), [recording])).toBeUndefined();
    expect(recordingFor(detection({ camera_id: 'autre' }), [recording])).toBeUndefined();
    expect(previewStart(detection({}), recording), 'détection avant le début de la vidéo').toBe(0);
    expect(previewStart(detection({ started_at: '2026-10-27T21:15:36Z' }), recording)).toBe(30);
    // Deux détections couvertes par la même vidéo : un seul téléchargement.
    expect(selectedVideos([detection({}), detection({ id: 2, started_at: '2026-10-27T21:15:30Z' }), detection({ id: 3, started_at: '2026-10-27T08:00:00Z' })], [recording])).toEqual([
      recording,
    ]);
    expect(videoFileName('Entrée Jardin', '2026-01-05T08:04:09')).toBe('entree-jardin-2026-01-05-08h04m09s.mp4');
    expect(videoFileName('§', '2026-01-05T08:04:09')).toBe('camera-2026-01-05-08h04m09s.mp4');
    expect(formatSize(350 * 1024 * 1024)).toBe('350 Mo');
    expect(formatSize(1.5 * 1024 * 1024 * 1024)).toBe('1,5 Go');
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

describe('favoris, suppression, colonnes et aperçu de la chronologie', () => {
  it('met une détection en favoris et la retrouve dans la vue des favoris', async () => {
    let favorite = false;
    const fetch = mockFetch({
      'GET /cameras/timeline': () => day([detection({ favorite })]),
      'PUT /cameras/detections/1/favorite': (init?: RequestInit) => {
        favorite = (JSON.parse(String(init?.body)) as { favorite: boolean }).favorite;
        return detection({ favorite });
      },
      'GET /cameras/favorites': (): CameraFavorites => ({ detections: favorite ? [detection({ favorite })] : [], recordings: [recording] }),
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />, { role: 'viewer' });
    const star = await screen.findByRole('button', { name: 'Favori' });
    expect(star).toHaveAttribute('aria-pressed', 'false');
    expect(screen.queryByRole('button', { name: /Supprimer la détection/ }), 'suppression réservée aux administrateurs').toBeNull();
    await userEvent.click(star);
    await waitFor(() => expect(screen.getByRole('button', { name: 'Favori' })).toHaveAttribute('aria-pressed', 'true'));
    expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/1/favorite', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ favorite: true }) }));

    await userEvent.click(screen.getByRole('button', { name: 'Favoris' }));
    expect(await screen.findByText(/1 détection\(s\) en favoris/)).toBeInTheDocument();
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

  it('supprime une détection après confirmation (administrateurs)', async () => {
    let detections = [detection({}), detection({ id: 2, detection: 'motion', started_at: '2026-10-27T08:00:00Z' })];
    const fetch = mockFetch({
      'GET /cameras/timeline': () => day(detections),
      'DELETE /cameras/detections/1': () => {
        detections = detections.filter((d) => d.id !== 1);
        return new Response(null, { status: 204 });
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    const remove = await screen.findAllByRole('button', { name: /Supprimer la détection de Entrée/ });
    expect(remove).toHaveLength(2);
    await userEvent.click(remove[0]!);
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('sa photo et sa vidéo seront effacées définitivement');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/1', expect.objectContaining({ method: 'DELETE' })));
    expect(await screen.findByText('Détection supprimée')).toBeInTheDocument();
    await waitFor(() => expect(screen.getAllByRole('button', { name: /Supprimer la détection de Entrée/ })).toHaveLength(1));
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
    mockFetch({ 'GET /cameras/timeline': day([detection({}), detection({ id: 2, started_at: '2026-10-27T08:00:00Z' })]) });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    const [withVideo, withoutVideo] = await screen.findAllByRole('button', { name: /Agrandir la photo/ });
    await userEvent.hover(withoutVideo!.parentElement!);
    await userEvent.hover(withVideo!.parentElement!);
    const preview = await screen.findByTestId('preview');
    expect(screen.getAllByTestId('preview'), 'seule la détection couverte par une vidéo').toHaveLength(1);
    const video = preview.querySelector('video')!;
    expect(video).toHaveAttribute('src', '/api/recordings/rec-1/video');
    expect(video.muted).toBe(true);
    video.dispatchEvent(new Event('loadedmetadata'));
    expect(video.playbackRate).toBe(PREVIEW_RATE);
    await userEvent.unhover(withVideo!.parentElement!);
    expect(screen.queryByTestId('preview')).toBeNull();
  });
});

describe('sélection de détections de la chronologie', () => {
  const two = () => day([detection({}), detection({ id: 2, detection: 'motion', started_at: '2026-10-27T08:00:00Z' })]);

  it('met une sélection en favoris et vide la sélection', async () => {
    const fetch = mockFetch({
      'GET /cameras/timeline': two,
      'PUT /cameras/detections/favorite': (init?: RequestInit) => {
        const { ids } = JSON.parse(String(init?.body)) as { ids: number[] };
        return ids.map((id) => detection({ id, favorite: true }));
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />, { role: 'viewer' });
    const boxes = await screen.findAllByRole('checkbox', { name: /Sélectionner la détection/ });
    expect(screen.queryByRole('toolbar'), 'barre affichée seulement avec une sélection').toBeNull();
    await userEvent.click(boxes[0]!);
    const bar = screen.getByRole('toolbar', { name: 'Actions sur la sélection' });
    expect(bar).toHaveTextContent('1 sélectionnée(s)');
    expect(within(bar).queryByRole('button', { name: /Supprimer/ }), 'suppression réservée aux administrateurs').toBeNull();
    await userEvent.click(within(bar).getByRole('button', { name: 'Tout sélectionner' }));
    expect(bar).toHaveTextContent('2 sélectionnée(s)');
    expect(within(bar).getByRole('button', { name: /Télécharger 1 vidéo/ })).toBeEnabled();
    await userEvent.click(within(bar).getByRole('button', { name: /Ajouter aux favoris/ }));
    await waitFor(() =>
      expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/favorite', expect.objectContaining({ method: 'PUT', body: JSON.stringify({ ids: [1, 2], favorite: true }) })),
    );
    expect(await screen.findByText('2 détection(s) ajoutée(s) aux favoris')).toBeInTheDocument();
    expect(screen.queryByRole('toolbar')).toBeNull();
    for (const star of screen.getAllByRole('button', { name: 'Favori' })) expect(star).toHaveAttribute('aria-pressed', 'true');
  });

  it('supprime une sélection après confirmation (administrateurs)', async () => {
    let detections = two().detections;
    const fetch = mockFetch({
      'GET /cameras/timeline': () => day(detections),
      'POST /cameras/detections/delete': () => {
        detections = [];
        return { deleted: 2, videos: 1 };
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    for (const box of await screen.findAllByRole('checkbox', { name: /Sélectionner la détection/ })) await userEvent.click(box);
    await userEvent.click(within(screen.getByRole('toolbar')).getByRole('button', { name: /Supprimer/ }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('Supprimer 2 détection(s) ?');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/cameras/detections/delete', expect.objectContaining({ method: 'POST', body: JSON.stringify({ ids: [1, 2] }) })));
    expect(await screen.findByText('2 détection(s) supprimée(s)')).toBeInTheDocument();
    expect(screen.getByText('1 vidéo(s) effacée(s)')).toBeInTheDocument();
    expect(await screen.findByText('Aucune détection')).toBeInTheDocument();
  });

  it('télécharge les vidéos de la sélection, sans doublon', async () => {
    const other: RecordingRow = { ...recording, id: 'rec-2', started_at: '2026-10-27T07:59:58Z', ends_at: '2026-10-27T08:01:00Z', stopped_at: '2026-10-27T08:01:00Z' };
    mockFetch({
      'GET /cameras/timeline': {
        ...day([detection({}), detection({ id: 2, started_at: '2026-10-27T21:15:30Z' }), detection({ id: 3, started_at: '2026-10-27T08:00:00Z' }), detection({ id: 4, started_at: '2026-10-27T03:00:00Z' })]),
        recordings: [recording, other],
      },
    });
    const clicked: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (this: HTMLAnchorElement) {
      clicked.push(`${this.getAttribute('href')} ${this.download}`);
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    for (const box of await screen.findAllByRole('checkbox', { name: /Sélectionner la détection/ })) await userEvent.click(box);
    await userEvent.click(screen.getByRole('button', { name: 'Télécharger 2 vidéo(s)' }));
    await waitFor(() => expect(clicked).toHaveLength(2));
    expect(clicked[0]).toMatch(/^\/api\/recordings\/rec-1\/video entree-\d{4}-\d\d-\d\d-\d\dh15m06s\.mp4$/);
    expect(clicked[1]).toMatch(/^\/api\/recordings\/rec-2\/video entree-/);
    expect(await screen.findByText('Téléchargement de 2 vidéo(s)')).toBeInTheDocument();
    expect(screen.getByText(/1 détection\(s\) sans vidéo ignorée\(s\)/)).toBeInTheDocument();
  });

  it('vide la sélection quand le filtre change', async () => {
    mockFetch({ 'GET /cameras/timeline': two });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    await userEvent.click((await screen.findAllByRole('checkbox', { name: /Sélectionner la détection/ }))[0]!);
    expect(screen.getByRole('toolbar')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Personnes' }));
    expect(screen.queryByRole('toolbar')).toBeNull();
    expect(screen.getByRole('checkbox', { name: /Sélectionner la détection/ })).not.toBeChecked();
  });

  it('signale la vidéo sauvegardée des favoris et la place occupée', async () => {
    const saved = { ...recording, saved_bytes: 42 * 1024 * 1024 };
    mockFetch({
      'GET /cameras/timeline': { ...day([detection({ favorite: true })]), recordings: [saved] },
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
    const link = await screen.findByRole('link', { name: 'Télécharger' });
    expect(link).toHaveAttribute('href', '/api/recordings/rec-1/video');
    expect(link.getAttribute('download')).toMatch(/^entree-\d{4}-\d\d-\d\d-\d\dh\d\dm\d\ds\.mp4$/);
  });
});

describe('autres vidéos de la chronologie', () => {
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

  it('garde les enregistrements sans détection couverte, du plus récent au plus ancien', () => {
    expect(otherVideos([recording, manual, running], [detection({})])).toEqual([running, manual]);
    expect(otherVideos([recording], [])).toEqual([recording]);
  });

  it('liste les vidéos sans détection, lisibles et téléchargeables', async () => {
    mockFetch({ 'GET /cameras/timeline': { ...day([detection({})]), recordings: [recording, manual, running, failed] } });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />, { role: 'viewer' });
    const section = await screen.findByRole('region', { name: 'Autres vidéos (3)' });
    const rows = within(section).getAllByRole('listitem');
    expect(rows.map((r) => r.textContent)).toEqual([
      expect.stringMatching(/En cours.*enregistrement manuel par lecteur/),
      expect.stringMatching(/5 min · Chambre : enregistrement manuel par lecteur/),
      expect.stringMatching(/Échec.*aucune vidéo reçue/),
    ]);
    expect(within(rows[0]!).queryByRole('link', { name: /Télécharger/ }), 'en cours : pas encore de fichier').toBeNull();
    expect(within(rows[2]!).queryByRole('button', { name: /Voir la vidéo/ }), 'échec : aucune vidéo').toBeNull();
    expect(within(rows[1]!).getByRole('link', { name: /Télécharger la vidéo/ })).toHaveAttribute('href', '/api/recordings/rec-manuel/video');
    expect(within(section).queryByRole('button', { name: /Supprimer/ }), 'lecteur : pas de suppression').toBeNull();

    await userEvent.click(within(rows[1]!).getByRole('button', { name: /Voir la vidéo/ }));
    const dialog = await screen.findByRole('dialog');
    expect(dialog.querySelector('video')).toHaveAttribute('src', '/api/recordings/rec-manuel/video');

    await userEvent.keyboard('{Escape}');
    await userEvent.click(screen.getByRole('button', { name: 'Personnes' }));
    expect(screen.queryByRole('region', { name: /Autres vidéos/ }), 'section propre au filtre « Tout »').toBeNull();
  });

  it('supprime une vidéo sans détection après confirmation (administrateurs)', async () => {
    let recordings = [recording, manual];
    const fetch = mockFetch({
      'GET /cameras/timeline': () => ({ ...day([detection({})]), recordings }),
      'DELETE /recordings/rec-manuel': () => {
        recordings = [recording];
        return new Response(null, { status: 204 });
      },
    });
    renderWithProviders(<CameraTimelinePanel cameras={[camera]} />);
    const section = await screen.findByRole('region', { name: 'Autres vidéos (1)' });
    await userEvent.click(within(section).getByRole('button', { name: /Supprimer la vidéo de Entrée/ }));
    await userEvent.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/recordings/rec-manuel', expect.objectContaining({ method: 'DELETE' })));
    expect(await screen.findByText('Vidéo supprimée')).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole('region', { name: /Autres vidéos/ })).toBeNull());
  });
});
