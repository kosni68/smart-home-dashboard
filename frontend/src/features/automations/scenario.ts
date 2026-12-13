import { alertKindLabels } from '@/features/alerts/kinds';
import { cameraEventLabels, detectionLabels } from '@/features/cameras/Detection';
import { describeClimateSettings } from '@/features/climate/climate';
import { commandLabels } from '@/features/devices/commands';
import { houseModes } from '@/features/house/HouseMode';
import { formatDistance } from '@/features/location/geo';
import { formatDuration, kindLabel } from '@/lib/format';
import { taxa } from '@/lib/pollen';
import type { Action, CameraView, Condition, Device, GeoPoint, PhotoSource, SunEvent, Trigger } from '@/types/api';

/** Élément désigné par son identifiant (téléphone suivi, par exemple). */
type Named = { id: string; name: string };

const named = (items: Named[], id: string, unknown: string) => `« ${items.find((i) => i.id === id)?.name ?? unknown} »`;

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

/** Rayon et centre d'une zone : « 300 m de la maison », « 2 km du lieu choisi ». */
export function describeZoneArea(radiusMeters: number, center: GeoPoint | null | undefined): string {
  return `${formatDistance(radiusMeters)} ${center ? 'du lieu choisi' : 'de la maison'}`;
}

export function describeTrigger(t: Trigger, devices: Device[], cameras: CameraView[] = [], trackers: Named[] = []): string {
  const name = (id: string) => devices.find((d) => d.id === id)?.name ?? 'équipement inconnu';
  switch (t.type) {
    case 'zone': {
      const who = t.tracker_id ? named(trackers, t.tracker_id, 'téléphone inconnu') : 'Un téléphone';
      const area = describeZoneArea(t.radius_meters, t.center);
      return t.event === 'enter' ? `${who} arrive à moins de ${area}` : `${who} s’éloigne à plus de ${area}`;
    }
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

export const actionLabels: Record<Action['type'], string> = {
  notify: 'Notification',
  log_event: 'Journal',
  device_command: 'Commande d’équipement',
  climate_control: 'Climatisation',
  delay: 'Délai',
  record_camera: 'Enregistrement vidéo',
  set_house_mode: 'Mode de la maison',
  if: 'Si / Sinon',
};

export const weatherFieldLabels: Record<string, string> = {
  temperature: 'Température',
  apparent_temperature: 'Ressenti',
  wind_speed: 'Vent',
  wind_gusts: 'Rafales',
  precipitation: 'Précipitations',
  humidity: 'Humidité',
  ...Object.fromEntries(taxa.map((t) => [`${t.id}_pollen`, `Pollens : ${t.label.toLowerCase()}`])),
};

export function describeCondition(c: Condition, devices: Device[], cameras: CameraView[] = [], trackers: Named[] = []): string {
  switch (c.type) {
    case 'zone': {
      const area = describeZoneArea(c.radius_meters, c.center);
      if (!c.tracker_id) return `${c.inside ? 'Au moins un' : 'Aucun'} téléphone à moins de ${area}`;
      return `${named(trackers, c.tracker_id, 'téléphone inconnu')} à ${c.inside ? 'moins' : 'plus'} de ${area}`;
    }
    case 'measurement':
      return `${kindLabel(c.kind)} de ${named(devices, c.device_id, 'équipement inconnu')} ${c.op} ${c.value}`;
    case 'time_between':
      return `Entre ${c.start} et ${c.end}`;
    case 'daylight':
      return c.daylight ? 'Il fait jour' : 'Il fait nuit';
    case 'weather':
      return `${weatherFieldLabels[c.field] ?? c.field} (météo) ${c.op} ${c.value}`;
    case 'sensor_fresh':
      return `${named(devices, c.device_id, 'équipement inconnu')} à jour`;
    case 'camera_activity': {
      const what = detectionLabels[c.detection].toLowerCase();
      const camera = named(cameras, c.camera_id, 'caméra inconnue');
      return c.detected ? `${detectionLabels[c.detection]} sur ${camera} (${c.within_minutes} min)` : `Aucun(e) ${what} sur ${camera} depuis ${c.within_minutes} min`;
    }
    case 'house_mode':
      return c.modes.length ? `Mode ${c.modes.map((m) => `« ${houseModes[m].label} »`).join(' ou ')}` : 'Aucun mode choisi';
  }
}

/** Résumé d'une action, tel qu'affiché sur son nœud. */
export function describeAction(a: Action, devices: Device[], cameras: CameraView[] = [], trackers: Named[] = []): string {
  switch (a.type) {
    case 'notify':
      return `${a.message.trim() || 'Message à saisir'}${a.photo ? ' · avec photo' : ''}`;
    case 'log_event':
      return a.message.trim() || 'Message à saisir';
    case 'device_command':
      return `${commandLabels[a.command]}${a.command === 'set_position' && a.value != null ? ` à ${a.value} %` : ''} ${named(devices, a.device_id, 'équipement inconnu')}`;
    case 'climate_control':
      return `${named(devices, a.device_id, 'climatiseur inconnu')} : ${describeClimateSettings(a.settings).toLowerCase()}`;
    case 'delay':
      return `Attendre ${formatDuration(a.seconds)}`;
    case 'record_camera':
      return `${named(cameras, a.camera_id, 'caméra inconnue')}${a.seconds ? ` pendant ${formatDuration(a.seconds)}` : ''}`;
    case 'set_house_mode':
      return `Passer en mode « ${houseModes[a.mode].label} »`;
    case 'if':
      return a.conditions.length ? a.conditions.map((c) => describeCondition(c, devices, cameras, trackers)).join(' et ') : 'Aucune condition';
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
