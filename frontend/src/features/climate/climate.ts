import type { ClimateConfig, ClimateMode, ClimateSettings, ClimateState, FanSpeed } from '@/types/api';

export const climateModes: ClimateMode[] = ['heat', 'cool', 'auto', 'dry', 'fan'];

export const climateModeLabels: Record<ClimateMode, string> = {
  heat: 'Chauffage',
  cool: 'Froid',
  auto: 'Auto',
  dry: 'Déshumidification',
  fan: 'Ventilation',
};

export const fanSpeeds: FanSpeed[] = ['auto', 'quiet', '1', '2', '3', '4', '5'];

export const fanSpeedLabels: Record<FanSpeed, string> = {
  auto: 'Auto',
  quiet: 'Silencieuse',
  '1': '1',
  '2': '2',
  '3': '3',
  '4': '4',
  '5': '5',
};

/** Interrupteurs optionnels : affichés seulement si le climatiseur les rapporte. */
export const climateOptions: { key: 'swing_vertical' | 'swing_horizontal' | 'econo' | 'powerful' | 'quiet' | 'comfort' | 'streamer'; label: string; hint: string }[] = [
  { key: 'swing_vertical', label: 'Balayage vertical', hint: 'Volet de soufflage qui monte et descend' },
  { key: 'swing_horizontal', label: 'Balayage horizontal', hint: 'Ailettes qui balaient de gauche à droite' },
  { key: 'econo', label: 'Éco', hint: 'Limite la puissance consommée' },
  { key: 'powerful', label: 'Puissance', hint: 'Pleine puissance pendant 20 minutes environ' },
  { key: 'quiet', label: 'Silencieux', hint: 'Unité extérieure en mode silencieux' },
  { key: 'comfort', label: 'Confort', hint: 'Flux d’air dirigé pour éviter les courants d’air' },
  { key: 'streamer', label: 'Purification', hint: 'Purification de l’air (Flash Streamer)' },
];

export function formatTemperature(t: number): string {
  return `${t.toLocaleString('fr-FR', { minimumFractionDigits: Number.isInteger(t) ? 0 : 1, maximumFractionDigits: 1 })} °C`;
}

/** Résumé lisible des réglages demandés (« Marche, chauffage, 21,5 °C »). */
export function describeClimateSettings(s: ClimateSettings | null | undefined): string {
  if (!s) return 'Réglage';
  const parts: string[] = [];
  if (s.power !== undefined) parts.push(s.power ? 'marche' : 'arrêt');
  if (s.mode) parts.push(climateModeLabels[s.mode].toLowerCase());
  if (s.target_temperature !== undefined) parts.push(`consigne ${formatTemperature(s.target_temperature)}`);
  if (s.fan) parts.push(`ventilation ${fanSpeedLabels[s.fan].toLowerCase()}`);
  for (const o of climateOptions) {
    const v = s[o.key];
    if (v !== undefined) parts.push(`${o.label.toLowerCase()} ${v ? 'activé' : 'désactivé'}`);
  }
  if (parts.length === 0) return 'Réglage';
  const text = parts.join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** Température de la pièce : sonde de la pièce, à défaut air aspiré par l'unité. */
export function indoorTemperature(state: ClimateState | null | undefined): number | undefined {
  return state?.room_temperature ?? state?.inlet_temperature;
}

/** Libellé de l'état de fonctionnement (« Chauffage », « Arrêté », « Module hors ligne »…). */
export function climateStateLabel(state: ClimateState | null | undefined): string {
  if (!state) return 'État inconnu';
  if (state.module_online === false) return 'Module hors ligne';
  if (state.online === false) return 'Climatiseur injoignable';
  if (state.power === false) return 'Arrêté';
  if (state.power === true) {
    if (state.antifreeze) return 'Dégivrage';
    if (state.mode === 'auto' && state.heating !== undefined) return state.heating ? 'Auto (chauffe)' : 'Auto (refroidit)';
    return state.mode ? climateModeLabels[state.mode] : 'En marche';
  }
  return 'État inconnu';
}

export const emptyClimateConfig: ClimateConfig = {
  command_topic: null,
  state_topic: null,
  report_topic: null,
  availability_topic: null,
  error_topic: null,
  min_temperature: 16,
  max_temperature: 32,
  temperature_step: 0.5,
  confirmation_timeout_seconds: 30,
  min_command_interval_ms: 500,
  record_measurements: true,
};

export function normalizeClimateConfig(raw: Record<string, unknown>): ClimateConfig {
  return { ...emptyClimateConfig, ...(raw as Partial<ClimateConfig>) };
}

/** Topics d'un module Faikin d'après son nom d'hôte (comme `faikin_config` du backend). */
export function faikinTopics(hostname: string): Pick<ClimateConfig, 'command_topic' | 'state_topic' | 'report_topic' | 'availability_topic' | 'error_topic'> {
  return {
    command_topic: `command/${hostname}`,
    state_topic: `state/${hostname}/status`,
    report_topic: `Faikin/${hostname}`,
    availability_topic: `state/${hostname}`,
    error_topic: `error/${hostname}/control`,
  };
}

/** Nom d'hôte Faikin déduit du topic de commande (`command/<nom>`), s'il suit le format par défaut. */
export function faikinHostname(config: Pick<ClimateConfig, 'command_topic'>): string | null {
  const m = /^command\/([^/#+]+)$/.exec(config.command_topic ?? '');
  return m ? m[1]! : null;
}

/** Arrondit une consigne au pas du climatiseur, dans sa plage. */
export function clampTarget(t: number, view: { min_temperature: number; max_temperature: number; temperature_step: number }): number {
  const step = view.temperature_step > 0 ? view.temperature_step : 0.5;
  const rounded = Math.round(Math.round(t / step) * step * 10) / 10;
  return Math.min(view.max_temperature, Math.max(view.min_temperature, rounded));
}
