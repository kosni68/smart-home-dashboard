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

/** Événements exigeant une détection : ONVIF, ou analyse de l'image pour le mouvement. */
export function needsDetection(event: CameraEvent): boolean {
  return event === 'motion' || event === 'person';
}

/** La caméra signale-t-elle cet événement ? Les personnes exigent ONVIF. */
export function cameraDetects(camera: CameraView, event: CameraEvent): boolean {
  if (!needsDetection(event)) return true;
  return camera.onvif_enabled || (event === 'motion' && camera.motion_detection);
}

/** Photo instantanée disponible : ONVIF ou dernière image analysée. */
export function cameraHasPhoto(camera: CameraView): boolean {
  return camera.onvif_enabled || camera.motion_detection;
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
