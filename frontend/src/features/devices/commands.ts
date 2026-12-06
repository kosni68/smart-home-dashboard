import { describeClimateSettings } from '@/features/climate/climate';
import type { CommandName, CommandRecord, Device, DeviceCommand, DeviceKind } from '@/types/api';

export const commandLabels: Record<CommandName, string> = {
  open: 'Ouvrir',
  close: 'Fermer',
  stop: 'Arrêter',
  set_position: 'Positionner',
  on: 'Allumer',
  off: 'Éteindre',
  toggle: 'Basculer',
  pulse: 'Actionner',
  pedestrian: 'Ouverture piéton',
  climate: 'Réglage',
};

/** Libellé d'une commande envoyée, position cible comprise (« Positionner à 40 % »). */
export function commandText(record: Pick<CommandRecord, 'command' | 'value' | 'details'>): string {
  if (record.command === 'climate') return describeClimateSettings(record.details);
  const label = commandLabels[record.command];
  return record.command === 'set_position' && record.value !== null ? `${label} à ${Math.round(record.value)} %` : label;
}

/**
 * Commandes proposées dans les scénarios selon le type d'équipement. Portes
 * de garage et portails : ni impulsion ni ouverture piéton, dont l'effet
 * dépend de l'état de la motorisation.
 */
export const scenarioCommands: Partial<Record<DeviceKind, DeviceCommand[]>> = {
  shutter: ['open', 'close', 'stop', 'set_position'],
  switch: ['on', 'off', 'toggle'],
  garage_door: ['open', 'close', 'stop'],
  gate: ['open', 'close', 'stop'],
};

/** L'ouvrant accepte-t-il « arrêter » (commandes séparées avec payload d'arrêt) ? */
function gateCanStop(config: Record<string, unknown> | undefined): boolean {
  const payloads = config?.payloads as { stop?: string | null } | undefined;
  return config?.control === 'separate' && Boolean(payloads?.stop);
}

/** Commandes proposées pour un équipement : le positionnement exige la capacité déclarée, l'arrêt d'un ouvrant un payload d'arrêt. */
export function scenarioCommandsFor(device: (Pick<Device, 'kind' | 'capabilities'> & Partial<Pick<Device, 'config'>>) | undefined): DeviceCommand[] {
  if (!device) return [];
  const gate = device.kind === 'garage_door' || device.kind === 'gate';
  return (scenarioCommands[device.kind] ?? []).filter(
    (c) => (c !== 'set_position' || device.capabilities.position === true) && (c !== 'stop' || !gate || gateCanStop(device.config)),
  );
}
