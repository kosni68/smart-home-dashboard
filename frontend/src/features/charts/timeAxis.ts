/** Fenêtre temporelle [début, fin] en millisecondes. */
export type TimeWindow = readonly [number, number];

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** Fenêtre la plus étroite atteignable par zoom. */
export const MIN_SPAN = 30 * MINUTE;

/** Même découpage que le serveur (`choose_bucket_seconds`) : résolution obtenue pour une durée. */
export function bucketSecondsFor(spanMs: number): number {
  const hours = Math.floor(spanMs / HOUR);
  if (hours <= 36) return 300;
  if (hours <= 8 * 24) return 1800;
  if (hours <= 32 * 24) return 7200;
  if (hours <= 400 * 24) return 86_400;
  return 7 * 86_400;
}

export function formatBucket(seconds: number): string {
  if (seconds >= 86_400) return `${Math.round(seconds / 86_400)} j`;
  if (seconds >= 3600) return `${Math.round(seconds / 3600)} h`;
  return `${Math.round(seconds / 60)} min`;
}

function shiftInto(start: number, span: number, extent: TimeWindow): TimeWindow {
  const s = Math.min(Math.max(start, extent[0]), extent[1] - span);
  return [s, s + span];
}

const spanWithin = (span: number, extent: TimeWindow, minSpan: number) => Math.min(extent[1] - extent[0], Math.max(minSpan, span));

/** Zoom d'un facteur (< 1 : avant, > 1 : arrière) en gardant `anchor` au même endroit de l'écran. */
export function zoomWindow(view: TimeWindow, factor: number, anchor: number, extent: TimeWindow, minSpan = MIN_SPAN): TimeWindow {
  const span = spanWithin((view[1] - view[0]) * factor, extent, minSpan);
  const ratio = (anchor - view[0]) / (view[1] - view[0] || 1);
  return shiftInto(anchor - ratio * span, span, extent);
}

/** Déplacement de `delta` ms, sans sortir de l'étendue. */
export function panWindow(view: TimeWindow, delta: number, extent: TimeWindow): TimeWindow {
  return shiftInto(view[0] + delta, Math.min(view[1] - view[0], extent[1] - extent[0]), extent);
}

/** Fenêtre [a, b] (dans un ordre quelconque) ramenée dans l'étendue, élargie au minimum autour de son centre. */
export function fitWindow(a: number, b: number, extent: TimeWindow, minSpan = MIN_SPAN): TimeWindow {
  const lo = Math.min(a, b);
  const hi = Math.max(a, b);
  const span = spanWithin(hi - lo, extent, minSpan);
  return shiftInto((lo + hi) / 2 - span / 2, span, extent);
}

/** La fenêtre montre toute l'étendue (à la seconde près) : il n'y a pas de zoom. */
export const coversExtent = (view: TimeWindow, extent: TimeWindow) => view[0] <= extent[0] + 1000 && view[1] >= extent[1] - 1000;

/**
 * Fenêtre à recharger dans une résolution plus fine quand le zoom le permet (`null` sinon) :
 * la vue, élargie d'une marge pour qu'un petit déplacement reste couvert, et calée sur une
 * grille pour qu'il réutilise la même requête. La marge la plus large qui garde une
 * résolution plus fine que l'actuelle est retenue.
 */
export function detailWindow(view: TimeWindow | null, extent: TimeWindow, currentBucketSeconds: number): TimeWindow | null {
  if (!view) return null;
  const span = view[1] - view[0];
  for (const margin of [0.5, 0.25, 0]) {
    const grid = bucketSecondsFor(span * (1 + 2 * margin)) * 1000 * 12;
    const from = Math.max(extent[0], Math.floor((view[0] - span * margin) / grid) * grid);
    const to = Math.min(extent[1], Math.ceil((view[1] + span * margin) / grid) * grid);
    if (bucketSecondsFor(to - from) < currentBucketSeconds) return [from, to];
  }
  return null;
}

type TickUnit = 'minute' | 'hour' | 'day' | 'week' | 'month';

export interface TickStep {
  unit: TickUnit;
  n: number;
}

const TICK_STEPS: (TickStep & { ms: number })[] = [
  ...[5, 10, 15, 30].map((n) => ({ unit: 'minute' as const, n, ms: n * MINUTE })),
  ...[1, 2, 3, 6, 12].map((n) => ({ unit: 'hour' as const, n, ms: n * HOUR })),
  { unit: 'day', n: 1, ms: DAY },
  { unit: 'week', n: 1, ms: 7 * DAY },
  ...[1, 2, 3, 6, 12].map((n) => ({ unit: 'month' as const, n, ms: n * 30 * DAY })),
];

const MAX_X_TICKS = 8;

/**
 * Graduations alignées sur l'heure locale, au pas le plus fin qui en donne au plus huit :
 * toutes les 3 h sur 24 h, chaque minuit sur 7 jours, chaque lundi sur 30 jours…
 */
export function timeTicks(from: number, to: number): { ticks: number[]; step: TickStep } {
  const step = TICK_STEPS.find((s) => (to - from) / s.ms <= MAX_X_TICKS) ?? TICK_STEPS[TICK_STEPS.length - 1]!;
  const d = new Date(from);
  d.setSeconds(0, 0);
  if (step.unit !== 'minute') d.setMinutes(0);
  if (step.unit !== 'minute' && step.unit !== 'hour') d.setHours(0);
  if (step.unit === 'month') d.setDate(1);
  const aligned = () => {
    switch (step.unit) {
      case 'minute':
        return d.getMinutes() % step.n === 0;
      case 'hour':
        return d.getHours() % step.n === 0;
      case 'day':
        return true;
      case 'week':
        return d.getDay() === 1;
      case 'month':
        return d.getMonth() % step.n === 0;
    }
  };
  const ticks: number[] = [];
  for (let guard = 0; d.getTime() <= to && guard < 2000; guard++) {
    if (d.getTime() >= from && aligned()) ticks.push(d.getTime());
    if (step.unit === 'minute') d.setMinutes(d.getMinutes() + 1);
    else if (step.unit === 'hour') d.setHours(d.getHours() + 1);
    else if (step.unit === 'month') d.setMonth(d.getMonth() + 1);
    else d.setDate(d.getDate() + 1);
  }
  return { ticks, step: { unit: step.unit, n: step.n } };
}

export const isMidnight = (ts: number) => {
  const d = new Date(ts);
  return d.getHours() === 0 && d.getMinutes() === 0;
};

export function formatTick(ts: number, step: TickStep): string {
  const d = new Date(ts);
  if (step.unit === 'minute' || step.unit === 'hour') {
    return isMidnight(ts) ? d.toLocaleDateString('fr-FR', { weekday: 'short', day: 'numeric' }) : d.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });
  }
  if (step.unit === 'day') return d.toLocaleDateString('fr-FR', { weekday: 'short', day: 'numeric' });
  if (step.unit === 'week') return d.toLocaleDateString('fr-FR', { day: '2-digit', month: '2-digit' });
  return d.toLocaleDateString('fr-FR', { month: 'short', year: 'numeric' });
}

/** « mar. 27 oct., 14:05 → 18:40 » (la date n'est pas répétée le même jour). */
export function formatWindow([a, b]: TimeWindow): string {
  const opts: Intl.DateTimeFormatOptions = { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' };
  const start = new Date(a);
  const end = new Date(b);
  const sameDay = start.toDateString() === end.toDateString();
  return `${start.toLocaleString('fr-FR', opts)} → ${sameDay ? end.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' }) : end.toLocaleString('fr-FR', opts)}`;
}
