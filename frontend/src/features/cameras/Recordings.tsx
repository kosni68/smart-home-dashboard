import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Circle, Download, Play, Square, X } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Badge, type Tone } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useAuth } from '@/hooks/useAuth';
import { useNow } from '@/hooks/useNow';
import { useToast } from '@/hooks/useToast';
import { formatDateTime, formatDuration } from '@/lib/format';
import type { CameraView, RecordingRow } from '@/types/api';

/** Marge avant/après : la vidéo démarre quelques secondes après l'événement. */
const MARGIN_SECONDS = 2;

export function recordingDuration(r: Pick<RecordingRow, 'started_at' | 'ends_at' | 'stopped_at'>): number {
  const end = new Date(r.stopped_at ?? r.ends_at).getTime();
  return Math.max(0, (end - new Date(r.started_at).getTime()) / 1000);
}

/** Adresse de relecture (MP4) via le relais authentifié de la passerelle vidéo. */
export function playbackUrl(r: Pick<RecordingRow, 'path_name' | 'started_at' | 'ends_at' | 'stopped_at'>): string {
  const start = new Date(new Date(r.started_at).getTime() - MARGIN_SECONDS * 1000).toISOString();
  const params = new URLSearchParams({
    path: r.path_name,
    start,
    duration: String(Math.ceil(recordingDuration(r)) + 2 * MARGIN_SECONDS),
    format: 'mp4',
  });
  return `/media/playback/get?${params.toString()}`;
}

const statusLabels: Record<RecordingRow['status'], { label: string; tone: Tone }> = {
  recording: { label: 'En cours', tone: 'critical' },
  completed: { label: 'Terminé', tone: 'good' },
  failed: { label: 'Échec', tone: 'warning' },
  interrupted: { label: 'Interrompu', tone: 'neutral' },
};

/** Indicateur d'enregistrement en cours. */
export function RecordingBadge({ camera }: { camera: CameraView }) {
  const now = useNow(1000);
  const until = camera.status.recording_until ? new Date(camera.status.recording_until).getTime() : 0;
  if (until <= now) return null;
  return (
    <Badge tone="critical" aria-label="Enregistrement en cours">
      <Circle className="size-2.5 animate-pulse-dot fill-current text-critical" aria-hidden />
      REC · {formatDuration((until - now) / 1000)}
    </Badge>
  );
}

/** Démarre ou arrête l'enregistrement (administrateurs, si activé). */
export function RecordButton({ camera, enabled }: { camera: CameraView; enabled: boolean }) {
  const qc = useQueryClient();
  const { isAdmin } = useAuth();
  const { push } = useToast();
  const recording = Boolean(camera.status.recording_until && new Date(camera.status.recording_until).getTime() > Date.now());
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: keys.cameras });
    void qc.invalidateQueries({ queryKey: keys.recordingsAll });
  };
  const start = useMutation({
    mutationFn: () => api.startRecording(camera.id),
    onSuccess: () => {
      push({ title: 'Enregistrement démarré', message: camera.name, tone: 'success' });
      refresh();
    },
    onError: (e) => push({ title: 'Enregistrement impossible', message: errorMessage(e), tone: 'error' }),
  });
  const stop = useMutation({
    mutationFn: () => api.stopRecording(camera.id),
    onSuccess: refresh,
    onError: (e) => push({ title: 'Arrêt impossible', message: errorMessage(e), tone: 'error' }),
  });
  if (!isAdmin || !enabled || !camera.enabled) return null;
  return recording ? (
    <Button size="sm" variant="ghost" onClick={() => stop.mutate()} loading={stop.isPending} aria-label={`Arrêter l'enregistrement de ${camera.name}`}>
      <Square className="size-4 fill-current" aria-hidden /> Arrêter
    </Button>
  ) : (
    <Button size="sm" variant="ghost" onClick={() => start.mutate()} loading={start.isPending} aria-label={`Enregistrer ${camera.name}`}>
      <Circle className="size-4 fill-current text-critical" aria-hidden /> Enregistrer
    </Button>
  );
}

export function RecordingsList({ cameras }: { cameras: CameraView[] }) {
  const [cameraId, setCameraId] = useState<string | null>(null);
  const [offset, setOffset] = useState(0);
  const [playing, setPlaying] = useState<RecordingRow | null>(null);
  const list = useQuery({ queryKey: [...keys.recordings(cameraId), offset], queryFn: () => api.recordings(cameraId, 10, offset) });
  const name = (id: string | null) => cameras.find((c) => c.id === id)?.name ?? 'Caméra supprimée';

  return (
    <div className="flex flex-col gap-3">
      {cameras.length > 1 && (
        <div role="group" aria-label="Filtrer par caméra" className="flex flex-wrap gap-1">
          {[{ id: null, name: 'Toutes' }, ...cameras].map((c) => (
            <Button
              key={c.id ?? 'all'}
              size="sm"
              variant={cameraId === c.id ? 'primary' : 'secondary'}
              aria-pressed={cameraId === c.id}
              onClick={() => {
                setCameraId(c.id);
                setOffset(0);
              }}
            >
              {c.name}
            </Button>
          ))}
        </div>
      )}
      {playing && (
        <div className="flex flex-col gap-2 rounded-xl border border-line p-2">
          <div className="flex items-center justify-between gap-2 px-1">
            <span className="text-sm font-medium text-ink">
              {name(playing.camera_id)} · {formatDateTime(playing.started_at)}
            </span>
            <Button size="icon" variant="ghost" aria-label="Fermer le lecteur" onClick={() => setPlaying(null)}>
              <X className="size-4" />
            </Button>
          </div>
          <video key={playing.id} className="aspect-video w-full rounded-lg bg-black" src={playbackUrl(playing)} controls autoPlay playsInline />
          <p className="px-1 text-xs text-muted">Si la vidéo ne se lit pas (codec H.265 selon le navigateur), téléchargez-la ou activez le transcodage H.264 de la caméra.</p>
        </div>
      )}
      {list.isLoading && <LoadingState rows={2} />}
      {list.isError && <ErrorState error={list.error} onRetry={() => void list.refetch()} />}
      {list.data && list.data.items.length === 0 && (
        <EmptyState title="Aucun enregistrement" description="Les vidéos déclenchées par un scénario ou par le bouton « Enregistrer » apparaîtront ici." />
      )}
      {list.data && list.data.items.length > 0 && (
        <ul className="flex flex-col divide-y divide-line rounded-xl border border-line">
          {list.data.items.map((r) => {
            const status = statusLabels[r.status];
            const playable = r.status === 'completed';
            return (
              <li key={r.id} className="flex flex-col gap-2 px-3 py-2.5 sm:flex-row sm:items-center">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2 text-sm">
                    <span className="font-medium text-ink">{name(r.camera_id)}</span>
                    <span className="text-ink-2 tabular">{formatDateTime(r.started_at)}</span>
                    <span className="text-ink-2">· {formatDuration(recordingDuration(r))}</span>
                    <Badge tone={status.tone}>{status.label}</Badge>
                  </div>
                  <p className="truncate text-xs text-muted">
                    {r.reason}
                    {r.error && ` — ${r.error}`}
                  </p>
                </div>
                {playable && (
                  <div className="flex gap-1">
                    <Button size="sm" variant="ghost" onClick={() => setPlaying(r)}>
                      <Play className="size-4" aria-hidden /> Lire
                    </Button>
                    <a
                      href={playbackUrl(r)}
                      download={`enregistrement-${r.started_at.slice(0, 19).replace(/[:T]/g, '-')}.mp4`}
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-sm text-ink-2 hover:bg-surface-2 hover:text-ink"
                    >
                      <Download className="size-4" aria-hidden /> Télécharger
                    </a>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {(offset > 0 || list.data?.has_more) && (
        <div className="flex justify-end gap-2">
          <Button size="sm" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - 10))}>
            Plus récents
          </Button>
          <Button size="sm" disabled={!list.data?.has_more} onClick={() => setOffset(offset + 10)}>
            Plus anciens
          </Button>
        </div>
      )}
    </div>
  );
}
