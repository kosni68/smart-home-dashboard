import { alertKindLabels } from '@/features/alerts/kinds';
import { cameraEventLabels } from '@/features/cameras/Detection';
import { houseModes } from '@/features/house/HouseMode';
import { kindLabel } from '@/lib/format';
import type { CameraView, Device, PhotoSource, SunEvent, Trigger } from '@/types/api';

const dayNames = ['lun', 'mar', 'mer', 'jeu', 'ven', 'sam', 'dim'];

export const sunEventLabels: Record<SunEvent, string> = {
  sunrise: 'lever du soleil',
  sunset: 'coucher du soleil',
};

/** Décalage lisible : « 45 min », « 1 h 30 », « 2 h ». */
export function formatOffset(minutes: number): string {
  const m = Math.abs(minutes);
  if (m < 60) return `${m} min`;
  const rest = m % 60;
  return `${Math.floor(m / 60)} h${rest ? ` ${String(rest).padStart(2, '0')}` : ''}`;
}

export function describeSun(event: SunEvent, offsetMinutes: number): string {
  if (offsetMinutes === 0) return `Au ${sunEventLabels[event]}`;
  return `${formatOffset(offsetMinutes)} ${offsetMinutes < 0 ? 'avant' : 'après'} le ${sunEventLabels[event]}`;
}

/** Heure « HH:MM » décalée, avec le changement de jour éventuel (−1 : la veille, 1 : le lendemain). */
export function shiftTime(hhmm: string, minutes: number): { time: string; dayShift: number } {
  const [h, m] = hhmm.split(':').map(Number);
  const total = (h ?? 0) * 60 + (m ?? 0) + minutes;
  const inDay = ((total % 1440) + 1440) % 1440;
  const pad = (n: number) => String(n).padStart(2, '0');
  return { time: `${pad(Math.floor(inDay / 60))}:${pad(inDay % 60)}`, dayShift: Math.floor(total / 1440) };
}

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
      return `Chaque ${t.days.length ? t.days.map((d) => dayNames[d - 1]).join(', ') : 'jour'} à ${t.at}`;
    case 'interval':
      return `Toutes les ${t.minutes} minutes`;
    case 'sun':
      return `${describeSun(t.event, t.offset_minutes)}${t.days.length ? ` (${t.days.map((d) => dayNames[d - 1]).join(', ')})` : ''}`;
    case 'alert':
      return `Nouvelle alerte${t.kind ? ` « ${alertKindLabels[t.kind]} »` : ''}`;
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
