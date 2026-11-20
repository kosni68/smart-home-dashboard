import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Archive, ChevronLeft, ChevronRight, Download, Loader2, PersonStanding, Play, Radar, Star, StarOff, Trash2, Video, VideoOff, X } from 'lucide-react';
import { type PointerEvent, useEffect, useRef, useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Input, Select } from '@/components/ui/form';
import { houseModes } from '@/features/house/HouseMode';
import { readPref, writePref } from '@/features/personalization/devicePrefs';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { formatDateTime, formatDuration } from '@/lib/format';
import type { CameraDetection, CameraTimeline, CameraView, Detection, RecordingRow } from '@/types/api';
import { detectionLabels } from './Detection';
import { recordingDuration } from './Recordings';
import { VideoDialog, hasVideo, localDate, statusBadges, videoFileName } from './Videos';

export function shiftDate(date: string, days: number): string {
  const [y, m, d] = date.split('-').map(Number);
  return localDate(new Date(y!, m! - 1, d! + days));
}

/** L'enregistrement couvre-t-il le début de la détection ? (à 30 s près : la vidéo démarre après l'événement) */
export function covers(r: RecordingRow, det: CameraDetection): boolean {
  const t = new Date(det.started_at).getTime();
  return r.camera_id === det.camera_id && new Date(r.started_at).getTime() - 30_000 <= t && new Date(r.stopped_at ?? r.ends_at).getTime() >= t;
}

/** Une vidéo de la chronologie et les détections qu'elle couvre, de la plus ancienne à la plus récente. */
export interface TimelineVideo {
  recording: RecordingRow;
  detections: CameraDetection[];
}

/**
 * Vidéos de la grille, de la plus récente à la plus ancienne : sur détection,
 * manuelles, du babyphone, de scénarios, en cours ou en échec. Les détections
 * qu'aucune vidéo ne couvre n'y figurent pas (seulement sur la frise).
 */
export function timelineVideos(recordings: RecordingRow[], detections: CameraDetection[]): TimelineVideo[] {
  return [...recordings]
    .sort((a, b) => b.started_at.localeCompare(a.started_at))
    .map((recording) => ({
      recording,
      detections: detections.filter((d) => covers(recording, d)).sort((a, b) => a.started_at.localeCompare(b.started_at)),
    }));
}

/** Détections à effacer avec ces vidéos : celles qu'aucune autre vidéo ne couvre. */
export function detectionsOnlyIn(chosen: TimelineVideo[], all: TimelineVideo[]): number[] {
  const ids = new Set(chosen.map((v) => v.recording.id));
  const elsewhere = new Set(all.filter((v) => !ids.has(v.recording.id)).flatMap((v) => v.detections.map((d) => d.id)));
  return [...new Set(chosen.flatMap((v) => v.detections.map((d) => d.id)))].filter((id) => !elsewhere.has(id));
}

const running = (r: RecordingRow) => r.status === 'recording';

/** Vidéo terminée, donc téléchargeable. */
const downloadable = (r: RecordingRow) => hasVideo(r) && !running(r);

/** Taille d'une copie de vidéo (Mo, Go). */
export function formatSize(bytes: number): string {
  const mb = bytes / (1024 * 1024);
  return mb >= 1024 ? `${(mb / 1024).toLocaleString('fr-FR', { maximumFractionDigits: 1 })} Go` : `${Math.max(1, Math.round(mb))} Mo`;
}

/** Télécharge les fichiers l'un après l'autre (le navigateur peut demander l'autorisation d'en recevoir plusieurs). */
async function downloadFiles(files: { url: string; name: string }[]) {
  for (const [i, file] of files.entries()) {
    if (i > 0) await new Promise((resolve) => setTimeout(resolve, 400));
    const link = document.createElement('a');
    link.href = file.url;
    link.download = file.name;
    document.body.append(link);
    link.click();
    link.remove();
  }
}

/**
 * Supprime des vidéos (pas celles en cours), puis les détections qu'elles
 * seules couvrent, avec leur photo.
 */
async function deleteVideos(videos: TimelineVideo[], all: TimelineVideo[]): Promise<number> {
  const detections = detectionsOnlyIn(videos, all);
  for (const v of videos) await api.deleteRecording(v.recording.id);
  if (detections.length > 0) await api.deleteDetections(detections);
  return videos.length;
}

/** Position (%) d'un instant dans la journée affichée. */
function at(iso: string, from: number, to: number): number {
  return Math.min(100, Math.max(0, ((new Date(iso).getTime() - from) / (to - from)) * 100));
}

const time = (iso: string, seconds = false) =>
  new Date(iso).toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit', ...(seconds ? { second: '2-digit' } : {}) });

const PAGE = 48;

const COLUMNS_KEY = 'shd-timeline-columns';

/** Colonnes de vignettes : le nombre choisi s'applique aux grands écrans, les petits en affichent moins. */
export const columnClasses: Record<string, string> = {
  auto: 'grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4',
  '1': 'grid-cols-1',
  '2': 'grid-cols-1 sm:grid-cols-2',
  '3': 'grid-cols-1 sm:grid-cols-2 lg:grid-cols-3',
  '4': 'grid-cols-1 sm:grid-cols-2 lg:grid-cols-4',
  '5': 'grid-cols-2 md:grid-cols-3 lg:grid-cols-5',
  '6': 'grid-cols-2 md:grid-cols-3 lg:grid-cols-6',
  '8': 'grid-cols-2 md:grid-cols-4 lg:grid-cols-8',
};
const COLUMN_CHOICES = ['auto', '1', '2', '3', '4', '5', '6', '8'];

function readColumns(): string {
  const value = readPref(COLUMNS_KEY);
  return value && value in columnClasses ? value : 'auto';
}

/** Vitesse de l'aperçu au survol, et délai avant son lancement (survol bref ignoré). */
export const PREVIEW_RATE = 4;
const PREVIEW_DELAY_MS = 350;

/** Instant de la vidéo (s) où commence l'aperçu : la détection, la vidéo démarrant 2 s avant l'enregistrement. */
export function previewStart(det: CameraDetection, recording: RecordingRow): number {
  return Math.max(0, (new Date(det.started_at).getTime() - new Date(recording.started_at).getTime()) / 1000);
}

/** Aperçu au survol de la souris ou du stylet (pas au toucher), après un court délai. */
function useHoverPreview(enabled: boolean) {
  const [active, setActive] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  if (!enabled) return { active: false, handlers: {} };
  return {
    active,
    handlers: {
      onPointerEnter: (e: PointerEvent) => {
        if (e.pointerType === 'touch') return;
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => setActive(true), PREVIEW_DELAY_MS);
      },
      onPointerLeave: () => {
        window.clearTimeout(timer.current);
        setActive(false);
      },
    },
  };
}

/** Vidéo muette et accélérée, superposée à la vignette dès que la lecture démarre. */
function PreviewVideo({ recording, start }: { recording: RecordingRow; start: number }) {
  const [playing, setPlaying] = useState(false);
  const [failed, setFailed] = useState(false);
  if (failed) return null;
  return (
    <div className="pointer-events-none absolute inset-0" data-testid="preview">
      <video
        className={cn('size-full bg-black object-cover transition-opacity', playing ? 'opacity-100' : 'opacity-0')}
        src={api.recordingVideoUrl(recording.id)}
        muted
        autoPlay
        loop
        playsInline
        aria-hidden
        onLoadedMetadata={(e) => {
          const video = e.currentTarget;
          video.defaultPlaybackRate = PREVIEW_RATE;
          video.playbackRate = PREVIEW_RATE;
          if (start > 0 && (!Number.isFinite(video.duration) || start < video.duration)) video.currentTime = start;
        }}
        onPlaying={() => setPlaying(true)}
        onError={() => setFailed(true)}
      />
      <span className="absolute right-1.5 bottom-1.5 flex items-center gap-1 rounded-md bg-black/60 px-1.5 py-0.5 text-[0.7rem] font-medium text-white">
        {playing ? (
          <>
            <Play className="size-3 fill-current" aria-hidden /> Aperçu ×{PREVIEW_RATE}
          </>
        ) : (
          <>
            <Loader2 className="size-3 animate-spin" aria-hidden /> Chargement…
          </>
        )}
      </span>
    </div>
  );
}

/** Frise de la journée : enregistrements (bandes) et détections (traits). */
function DayStrip({ label, detections, recordings, from, to }: { label: string; detections: CameraDetection[]; recordings: RecordingRow[]; from: number; to: number }) {
  return (
    <div className="grid grid-cols-[minmax(0,7rem)_1fr] items-center gap-2">
      <span className="truncate text-xs text-ink-2">{label}</span>
      <div className="relative h-6 overflow-hidden rounded-md bg-surface-2" aria-hidden>
        {recordings.map((r) => {
          const left = at(r.started_at, from, to);
          return <span key={r.id} className="absolute inset-y-0 bg-critical/25" style={{ left: `${left}%`, width: `${Math.max(0.3, at(r.stopped_at ?? r.ends_at, from, to) - left)}%` }} />;
        })}
        {detections.map((d) => (
          <span
            key={d.id}
            className={cn('absolute inset-y-1 w-0.5 rounded-full', d.detection === 'person' ? 'bg-serious' : 'bg-accent')}
            style={{ left: `${at(d.started_at, from, to)}%` }}
          />
        ))}
      </div>
    </div>
  );
}

/** Badge du nombre de détections d'un type couvertes par la vidéo. */
function DetectionCount({ kind, count }: { kind: Detection; count: number }) {
  if (count === 0) return null;
  const Icon = kind === 'person' ? PersonStanding : Radar;
  const label = detectionLabels[kind];
  return (
    <Badge tone={kind === 'person' ? 'serious' : 'accent'}>
      <Icon className="size-3" aria-hidden /> {count > 1 ? `${count} ${label.toLowerCase()}s` : label}
    </Badge>
  );
}

function VideoCard({
  video,
  camera,
  withDate,
  selected,
  canFavorite,
  canDelete,
  favoritePending,
  onSelect,
  onPlay,
  onFavorite,
  onDelete,
}: {
  video: TimelineVideo;
  camera: string;
  /** Date affichée avec l'heure (favoris de plusieurs jours). */
  withDate: boolean;
  selected: boolean;
  canFavorite: boolean;
  canDelete: boolean;
  favoritePending: boolean;
  onSelect: () => void;
  onPlay: () => void;
  onFavorite: () => void;
  onDelete: () => void;
}) {
  const { recording: r, detections } = video;
  const playable = hasVideo(r);
  const live = running(r);
  // Vignette : la photo prise au début de la première détection qui en a une.
  const photo = detections.find((d) => d.has_snapshot);
  const first = detections[0];
  const preview = useHoverPreview(playable && !live);
  const when = withDate ? formatDateTime(r.started_at) : time(r.started_at, true);
  const persons = detections.filter((d) => d.detection === 'person').length;
  const favorite = detections.some((d) => d.favorite);
  const mode = first?.house_mode;
  const status = statusBadges[r.status];
  return (
    <li className={cn('flex flex-col overflow-hidden rounded-xl border', selected ? 'border-accent ring-2 ring-accent' : 'border-line')}>
      <div className="relative aspect-video" {...preview.handlers}>
        <label className="absolute top-1.5 left-1.5 z-10 grid size-7 cursor-pointer place-items-center rounded-md bg-black/45 hover:bg-black/65" title="Sélectionner">
          <input
            type="checkbox"
            checked={selected}
            onChange={onSelect}
            aria-label={`Sélectionner la vidéo de ${camera} à ${when}`}
            className="size-4 cursor-pointer accent-accent"
          />
        </label>
        {playable ? (
          <button type="button" onClick={onPlay} className="block size-full bg-black" aria-label={`Lire la vidéo de ${camera} à ${when}`}>
            {photo ? (
              <img src={api.detectionSnapshotUrl(photo.id)} alt="" loading="lazy" className="size-full object-cover" />
            ) : (
              <span className="grid size-full place-items-center bg-surface-2 text-muted">
                <Video className="size-7" aria-hidden />
              </span>
            )}
          </button>
        ) : (
          <div className="grid size-full place-items-center bg-surface-2 text-muted">
            <span className="flex flex-col items-center gap-1 text-xs">
              <VideoOff className="size-5" aria-hidden /> Aucune vidéo
            </span>
          </div>
        )}
        {playable && !live && (
          <span className="pointer-events-none absolute right-1.5 bottom-1.5 rounded-md bg-black/60 px-1.5 py-0.5 text-[0.7rem] font-medium text-white tabular">
            {formatDuration(recordingDuration(r))}
          </span>
        )}
        {preview.active && <PreviewVideo recording={r} start={first ? previewStart(first, r) : 0} />}
      </div>
      <div className="flex flex-1 flex-col gap-1.5 p-2.5 text-sm">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="font-medium text-ink tabular">{when}</span>
          {status && <Badge tone={status.tone}>{status.label}</Badge>}
          <DetectionCount kind="person" count={persons} />
          <DetectionCount kind="motion" count={detections.length - persons} />
          {mode && mode !== 'home' && <Badge>{houseModes[mode].label}</Badge>}
          {favorite && !canFavorite && <Star className="size-3.5 fill-current text-warning" aria-label="Favori" />}
          {r.saved_bytes != null && (
            <Badge tone="good" title={`Vidéo copiée (${formatSize(r.saved_bytes)}) : conservée sans limite de durée`}>
              <Archive className="size-3" aria-hidden /> Vidéo sauvegardée
            </Badge>
          )}
        </div>
        <p className="truncate text-xs text-ink-2" title={r.reason}>
          {camera} · {r.reason}
        </p>
        {r.error && <p className="text-xs break-words text-critical">{r.error}</p>}
        <div className="mt-auto flex flex-wrap items-center gap-1">
          {playable && (
            <Button size="sm" variant="ghost" onClick={onPlay}>
              <Play className="size-4" aria-hidden /> Voir la vidéo
            </Button>
          )}
          <div className="ml-auto flex gap-0.5">
            {downloadable(r) && (
              <a
                href={api.recordingVideoUrl(r.id)}
                download={videoFileName(camera, r.started_at)}
                aria-label={`Télécharger la vidéo de ${camera} à ${when}`}
                title="Télécharger"
                className="grid size-8 place-items-center rounded-lg text-ink-2 hover:bg-surface-2 hover:text-ink"
              >
                <Download className="size-4" aria-hidden />
              </a>
            )}
            {canFavorite && detections.length > 0 && (
              <Button
                size="icon"
                variant="ghost"
                className="size-8"
                aria-label="Favori"
                aria-pressed={favorite}
                title={favorite ? 'Retirer des favoris' : 'Ajouter aux favoris (vidéo conservée sans limite de durée)'}
                disabled={favoritePending}
                onClick={onFavorite}
              >
                <Star className={cn('size-4', favorite && 'fill-current text-warning')} aria-hidden />
              </Button>
            )}
            {canDelete && !live && (
              <Button size="icon" variant="ghost" className="size-8" aria-label={`Supprimer la vidéo de ${camera} à ${when}`} title="Supprimer" onClick={onDelete}>
                <Trash2 className="size-4" aria-hidden />
              </Button>
            )}
          </div>
        </div>
      </div>
    </li>
  );
}

const detectionIds = (videos: TimelineVideo[]) => [...new Set(videos.flatMap((v) => v.detections.map((d) => d.id)))];

/** Chronologie d'une journée (ou de tous les favoris) : toutes les vidéos, avec la photo et le type des détections qu'elles couvrent. */
export function CameraTimelinePanel({ cameras }: { cameras: CameraView[] }) {
  const qc = useQueryClient();
  const { user, isAdmin } = useAuth();
  const { push } = useToast();
  const today = localDate(new Date());
  const [date, setDate] = useState(today);
  const [cameraId, setCameraId] = useState<string | null>(null);
  const [kind, setKind] = useState<'all' | Detection>('all');
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const [columns, setColumns] = useState(readColumns);
  const [shown, setShown] = useState(PAGE);
  const [playing, setPlaying] = useState<RecordingRow | null>(null);
  const [deleting, setDeleting] = useState<TimelineVideo | null>(null);
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [bulkDeleting, setBulkDeleting] = useState(false);
  const timeline = useQuery({ queryKey: keys.cameraTimeline(date, cameraId), queryFn: () => api.cameraTimeline(date, cameraId), enabled: !favoritesOnly });
  const favorites = useQuery({ queryKey: keys.cameraFavorites(cameraId), queryFn: () => api.cameraFavorites(cameraId), enabled: favoritesOnly });
  const name = (id: string | null) => cameras.find((c) => c.id === id)?.name ?? 'Caméra supprimée';
  const clearSelection = () => setSelected(new Set());
  const changeDate = (next: string) => {
    if (!next || next > today) return;
    setDate(next);
    setShown(PAGE);
    clearSelection();
  };
  const toggleSelected = (id: string) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const patchDetections = (rows: CameraDetection[]) => {
    const byId = new Map(rows.map((r) => [r.id, r]));
    qc.setQueriesData<CameraTimeline>({ queryKey: keys.cameraTimelineAll }, (old) => old && { ...old, detections: old.detections.map((d) => byId.get(d.id) ?? d) });
    void qc.invalidateQueries({ queryKey: keys.cameraFavoritesAll });
  };
  const refreshAfterDelete = () => {
    void qc.invalidateQueries({ queryKey: keys.cameraTimelineAll });
    void qc.invalidateQueries({ queryKey: keys.cameraFavoritesAll });
    void qc.invalidateQueries({ queryKey: keys.recordingsAll });
  };
  const changeColumns = (value: string) => {
    setColumns(value);
    writePref(COLUMNS_KEY, value);
  };

  const source = favoritesOnly ? favorites : timeline;
  const data = timeline.data;
  const all = timelineVideos(source.data?.recordings ?? [], source.data?.detections ?? []);
  const videos = all.filter((v) => kind === 'all' || v.detections.some((d) => d.detection === kind));
  const persons = data ? data.detections.filter((d) => d.detection === 'person').length : 0;
  const from = data ? new Date(data.from).getTime() : 0;
  const to = data ? new Date(data.to).getTime() : 1;
  const stripCameras = cameraId ? cameras.filter((c) => c.id === cameraId) : cameras.filter((c) => c.enabled || data?.detections.some((d) => d.camera_id === c.id));
  const visible = videos.slice(0, shown);
  const chosen = videos.filter((v) => selected.has(v.recording.id));
  const chosenDetections = detectionIds(chosen);
  const toDownload = chosen.filter((v) => downloadable(v.recording));
  const toDelete = chosen.filter((v) => !running(v.recording));
  const savedVideos = (favorites.data?.recordings ?? []).filter((r) => r.saved_bytes != null);

  const favorite = useMutation({
    mutationFn: (v: TimelineVideo) => api.setDetectionsFavorite(detectionIds([v]), !v.detections.some((d) => d.favorite)),
    onSuccess: (rows) => patchDetections(rows),
    onError: (e) => push({ title: 'Favori non enregistré', message: errorMessage(e), tone: 'error' }),
  });
  const remove = useMutation({
    mutationFn: (v: TimelineVideo) => deleteVideos([v], all),
    onSuccess: (_, v) => {
      setDeleting(null);
      setSelected((prev) => new Set([...prev].filter((id) => id !== v.recording.id)));
      push({ title: 'Vidéo supprimée', message: `${name(v.recording.camera_id)} · ${formatDateTime(v.recording.started_at)}`, tone: 'success' });
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
    onSettled: refreshAfterDelete,
  });
  const bulkFavorite = useMutation({
    mutationFn: ({ ids, favorite }: { ids: number[]; favorite: boolean; count: number }) => api.setDetectionsFavorite(ids, favorite),
    onSuccess: (rows, { favorite, count }) => {
      patchDetections(rows);
      clearSelection();
      push(
        favorite
          ? { title: `${count} vidéo(s) ajoutée(s) aux favoris`, message: 'Elles sont copiées pour être conservées sans limite de durée.', tone: 'success' }
          : { title: `${count} vidéo(s) retirée(s) des favoris`, tone: 'success' },
      );
    },
    onError: (e) => push({ title: 'Favoris non enregistrés', message: errorMessage(e), tone: 'error' }),
  });
  const bulkRemove = useMutation({
    mutationFn: (list: TimelineVideo[]) => deleteVideos(list, all),
    onSuccess: (count) => {
      setBulkDeleting(false);
      clearSelection();
      push({ title: `${count} vidéo(s) supprimée(s)`, tone: 'success' });
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
    onSettled: refreshAfterDelete,
  });

  const download = () => {
    void downloadFiles(toDownload.map(({ recording: r }) => ({ url: api.recordingVideoUrl(r.id), name: videoFileName(name(r.camera_id), r.started_at) })));
    const skipped = chosen.length - toDownload.length;
    const notes = [skipped > 0 && `${skipped} vidéo(s) en cours ou en échec ignorée(s).`, toDownload.length > 1 && 'Autorisez les téléchargements multiples si le navigateur le demande.'];
    push({ title: `Téléchargement de ${toDownload.length} vidéo(s)`, message: notes.filter(Boolean).join(' ') || undefined, tone: 'info' });
  };
  const favoriteChosen = (value: boolean) =>
    bulkFavorite.mutate({
      ids: chosenDetections,
      favorite: value,
      count: chosen.filter((v) => v.detections.length > 0 && (value || v.detections.some((d) => d.favorite))).length,
    });

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        {!favoritesOnly && (
          <div className="flex items-center gap-1">
            <Button size="icon" variant="ghost" aria-label="Jour précédent" onClick={() => changeDate(shiftDate(date, -1))}>
              <ChevronLeft className="size-4" />
            </Button>
            <Input aria-label="Jour" type="date" value={date} max={today} onChange={(e) => changeDate(e.target.value)} className="h-9 w-40" />
            <Button size="icon" variant="ghost" aria-label="Jour suivant" disabled={date >= today} onClick={() => changeDate(shiftDate(date, 1))}>
              <ChevronRight className="size-4" />
            </Button>
            {date !== today && (
              <Button size="sm" variant="ghost" onClick={() => changeDate(today)}>
                Aujourd'hui
              </Button>
            )}
          </div>
        )}
        {cameras.length > 1 && (
          <Select
            aria-label="Caméra"
            value={cameraId ?? ''}
            onChange={(e) => {
              setCameraId(e.target.value || null);
              clearSelection();
            }}
            className="h-9 w-44"
          >
            <option value="">Toutes les caméras</option>
            {cameras.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </Select>
        )}
        <div role="group" aria-label="Type de détection" className="flex rounded-lg border border-line p-0.5">
          {(['all', 'person', 'motion'] as const).map((k) => (
            <button
              key={k}
              type="button"
              aria-pressed={kind === k}
              onClick={() => {
                setKind(k);
                clearSelection();
              }}
              className={cn('rounded-md px-2.5 py-1 text-sm', kind === k ? 'bg-accent-soft font-medium text-accent-ink' : 'text-ink-2 hover:text-ink')}
            >
              {k === 'all' ? 'Tout' : `${detectionLabels[k]}s`}
            </button>
          ))}
        </div>
        <Button
          size="sm"
          variant={favoritesOnly ? 'primary' : 'secondary'}
          aria-pressed={favoritesOnly}
          onClick={() => {
            setFavoritesOnly(!favoritesOnly);
            setShown(PAGE);
            clearSelection();
          }}
        >
          <Star className={cn('size-4', favoritesOnly && 'fill-current')} aria-hidden /> Favoris
        </Button>
        <label className="flex items-center gap-2 text-sm text-ink-2 sm:ml-auto">
          Colonnes
          <Select value={columns} onChange={(e) => changeColumns(e.target.value)} className="h-9 w-24">
            {COLUMN_CHOICES.map((c) => (
              <option key={c} value={c}>
                {c === 'auto' ? 'Auto' : c}
              </option>
            ))}
          </Select>
        </label>
      </div>

      {source.isLoading && <LoadingState rows={2} />}
      {source.isError && <ErrorState error={source.error} onRetry={() => void source.refetch()} />}
      {favoritesOnly && all.length > 0 && (
        <p className="text-xs text-ink-2">
          {all.length} vidéo(s) en favoris, tous jours confondus, conservées sans limite de durée
          {savedVideos.length > 0 && ` · ${savedVideos.length} vidéo(s) sauvegardée(s), ${formatSize(savedVideos.reduce((sum, r) => sum + (r.saved_bytes ?? 0), 0))}`}.
        </p>
      )}
      {!favoritesOnly && data && (
        <div className="flex flex-col gap-1.5">
          {stripCameras.map((c) => (
            <DayStrip
              key={c.id}
              label={c.name}
              detections={data.detections.filter((d) => d.camera_id === c.id && (kind === 'all' || d.detection === kind))}
              recordings={data.recordings.filter((r) => r.camera_id === c.id)}
              from={from}
              to={to}
            />
          ))}
          <div className="grid grid-cols-[minmax(0,7rem)_1fr] gap-2 text-[0.7rem] text-muted tabular" aria-hidden>
            <span />
            <div className="flex justify-between">
              {['0 h', '6 h', '12 h', '18 h', '24 h'].map((h) => (
                <span key={h}>{h}</span>
              ))}
            </div>
          </div>
          <p className="text-xs text-ink-2">
            {`${data.recordings.length} vidéo(s) · ${data.detections.length} détection(s) dont ${persons} personne(s)`}{' '}
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-0.5 rounded-full bg-serious" /> personne
            </span>{' '}
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-0.5 rounded-full bg-accent" /> mouvement
            </span>{' '}
            <span className="inline-flex items-center gap-1">
              <span className="inline-block h-2.5 w-3 bg-critical/25" /> vidéo
            </span>
          </p>
        </div>
      )}

      {source.data &&
        (videos.length === 0 ? (
          favoritesOnly ? (
            <EmptyState
              title="Aucun favori"
              description="L'étoile d'une vidéo la met en favoris avec ses détections : elle est alors conservée sans limite de durée, grâce à une copie."
            />
          ) : (
            <EmptyState
              title="Aucune vidéo"
              description={
                kind === 'all'
                  ? 'Les vidéos de la journée apparaissent ici : enregistrements sur détection (avec la photo de la détection), manuels, du babyphone et des scénarios.'
                  : `Aucune vidéo ne couvre de détection de type « ${detectionLabels[kind].toLowerCase()} » ce jour-là.`
              }
            />
          )
        ) : (
          <ul className={cn('grid gap-3', columnClasses[columns] ?? columnClasses.auto)}>
            {visible.map((v) => (
              <VideoCard
                key={v.recording.id}
                video={v}
                camera={name(v.recording.camera_id)}
                withDate={favoritesOnly}
                selected={selected.has(v.recording.id)}
                canFavorite={user !== null}
                canDelete={isAdmin}
                favoritePending={favorite.isPending && favorite.variables?.recording.id === v.recording.id}
                onSelect={() => toggleSelected(v.recording.id)}
                onPlay={() => setPlaying(v.recording)}
                onFavorite={() => favorite.mutate(v)}
                onDelete={() => setDeleting(v)}
              />
            ))}
          </ul>
        ))}
      {source.data && videos.length > shown && (
        <Button size="sm" className="self-center" onClick={() => setShown(shown + PAGE)}>
          Afficher {Math.min(PAGE, videos.length - shown)} vidéo(s) de plus
        </Button>
      )}
      {chosen.length > 0 && (
        <div role="toolbar" aria-label="Actions sur la sélection" className="sticky bottom-3 z-20 flex flex-wrap items-center gap-2 rounded-xl border border-line bg-surface p-2 shadow-lg">
          <span className="px-1 text-sm font-medium text-ink tabular">{chosen.length} sélectionnée(s)</span>
          {visible.some((v) => !selected.has(v.recording.id)) && (
            <Button size="sm" variant="ghost" onClick={() => setSelected(new Set(visible.map((v) => v.recording.id)))}>
              Tout sélectionner
            </Button>
          )}
          {user !== null && chosenDetections.length > 0 && (
            <Button size="sm" loading={bulkFavorite.isPending} onClick={() => favoriteChosen(true)}>
              <Star className="size-4" aria-hidden /> Ajouter aux favoris
            </Button>
          )}
          {user !== null && chosen.some((v) => v.detections.some((d) => d.favorite)) && (
            <Button size="sm" loading={bulkFavorite.isPending} onClick={() => favoriteChosen(false)}>
              <StarOff className="size-4" aria-hidden /> Retirer des favoris
            </Button>
          )}
          <Button size="sm" disabled={toDownload.length === 0} onClick={download}>
            <Download className="size-4" aria-hidden /> Télécharger {toDownload.length} vidéo(s)
          </Button>
          {isAdmin && (
            <Button size="sm" variant="danger" disabled={toDelete.length === 0} onClick={() => setBulkDeleting(true)}>
              <Trash2 className="size-4" aria-hidden /> Supprimer
            </Button>
          )}
          <Button size="sm" variant="ghost" className="ml-auto" onClick={clearSelection}>
            <X className="size-4" aria-hidden /> Annuler
          </Button>
        </div>
      )}

      {playing && <VideoDialog recording={playing} camera={name(playing.camera_id)} onClose={() => setPlaying(null)} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title="Supprimer cette vidéo ?"
        description={
          deleting &&
          `${name(deleting.recording.camera_id)} · ${formatDateTime(deleting.recording.started_at)} — ${
            deleting.detections.length > 0 ? 'la vidéo et les photos de ses détections seront effacées' : 'la vidéo sera effacée'
          } définitivement.`
        }
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting)}
      />
      <ConfirmDialog
        open={bulkDeleting}
        onOpenChange={(o) => !o && setBulkDeleting(false)}
        title={`Supprimer ${toDelete.length} vidéo(s) ?`}
        description={`Les vidéos et les photos de leurs détections seront effacées définitivement.${toDelete.length < chosen.length ? ' Les enregistrements en cours sont conservés.' : ''}`}
        confirmLabel="Supprimer"
        loading={bulkRemove.isPending}
        onConfirm={() => bulkRemove.mutate(toDelete)}
      />
    </div>
  );
}
