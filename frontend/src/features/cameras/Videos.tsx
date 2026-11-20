import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Download, Play, Trash2, Video } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { formatDateTime, formatDuration } from '@/lib/format';
import type { RecordingRow } from '@/types/api';
import { recordingDuration } from './Recordings';

/** Date locale « AAAA-MM-JJ ». */
export function localDate(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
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

const time = (iso: string) => new Date(iso).toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit', second: '2-digit' });

/** Vidéo lisible : un enregistrement en échec n'a aucun morceau. */
export function hasVideo(r: RecordingRow): boolean {
  return r.status !== 'failed';
}

/** Lecteur d'un enregistrement, avec téléchargement. */
export function VideoDialog({ recording, camera, onClose }: { recording: RecordingRow; camera: string; onClose: () => void }) {
  const running = recording.status === 'recording';
  return (
    <Dialog open wide onOpenChange={(o) => !o && onClose()} title={`${camera} — vidéo de ${time(recording.started_at).slice(0, 5)}`}>
      <video className="aspect-video w-full rounded-lg bg-black" src={api.recordingVideoUrl(recording.id)} controls autoPlay playsInline />
      <div className="mt-2 flex flex-wrap items-center justify-between gap-2">
        <p className="text-xs text-muted">
          {running
            ? 'Enregistrement en cours : vidéo jusqu’à maintenant, sans avance rapide.'
            : 'Si la vidéo ne se lit pas (codec H.265 selon le navigateur), activez le transcodage H.264 de la caméra.'}
        </p>
        {!running && (
          <a
            href={api.recordingVideoUrl(recording.id)}
            download={videoFileName(camera, recording.started_at)}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-sm text-ink-2 hover:bg-surface-2 hover:text-ink"
          >
            <Download className="size-4" aria-hidden /> Télécharger
          </a>
        )}
      </div>
    </Dialog>
  );
}

export const statusBadges: Partial<Record<RecordingRow['status'], { tone: 'critical' | 'warning'; label: string }>> = {
  recording: { tone: 'critical', label: 'En cours' },
  failed: { tone: 'critical', label: 'Échec' },
  interrupted: { tone: 'warning', label: 'Interrompu' },
};

/**
 * Liste d'enregistrements : heure (et date), durée, motif, lecture et
 * téléchargement ; suppression par un administrateur si `canDelete`.
 */
export function RecordingList({
  recordings,
  cameraName,
  withDate = false,
  withCamera = false,
  canDelete = false,
}: {
  recordings: RecordingRow[];
  cameraName: (id: string | null) => string;
  withDate?: boolean;
  withCamera?: boolean;
  canDelete?: boolean;
}) {
  const qc = useQueryClient();
  const { isAdmin } = useAuth();
  const { push } = useToast();
  const [playing, setPlaying] = useState<RecordingRow | null>(null);
  const [deleting, setDeleting] = useState<RecordingRow | null>(null);
  const remove = useMutation({
    mutationFn: (r: RecordingRow) => api.deleteRecording(r.id),
    onSuccess: (_, r) => {
      setDeleting(null);
      push({ title: 'Vidéo supprimée', message: `${cameraName(r.camera_id)} · ${formatDateTime(r.started_at)}`, tone: 'success' });
      void qc.invalidateQueries({ queryKey: keys.recordingsAll });
      void qc.invalidateQueries({ queryKey: keys.cameraTimelineAll });
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
  });

  return (
    <>
      <ul className="flex flex-col divide-y divide-line">
        {recordings.map((r) => {
          const camera = cameraName(r.camera_id);
          const when = withDate ? formatDateTime(r.started_at) : time(r.started_at);
          const badge = statusBadges[r.status];
          const running = r.status === 'recording';
          return (
            <li key={r.id} className="flex flex-wrap items-center gap-x-3 gap-y-1.5 py-2">
              <Video className="size-4 shrink-0 text-muted" aria-hidden />
              <span className="shrink-0 text-sm font-medium text-ink tabular">{when}</span>
              {badge && <Badge tone={badge.tone}>{badge.label}</Badge>}
              {/* Petit écran : motif sur sa propre ligne, sous l'heure et les actions. */}
              <span className="order-last min-w-0 basis-full pl-7 text-sm break-words text-ink-2 sm:order-none sm:basis-0 sm:flex-1 sm:pl-0">
                {withCamera && `${camera} · `}
                {!running && `${formatDuration(recordingDuration(r))} · `}
                {r.reason}
                {r.error && <span className="block text-xs text-critical">{r.error}</span>}
              </span>
              <div className="ml-auto flex shrink-0 items-center gap-0.5">
                {hasVideo(r) && (
                  <Button size="sm" variant="ghost" onClick={() => setPlaying(r)} aria-label={`Voir la vidéo de ${camera} à ${when}`}>
                    <Play className="size-4" aria-hidden /> Voir
                  </Button>
                )}
                {hasVideo(r) && !running && (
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
                {canDelete && isAdmin && !running && (
                  <Button size="icon" variant="ghost" className="size-8" title="Supprimer" aria-label={`Supprimer la vidéo de ${camera} à ${when}`} onClick={() => setDeleting(r)}>
                    <Trash2 className="size-4" aria-hidden />
                  </Button>
                )}
              </div>
            </li>
          );
        })}
      </ul>
      {playing && <VideoDialog recording={playing} camera={cameraName(playing.camera_id)} onClose={() => setPlaying(null)} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title="Supprimer cette vidéo ?"
        description={deleting && `${cameraName(deleting.camera_id)} · ${formatDateTime(deleting.started_at)} — la vidéo sera effacée définitivement.`}
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting)}
      />
    </>
  );
}
