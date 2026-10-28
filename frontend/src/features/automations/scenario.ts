import { cameraEventLabels } from '@/features/cameras/Detection';
import { houseModes } from '@/features/house/HouseMode';
import { kindLabel } from '@/lib/format';
import type { CameraView, Device, PhotoSource, Trigger } from '@/types/api';

export function describeTrigger(t: Trigger, devices: Device[], cameras: CameraView[] = []): string {
  const name = (id: string) => devices.find((d) => d.id === id)?.name ?? 'équipement inconnu';
  switch (t.type) {
    case 'camera': {
      const camera = t.camera_id ? `« ${cameras.find((c) => c.id === t.camera_id)?.name ?? 'caméra inconnue'} »` : 'une caméra';
      return `${cameraEventLabels[t.event]} — ${camera}`;
    }
    case 'measurement':
      return `${kindLabel(t.kind)} de « ${name(t.device_id)} » ${t.op} ${t.value}`;
    case 'schedule':
      return `Chaque ${t.days.length ? t.days.map((d) => ['lun', 'mar', 'mer', 'jeu', 'ven', 'sam', 'dim'][d - 1]).join(', ') : 'jour'} à ${t.at}`;
    case 'interval':
      return `Toutes les ${t.minutes} minutes`;
    case 'alert':
      return `Nouvelle alerte${t.kind ? ` (${t.kind})` : ''}`;
    case 'house_mode':
      return t.mode ? `Passage en mode « ${houseModes[t.mode].label} »` : 'Changement de mode de la maison';
  }
}

/** Valeur du sélecteur de photo : '' (aucune), 'trigger' ou identifiant de caméra. */
export function photoValue(photo: PhotoSource | null | undefined): string {
  if (!photo) return '';
  return photo.from === 'trigger' ? 'trigger' : photo.camera_id;
}

export function parsePhoto(value: string): PhotoSource | null {
  if (!value) return null;
  return value === 'trigger' ? { from: 'trigger' } : { from: 'camera', camera_id: value };
}
