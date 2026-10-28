import type { DeviceCommand, DeviceKind } from '@/types/api';

export const commandLabels: Record<DeviceCommand, string> = {
  open: 'Ouvrir',
  close: 'Fermer',
  stop: 'Arrêter',
  set_position: 'Positionner',
  on: 'Allumer',
  off: 'Éteindre',
  toggle: 'Basculer',
};

/** Commandes proposées dans les scénarios selon le type d'équipement. */
export const scenarioCommands: Partial<Record<DeviceKind, DeviceCommand[]>> = {
  shutter: ['open', 'close', 'stop'],
  switch: ['on', 'off', 'toggle'],
};
