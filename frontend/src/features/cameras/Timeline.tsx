import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Archive, ChevronLeft, ChevronRight, Download, ImageOff, Loader2, PersonStanding, Play, Radar, Star, StarOff, Trash2, X } from 'lucide-react';
import { type PointerEvent, useEffect, useRef, useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Input, Select } from '@/components/ui/form';
import { houseModes } from '@/features/house/HouseMode';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { formatDateTime, formatDuration } from '@/lib/format';
import type { CameraDetection, CameraTimeline, CameraView, Detection, RecordingRow } from '@/types/api';
import { detectionLabels } from './Detection';

/** Date locale « AAAA-MM-JJ ». */
export function localDate(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

export function shiftDate(date: string, days: number): string {
  const [y, m, d] = date.split('-').map(Number);
  return localDate(new Date(y!, m! - 1, d! + days));
}

/** Enregistrement terminé contenant le début de la détection (à 30 s près, la vidéo démarre après l'événement). */
export function recordingFor(det: CameraDetection, recordings: RecordingRow[]): RecordingRow | undefined {
  const t = new Date(det.started_at).getTime();
  return recordings.find(
    (r) =>
      r.camera_id === det.camera_id &&
      r.status === 'completed' &&
      new Date(r.started_at).getTime() - 30_000 <= t &&
      new Date(r.stopped_at ?? r.ends_at).getTime() >= t,
  );
}

/** Vidéos (sans doublon) des détections choisies. */
export function selectedVideos(detections: CameraDetection[], recordings: RecordingRow[]): RecordingRow[] {
  const videos = new Map<string, RecordingRow>();
  for (const d of detections) {
    const r = recordingFor(d, recordings);
    if (r) videos.set(r.id, r);
  }
  return [...videos.values()];
}

/** Nom du fichier téléchargé : caméra, puis date et heure locales de la vidéo. */
export function videoFileName(camera: string, iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, '0');
  const slug =
    camera
      .normalize('NFD')
      .replace(/[\u0300-\u036f]/g, '')
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '') || 'camera';
  return `${slug}-${localDate(d)}-${pad(d.getHours())}h${pad(d.getMinutes())}m${pad(d.getSeconds())}s.mp4`;
}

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
  try {
    const value = localStorage.getItem(COLUMNS_KEY);
    return value && value in columnClasses ? value : 'auto';
  } catch {
    return 'auto';
  }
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

function DetectionCard({
  det,
  camera,
  recording,
  withDate,
  selected,
  canFavorite,
  canDelete,
  favoritePending,
  onSelect,
  onPhoto,
  onPlay,
  onFavorite,
  onDelete,
}: {
  det: CameraDetection;
  camera: string;
  recording?: RecordingRow;
  /** Date affichée avec l'heure (favoris de plusieurs jours). */
  withDate: boolean;
  selected: boolean;
  canFavorite: boolean;
  canDelete: boolean;
  favoritePending: boolean;
  onSelect: () => void;
  onPhoto: () => void;
  onPlay: (r: RecordingRow) => void;
  onFavorite: () => void;
  onDelete: () => void;
}) {
  const Icon = det.detection === 'person' ? PersonStanding : Radar;
  const duration = det.ended_at ? (new Date(det.ended_at).getTime() - new Date(det.started_at).getTime()) / 1000 : null;
  const preview = useHoverPreview(Boolean(recording));
  const when = withDate ? formatDateTime(det.started_at) : time(det.started_at, true);
  return (
    <li className={cn('flex flex-col overflow-hidden rounded-xl border', selected ? 'border-accent ring-2 ring-accent' : 'border-line')}>
      <div className="relative aspect-video" {...preview.handlers}>
        <label className="absolute top-1.5 left-1.5 z-10 grid size-7 cursor-pointer place-items-center rounded-md bg-black/45 hover:bg-black/65" title="Sélectionner">
          <input
            type="checkbox"
            checked={selected}
            onChange={onSelect}
            aria-label={`Sélectionner la détection de ${camera} à ${when}`}
            className="size-4 cursor-pointer accent-accent"
          />
        </label>
        {det.has_snapshot ? (
          <button type="button" onClick={onPhoto} className="block size-full bg-black" aria-label={`Agrandir la photo de ${camera} à ${when}`}>
            <img src={api.detectionSnapshotUrl(det.id)} alt="" loading="lazy" className="size-full object-cover" />
          </button>
        ) : (
          <div className="grid size-full place-items-center bg-surface-2 text-muted">
            <span className="flex flex-col items-center gap-1 text-xs">
              <ImageOff className="size-5" aria-hidden /> Pas de photo
            </span>
          </div>
        )}
        {recording && preview.active && <PreviewVideo recording={recording} start={previewStart(det, recording)} />}
      </div>
      <div className="flex flex-1 flex-col gap-1.5 p-2.5 text-sm">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="font-medium text-ink tabular">{when}</span>
          <Badge tone={det.detection === 'person' ? 'serious' : 'accent'}>
            <Icon className="size-3" aria-hidden /> {detectionLabels[det.detection]}
          </Badge>
          {det.house_mode && det.house_mode !== 'home' && <Badge>{houseModes[det.house_mode].label}</Badge>}
          {det.favorite && !canFavorite && <Star className="size-3.5 fill-current text-warning" aria-label="Favori" />}
          {recording?.saved_bytes != null && (
            <Badge tone="good" title={`Vidéo copiée (${formatSize(recording.saved_bytes)}) : conservée sans limite de durée`}>
              <Archive className="size-3" aria-hidden /> Vidéo sauvegardée
            </Badge>
          )}
        </div>
        <p className="truncate text-xs text-ink-2">
          {camera}
          {duration !== null && ` · ${formatDuration(duration)}`}
        </p>
        {(recording || canFavorite || canDelete) && (
          <div className="mt-auto flex flex-wrap items-center gap-1">
            {recording && (
              <Button size="sm" variant="ghost" onClick={() => onPlay(recording)}>
                <Play className="size-4" aria-hidden /> Voir la vidéo
              </Button>
            )}
            <div className="ml-auto flex gap-0.5">
              {canFavorite && (
                <Button
                  size="icon"
                  variant="ghost"
                  className="size-8"
                  aria-label="Favori"
                  aria-pressed={det.favorite}
                  title={det.favorite ? 'Retirer des favoris' : 'Ajouter aux favoris (conservée sans limite de durée, vidéo comprise)'}
                  disabled={favoritePending}
                  onClick={onFavorite}
                >
                  <Star className={cn('size-4', det.favorite && 'fill-current text-warning')} aria-hidden />
                </Button>
              )}
              {canDelete && (
                <Button size="icon" variant="ghost" className="size-8" aria-label={`Supprimer la détection de ${camera} à ${when}`} title="Supprimer" onClick={onDelete}>
                  <Trash2 className="size-4" aria-hidden />
                </Button>
              )}
            </div>
          </div>
        )}
      </div>
    </li>
  );
}

/** Chronologie d'une journée (ou de tous les favoris) : détections avec vignette et enregistrements associés. */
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
  const [photo, setPhoto] = useState<CameraDetection | null>(null);
  const [playing, setPlaying] = useState<RecordingRow | null>(null);
  const [deleting, setDeleting] = useState<CameraDetection | null>(null);
  const [selected, setSelected] = useState<Set<number>>(() => new Set());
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
  const toggleSelected = (id: number) =>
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
  };
  const changeColumns = (value: string) => {
    setColumns(value);
    try {
      localStorage.setItem(COLUMNS_KEY, value);
    } catch {
      // préférence locale non conservée
    }
  };
  const favorite = useMutation({
    mutationFn: (d: CameraDetection) => api.setDetectionFavorite(d.id, !d.favorite),
    onSuccess: (row) => patchDetections([row]),
    onError: (e) => push({ title: 'Favori non enregistré', message: errorMessage(e), tone: 'error' }),
  });
  const remove = useMutation({
    mutationFn: (d: CameraDetection) => api.deleteDetection(d.id),
    onSuccess: (_, d) => {
      setDeleting(null);
      if (photo?.id === d.id) setPhoto(null);
      setSelected((prev) => new Set([...prev].filter((id) => id !== d.id)));
      push({ title: 'Détection supprimée', message: `${name(d.camera_id)} · ${formatDateTime(d.started_at)}`, tone: 'success' });
      refreshAfterDelete();
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
  });
  const bulkFavorite = useMutation({
    mutationFn: ({ ids, favorite }: { ids: number[]; favorite: boolean }) => api.setDetectionsFavorite(ids, favorite),
    onSuccess: (rows, { favorite }) => {
      patchDetections(rows);
      clearSelection();
      push(
        favorite
          ? { title: `${rows.length} détection(s) ajoutée(s) aux favoris`, message: 'Leurs vidéos sont copiées pour être conservées sans limite de durée.', tone: 'success' }
          : { title: `${rows.length} détection(s) retirée(s) des favoris`, tone: 'success' },
      );
    },
    onError: (e) => push({ title: 'Favoris non enregistrés', message: errorMessage(e), tone: 'error' }),
  });
  const bulkRemove = useMutation({
    mutationFn: (ids: number[]) => api.deleteDetections(ids),
    onSuccess: (result) => {
      setBulkDeleting(false);
      setPhoto(null);
      clearSelection();
      push({ title: `${result.deleted} détection(s) supprimée(s)`, message: `${result.videos} vidéo(s) effacée(s)`, tone: 'success' });
      refreshAfterDelete();
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
  });

  const source = favoritesOnly ? favorites : timeline;
  const data = timeline.data;
  const all = source.data?.detections ?? [];
  const recordings = source.data?.recordings ?? [];
  const detections = all.filter((d) => kind === 'all' || d.detection === kind);
  const persons = all.filter((d) => d.detection === 'person').length;
  const from = data ? new Date(data.from).getTime() : 0;
  const to = data ? new Date(data.to).getTime() : 1;
  const stripCameras = cameraId ? cameras.filter((c) => c.id === cameraId) : cameras.filter((c) => c.enabled || data?.detections.some((d) => d.camera_id === c.id));
  const visible = detections.slice(0, shown);
  const chosen = detections.filter((d) => selected.has(d.id));
  const chosenIds = chosen.map((d) => d.id);
  const videos = selectedVideos(chosen, recordings);
  const savedVideos = (favorites.data?.recordings ?? []).filter((r) => r.saved_bytes != null);
  const download = () => {
    void downloadFiles(videos.map((r) => ({ url: api.recordingVideoUrl(r.id), name: videoFileName(name(r.camera_id), r.started_at) })));
    const without = chosen.filter((d) => !recordingFor(d, recordings)).length;
    const notes = [without > 0 && `${without} détection(s) sans vidéo ignorée(s).`, videos.length > 1 && 'Autorisez les téléchargements multiples si le navigateur le demande.'];
    push({ title: `Téléchargement de ${videos.length} vidéo(s)`, message: notes.filter(Boolean).join(' ') || undefined, tone: 'info' });
  };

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
      {favoritesOnly && favorites.data && favorites.data.detections.length > 0 && (
        <p className="text-xs text-ink-2">
          {favorites.data.detections.length} détection(s) en favoris, tous jours confondus, conservées sans limite de durée avec leur photo et une copie de leur vidéo
          {savedVideos.length > 0 && ` · ${savedVideos.length} vidéo(s) sauvegardée(s), ${formatSize(savedVideos.reduce((sum, r) => sum + (r.saved_bytes ?? 0), 0))}`}.
        </p>
      )}
      {!favoritesOnly && data && (
        <div className="flex flex-col gap-1.5">
          {stripCameras.map((c) => (
            <DayStrip
              key={c.id}
              label={c.name}
              detections={detections.filter((d) => d.camera_id === c.id)}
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
            {data.detections.length === 0
              ? 'Aucune détection ce jour-là.'
              : `${data.detections.length} détection(s) dont ${persons} personne(s) · ${data.recordings.length} enregistrement(s)`}{' '}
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
        (detections.length === 0 ? (
          favoritesOnly ? (
            <EmptyState
              title="Aucun favori"
              description="L'étoile d'une détection la met en favoris : elle est alors conservée sans limite de durée, avec sa photo et une copie de sa vidéo."
            />
          ) : (
            <EmptyState
              title="Aucune détection"
              description="Les mouvements et personnes détectés par les caméras (détection ONVIF activée dans Configuration › Caméras) apparaissent ici, avec une photo."
            />
          )
        ) : (
          <ul className={cn('grid gap-3', columnClasses[columns] ?? columnClasses.auto)}>
            {visible.map((d) => (
              <DetectionCard
                key={d.id}
                det={d}
                camera={name(d.camera_id)}
                recording={recordingFor(d, recordings)}
                withDate={favoritesOnly}
                selected={selected.has(d.id)}
                canFavorite={user !== null}
                canDelete={isAdmin}
                favoritePending={favorite.isPending && favorite.variables?.id === d.id}
                onSelect={() => toggleSelected(d.id)}
                onPhoto={() => setPhoto(d)}
                onPlay={setPlaying}
                onFavorite={() => favorite.mutate(d)}
                onDelete={() => setDeleting(d)}
              />
            ))}
          </ul>
        ))}
      {source.data && detections.length > shown && (
        <Button size="sm" className="self-center" onClick={() => setShown(shown + PAGE)}>
          Afficher {Math.min(PAGE, detections.length - shown)} détection(s) de plus
        </Button>
      )}
      {chosen.length > 0 && (
        <div role="toolbar" aria-label="Actions sur la sélection" className="sticky bottom-3 z-20 flex flex-wrap items-center gap-2 rounded-xl border border-line bg-surface p-2 shadow-lg">
          <span className="px-1 text-sm font-medium text-ink tabular">{chosen.length} sélectionnée(s)</span>
          {visible.some((d) => !selected.has(d.id)) && (
            <Button size="sm" variant="ghost" onClick={() => setSelected(new Set(visible.map((d) => d.id)))}>
              Tout sélectionner
            </Button>
          )}
          {user !== null && (
            <Button size="sm" loading={bulkFavorite.isPending} onClick={() => bulkFavorite.mutate({ ids: chosenIds, favorite: true })}>
              <Star className="size-4" aria-hidden /> Ajouter aux favoris
            </Button>
          )}
          {user !== null && chosen.some((d) => d.favorite) && (
            <Button size="sm" loading={bulkFavorite.isPending} onClick={() => bulkFavorite.mutate({ ids: chosenIds, favorite: false })}>
              <StarOff className="size-4" aria-hidden /> Retirer des favoris
            </Button>
          )}
          <Button size="sm" disabled={videos.length === 0} onClick={download}>
            <Download className="size-4" aria-hidden /> Télécharger {videos.length} vidéo(s)
          </Button>
          {isAdmin && (
            <Button size="sm" variant="danger" onClick={() => setBulkDeleting(true)}>
              <Trash2 className="size-4" aria-hidden /> Supprimer
            </Button>
          )}
          <Button size="sm" variant="ghost" className="ml-auto" onClick={clearSelection}>
            <X className="size-4" aria-hidden /> Annuler
          </Button>
        </div>
      )}

      {photo && (
        <Dialog open wide onOpenChange={(o) => !o && setPhoto(null)} title={`${name(photo.camera_id)} — ${detectionLabels[photo.detection]} à ${time(photo.started_at, true)}`}>
          <img src={api.detectionSnapshotUrl(photo.id)} alt={`Photo de ${name(photo.camera_id)}`} className="w-full rounded-lg bg-black" />
        </Dialog>
      )}
      {playing && (
        <Dialog open wide onOpenChange={(o) => !o && setPlaying(null)} title={`${name(playing.camera_id)} — vidéo de ${time(playing.started_at)}`}>
          <video className="aspect-video w-full rounded-lg bg-black" src={api.recordingVideoUrl(playing.id)} controls autoPlay playsInline />
          <div className="mt-2 flex flex-wrap items-center justify-between gap-2">
            <p className="text-xs text-muted">Si la vidéo ne se lit pas (codec H.265 selon le navigateur), activez le transcodage H.264 de la caméra.</p>
            <a
              href={api.recordingVideoUrl(playing.id)}
              download={videoFileName(name(playing.camera_id), playing.started_at)}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-sm text-ink-2 hover:bg-surface-2 hover:text-ink"
            >
              <Download className="size-4" aria-hidden /> Télécharger
            </a>
          </div>
        </Dialog>
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title="Supprimer cette détection ?"
        description={
          deleting &&
          `${name(deleting.camera_id)} · ${formatDateTime(deleting.started_at)} — la détection, sa photo et sa vidéo seront effacées définitivement. Une vidéo qui couvre aussi une autre détection est conservée.`
        }
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting)}
      />
      <ConfirmDialog
        open={bulkDeleting}
        onOpenChange={(o) => !o && setBulkDeleting(false)}
        title={`Supprimer ${chosen.length} détection(s) ?`}
        description="Les détections, leurs photos et leurs vidéos seront effacées définitivement. Une vidéo qui couvre aussi une détection non sélectionnée est conservée."
        confirmLabel="Supprimer"
        loading={bulkRemove.isPending}
        onConfirm={() => bulkRemove.mutate(chosenIds)}
      />
    </div>
  );
}
