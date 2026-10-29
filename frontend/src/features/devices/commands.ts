import type { CommandRecord, Device, DeviceCommand, DeviceKind } from '@/types/api';

export const commandLabels: Record<DeviceCommand, string> = {
  open: 'Ouvrir',
  close: 'Fermer',
  stop: 'Arrêter',
  set_position: 'Positionner',
  on: 'Allumer',
  off: 'Éteindre',
  toggle: 'Basculer',
};

/** Libellé d'une commande envoyée, position cible comprise (« Positionner à 40 % »). */
export function commandText(record: Pick<CommandRecord, 'command' | 'value'>): string {
  const label = commandLabels[record.command];
  return record.command === 'set_position' && record.value !== null ? `${label} à ${Math.round(record.value)} %` : label;
}

/** Commandes proposées dans les scénarios selon le type d'équipement. */
export const scenarioCommands: Partial<Record<DeviceKind, DeviceCommand[]>> = {
  shutter: ['open', 'close', 'stop', 'set_position'],
  switch: ['on', 'off', 'toggle'],
};

/** Commandes proposées pour un équipement : le positionnement exige la capacité déclarée. */
export function scenarioCommandsFor(device: Pick<Device, 'kind' | 'capabilities'> | undefined): DeviceCommand[] {
  if (!device) return [];
  return (scenarioCommands[device.kind] ?? []).filter((c) => c !== 'set_position' || device.capabilities.position === true);
}
