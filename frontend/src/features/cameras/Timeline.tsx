import { useQuery } from '@tanstack/react-query';
import { ChevronLeft, ChevronRight, ImageOff, PersonStanding, Play, Radar } from 'lucide-react';
import { useState } from 'react';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { Input, Select } from '@/components/ui/form';
import { houseModes } from '@/features/house/HouseMode';
import { cn } from '@/lib/cn';
import { formatDuration } from '@/lib/format';
import type { CameraDetection, CameraView, Detection, RecordingRow } from '@/types/api';
import { detectionLabels } from './Detection';
import { playbackUrl } from './Recordings';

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

/** Position (%) d'un instant dans la journée affichée. */
function at(iso: string, from: number, to: number): number {
  return Math.min(100, Math.max(0, ((new Date(iso).getTime() - from) / (to - from)) * 100));
}

const time = (iso: string, seconds = false) =>
  new Date(iso).toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit', ...(seconds ? { second: '2-digit' } : {}) });

const PAGE = 48;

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
  onPhoto,
  onPlay,
}: {
  det: CameraDetection;
  camera: string;
  recording?: RecordingRow;
  onPhoto: () => void;
  onPlay: (r: RecordingRow) => void;
}) {
  const Icon = det.detection === 'person' ? PersonStanding : Radar;
  const duration = det.ended_at ? (new Date(det.ended_at).getTime() - new Date(det.started_at).getTime()) / 1000 : null;
  return (
    <li className="flex flex-col overflow-hidden rounded-xl border border-line">
      {det.has_snapshot ? (
        <button type="button" onClick={onPhoto} className="block aspect-video bg-black" aria-label={`Agrandir la photo de ${camera} à ${time(det.started_at, true)}`}>
          <img src={api.detectionSnapshotUrl(det.id)} alt="" loading="lazy" className="size-full object-cover" />
        </button>
      ) : (
        <div className="grid aspect-video place-items-center bg-surface-2 text-muted">
          <span className="flex flex-col items-center gap-1 text-xs">
            <ImageOff className="size-5" aria-hidden /> Pas de photo
          </span>
        </div>
      )}
      <div className="flex flex-col gap-1.5 p-2.5 text-sm">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="font-medium text-ink tabular">{time(det.started_at, true)}</span>
          <Badge tone={det.detection === 'person' ? 'serious' : 'accent'}>
            <Icon className="size-3" aria-hidden /> {detectionLabels[det.detection]}
          </Badge>
          {det.house_mode && det.house_mode !== 'home' && <Badge>{houseModes[det.house_mode].label}</Badge>}
        </div>
        <p className="truncate text-xs text-ink-2">
          {camera}
          {duration !== null && ` · ${formatDuration(duration)}`}
        </p>
        {recording && (
          <Button size="sm" variant="ghost" className="self-start" onClick={() => onPlay(recording)}>
            <Play className="size-4" aria-hidden /> Voir la vidéo
          </Button>
        )}
      </div>
    </li>
  );
}

/** Chronologie d'une journée : détections avec vignette et enregistrements associés. */
export function CameraTimelinePanel({ cameras }: { cameras: CameraView[] }) {
  const today = localDate(new Date());
  const [date, setDate] = useState(today);
  const [cameraId, setCameraId] = useState<string | null>(null);
  const [kind, setKind] = useState<'all' | Detection>('all');
  const [shown, setShown] = useState(PAGE);
  const [photo, setPhoto] = useState<CameraDetection | null>(null);
  const [playing, setPlaying] = useState<RecordingRow | null>(null);
  const timeline = useQuery({ queryKey: keys.cameraTimeline(date, cameraId), queryFn: () => api.cameraTimeline(date, cameraId) });
  const name = (id: string | null) => cameras.find((c) => c.id === id)?.name ?? 'Caméra supprimée';
  const changeDate = (next: string) => {
    if (!next || next > today) return;
    setDate(next);
    setShown(PAGE);
  };

  const data = timeline.data;
  const detections = (data?.detections ?? []).filter((d) => kind === 'all' || d.detection === kind);
  const persons = (data?.detections ?? []).filter((d) => d.detection === 'person').length;
  const from = data ? new Date(data.from).getTime() : 0;
  const to = data ? new Date(data.to).getTime() : 1;
  const stripCameras = cameraId ? cameras.filter((c) => c.id === cameraId) : cameras.filter((c) => c.enabled || data?.detections.some((d) => d.camera_id === c.id));

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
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
        {cameras.length > 1 && (
          <Select aria-label="Caméra" value={cameraId ?? ''} onChange={(e) => setCameraId(e.target.value || null)} className="h-9 w-44">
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
              onClick={() => setKind(k)}
              className={cn('rounded-md px-2.5 py-1 text-sm', kind === k ? 'bg-accent-soft font-medium text-accent-ink' : 'text-ink-2 hover:text-ink')}
            >
              {k === 'all' ? 'Tout' : `${detectionLabels[k]}s`}
            </button>
          ))}
        </div>
      </div>

      {timeline.isLoading && <LoadingState rows={2} />}
      {timeline.isError && <ErrorState error={timeline.error} onRetry={() => void timeline.refetch()} />}
      {data && (
        <>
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

          {detections.length === 0 ? (
            <EmptyState
              title="Aucune détection"
              description="Les mouvements et personnes détectés par les caméras (détection ONVIF activée dans Configuration › Caméras) apparaissent ici, avec une photo."
            />
          ) : (
            <ul className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
              {detections.slice(0, shown).map((d) => (
                <DetectionCard
                  key={d.id}
                  det={d}
                  camera={name(d.camera_id)}
                  recording={recordingFor(d, data.recordings)}
                  onPhoto={() => setPhoto(d)}
                  onPlay={setPlaying}
                />
              ))}
            </ul>
          )}
          {detections.length > shown && (
            <Button size="sm" className="self-center" onClick={() => setShown(shown + PAGE)}>
              Afficher {Math.min(PAGE, detections.length - shown)} détection(s) de plus
            </Button>
          )}
        </>
      )}

      {photo && (
        <Dialog open wide onOpenChange={(o) => !o && setPhoto(null)} title={`${name(photo.camera_id)} — ${detectionLabels[photo.detection]} à ${time(photo.started_at, true)}`}>
          <img src={api.detectionSnapshotUrl(photo.id)} alt={`Photo de ${name(photo.camera_id)}`} className="w-full rounded-lg bg-black" />
        </Dialog>
      )}
      {playing && (
        <Dialog open wide onOpenChange={(o) => !o && setPlaying(null)} title={`${name(playing.camera_id)} — vidéo de ${time(playing.started_at)}`}>
          <video className="aspect-video w-full rounded-lg bg-black" src={playbackUrl(playing)} controls autoPlay playsInline />
          <p className="mt-2 text-xs text-muted">Si la vidéo ne se lit pas (codec H.265 selon le navigateur), activez le transcodage H.264 de la caméra.</p>
        </Dialog>
      )}
    </div>
  );
}
