import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Circle, Square } from 'lucide-react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useAuth } from '@/hooks/useAuth';
import { useNow } from '@/hooks/useNow';
import { useToast } from '@/hooks/useToast';
import { formatDuration } from '@/lib/format';
import type { CameraView, RecordingRow } from '@/types/api';

export function recordingDuration(r: Pick<RecordingRow, 'started_at' | 'ends_at' | 'stopped_at'>): number {
  const end = new Date(r.stopped_at ?? r.ends_at).getTime();
  return Math.max(0, (end - new Date(r.started_at).getTime()) / 1000);
}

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
