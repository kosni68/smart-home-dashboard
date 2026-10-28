import type { Freshness, IsoDate, Reading, SensorHealth, TsSource } from '@/types/api';

const LOCALE = 'fr-FR';

export function formatNumber(value: number | null | undefined, digits = 1): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—';
  return value.toLocaleString(LOCALE, { minimumFractionDigits: digits, maximumFractionDigits: digits });
}

export function celsiusToFahrenheit(c: number): number {
  return (c * 9) / 5 + 32;
}

/** Température dans l'unité d'affichage choisie. */
export function formatTemperature(celsius: number | null | undefined, unit: 'celsius' | 'fahrenheit' = 'celsius'): string {
  if (celsius === null || celsius === undefined || !Number.isFinite(celsius)) return '—';
  return unit === 'fahrenheit' ? `${formatNumber(celsiusToFahrenheit(celsius))} °F` : `${formatNumber(celsius)} °C`;
}

/** Puissance : W sous 1 kW, kW au-delà (unité de puissance, jamais d'énergie). */
export function formatPower(watts: number | null | undefined): string {
  if (watts === null || watts === undefined || !Number.isFinite(watts)) return '—';
  return Math.abs(watts) >= 1000 ? `${formatNumber(watts / 1000, 2)} kW` : `${formatNumber(watts, 0)} W`;
}

/** Montant en euros (« 1,23 € »). */
export function formatEuro(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—';
  return value.toLocaleString(LOCALE, { style: 'currency', currency: 'EUR', minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

/** Énergie : Wh sous 1 kWh, kWh au-delà. */
export function formatEnergy(wh: number | null | undefined): string {
  if (wh === null || wh === undefined || !Number.isFinite(wh)) return '—';
  return Math.abs(wh) >= 1000 ? `${formatNumber(wh / 1000, 2)} kWh` : `${formatNumber(wh, 0)} Wh`;
}

/** Alarme de fumée en cours (état binaire : 1 = fumée détectée). */
export function isSmokeAlarm(reading: Pick<Reading, 'kind' | 'value'>): boolean {
  return reading.kind === 'smoke' && reading.value >= 0.5;
}

export function formatReading(reading: Pick<Reading, 'kind' | 'value' | 'unit'>, temperatureUnit: 'celsius' | 'fahrenheit' = 'celsius'): string {
  if (reading.kind === 'smoke') return isSmokeAlarm(reading) ? 'Fumée détectée' : 'Aucune fumée';
  if (reading.kind === 'temperature' && reading.unit === '°C') return formatTemperature(reading.value, temperatureUnit);
  if (reading.unit === 'W') return formatPower(reading.value);
  if (reading.unit === 'Wh') return formatEnergy(reading.value);
  const digits = reading.unit === '%' || reading.unit === 'lx' || reading.unit === 'ppm' ? 0 : 1;
  return `${formatNumber(reading.value, digits)}${reading.unit ? ` ${reading.unit}` : ''}`;
}

export function formatDateTime(iso: IsoDate | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '—';
  return d.toLocaleString(LOCALE, { day: '2-digit', month: '2-digit', year: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export function formatTime(iso: IsoDate | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? '—' : d.toLocaleTimeString(LOCALE, { hour: '2-digit', minute: '2-digit' });
}

export function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  if (s < 86400) {
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    return m > 0 && h < 10 ? `${h} h ${m} min` : `${h} h`;
  }
  const d = Math.floor(s / 86400);
  return `${d} jour${d > 1 ? 's' : ''}`;
}

/** « il y a 3 min », « à l'instant »... */
export function formatAgo(iso: IsoDate | null | undefined, now: number = Date.now()): string {
  if (!iso) return 'jamais';
  const t = new Date(iso).getTime();
  if (Number.isNaN(t)) return '—';
  const diff = (now - t) / 1000;
  if (diff < -60) return `dans ${formatDuration(-diff)}`;
  if (diff < 10) return "à l'instant";
  return `il y a ${formatDuration(diff)}`;
}

/** Fraîcheur recalculée côté client entre deux rafraîchissements. */
export function freshnessOf(
  ts: IsoDate | null | undefined,
  source: TsSource | undefined,
  now: number,
  staleAfter: number,
  offlineAfter: number,
): Freshness {
  if (!ts) return 'no_data';
  if (source === 'retained_undated') return 'undated';
  const age = (now - new Date(ts).getTime()) / 1000;
  if (age <= staleAfter) return 'fresh';
  if (age <= offlineAfter) return 'stale';
  return 'offline';
}

/** État de santé affiché : l'état serveur, corrigé par la fraîcheur locale. */
export function liveHealth(serverHealth: SensorHealth, freshness: Freshness): SensorHealth {
  if (serverHealth === 'disabled' || serverHealth === 'invalid') return serverHealth;
  switch (freshness) {
    case 'fresh':
      return 'ok';
    case 'stale':
    case 'undated':
      return 'stale';
    case 'offline':
      return 'offline';
    case 'no_data':
      return 'no_data';
  }
}

export const healthLabels: Record<SensorHealth, string> = {
  ok: 'À jour',
  stale: 'Données anciennes',
  offline: 'Hors ligne (présumé)',
  no_data: 'Aucune donnée reçue',
  invalid: 'Messages invalides',
  disabled: 'Désactivé',
};

export const kindLabels: Record<string, string> = {
  temperature: 'Température',
  humidity: 'Humidité',
  battery: 'Batterie',
  pressure: 'Pression',
  illuminance: 'Luminosité',
  co2: 'CO₂',
  voltage: 'Tension',
  current: 'Courant',
  position: 'Position',
  smoke: 'Fumée',
  power: 'Puissance',
  energy: 'Énergie',
  pv_power: 'Puissance PV',
  consumption_power: 'Puissance consommée',
  grid_import_power: 'Puissance importée',
  grid_export_power: 'Puissance injectée',
  pv_energy: 'Production cumulée',
  consumption_energy: 'Consommation cumulée',
  grid_import_energy: 'Import cumulé',
  grid_export_energy: 'Injection cumulée',
};

export function kindLabel(kind: string): string {
  return kindLabels[kind] ?? kind;
}
