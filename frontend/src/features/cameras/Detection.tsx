import { PersonStanding, Radar } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import type { CameraEvent, CameraView, Detection } from '@/types/api';

export const detectionLabels: Record<Detection, string> = {
  motion: 'Mouvement',
  person: 'Personne',
};

export const cameraEventLabels: Record<CameraEvent, string> = {
  motion: 'Mouvement détecté',
  person: 'Personne détectée',
  offline: 'Caméra hors ligne',
  online: 'Caméra de nouveau en ligne',
};

/** Événements exigeant la détection ONVIF de la caméra. */
export function needsDetection(event: CameraEvent): boolean {
  return event === 'motion' || event === 'person';
}

/** Activité détectée en direct par la caméra (mouvement, personne) ou détection indisponible. */
export function ActivityBadges({ camera }: { camera: CameraView }) {
  const a = camera.status.activity;
  if (!a) return null;
  if (!a.listening) {
    return a.error ? (
      <Badge tone="warning" title={a.error}>
        Détection indisponible
      </Badge>
    ) : null;
  }
  return (
    <>
      {a.motion && (
        <Badge tone="accent" aria-label="Mouvement détecté">
          <Radar className="size-3 animate-pulse" aria-hidden /> Mouvement
        </Badge>
      )}
      {a.person && (
        <Badge tone="serious" aria-label="Personne détectée">
          <PersonStanding className="size-3 animate-pulse" aria-hidden /> Personne
        </Badge>
      )}
    </>
  );
}
