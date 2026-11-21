import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { CalendarRange, ChartArea, ChevronLeft, ChevronRight, LineChart as LineIcon, RotateCcw, Table2, ZoomIn, ZoomOut } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Area, CartesianGrid, ComposedChart, Line, ReferenceArea, ReferenceDot, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis, type CurveProps } from 'recharts';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, Skeleton } from '@/components/states';
import { Button } from '@/components/ui/button';
import { readPref, writePref } from '@/features/personalization/devicePrefs';
import { cn } from '@/lib/cn';
import { celsiusToFahrenheit, formatNumber, kindLabel } from '@/lib/format';
import { useFirstReveal } from '@/lib/motion';
import type { HistoryResponse } from '@/types/api';
import {
  coversExtent,
  detailWindow,
  fitWindow,
  formatBucket,
  formatTick,
  formatWindow,
  isMidnight,
  MIN_SPAN,
  panWindow,
  timeTicks,
  zoomWindow,
  type TimeWindow,
} from '../charts/timeAxis';
import { colorForIndex, useChartTheme } from '../charts/useChartTheme';
import { useDebouncedValue, useZoomGestures } from '../charts/useZoomGestures';
import { HistoryNavigator } from './HistoryNavigator';

export interface ChartSeries {
  id: string;
  label: string;
  /** Rang de l'entité dans la liste complète des capteurs (couleur stable). */
  colorIndex: number;
}

export type HistoryPreset = '24h' | '7d' | '30d' | '365d';

/** Période prédéfinie (jusqu'à maintenant) ou plage libre, en millisecondes. */
export type HistoryRange = HistoryPreset | { from: number; to: number };

export const rangeKey = (range: HistoryRange) => (typeof range === 'string' ? range : `${range.from}_${range.to}`);

/** Plage de confort, dans l'unité de stockage de la mesure (°C pour les températures). */
export interface ComfortBand {
  min: number;
  max: number;
}

/**
 * Une ligne par horodatage : moyenne sous l'identifiant de la série, et
 * `<id>__min`, `<id>__max`, `<id>__range` ([min, max], bande du graphique).
 * `<id>__est` marque une valeur interpolée entre deux mesures. Pendant un silence du capteur,
 * la moyenne vaut `null` et `<id>__gap` porte le trait en pointillés qui relie ses deux bords.
 */
type Row = { ts: number } & Record<string, number | [number, number] | null>;

interface TooltipLikeProps {
  active?: boolean;
  label?: unknown;
  payload?: ReadonlyArray<{ dataKey?: unknown; value?: unknown; color?: string; payload?: Row }>;
}

const round2 = (v: number) => Math.round(v * 100) / 100;
const identity = (v: number) => v;

/** Écart (en intervalles) au-delà duquel deux mesures consécutives encadrent un silence. */
const GAP_BUCKETS = 3;

/** Écart maximal entre deux mesures reliées d'un trait plein : au-delà, le capteur est considéré muet. */
export function gapThreshold(times: number[], bucketMs: number): number {
  const steps = times
    .slice(1)
    .map((t, i) => t - times[i]!)
    .sort((a, b) => a - b);
  const median = steps.length > 0 ? steps[Math.floor((steps.length - 1) / 2)]! : bucketMs;
  return Math.max(GAP_BUCKETS * bucketMs, 2.5 * median);
}

/**
 * Valeur prêtée à un capteur entre deux de ses mesures : interpolée, ou maintenue
 * (tracé en paliers, où une valeur intermédiaire dessinerait une fausse marche).
 */
export type Estimate = 'interpolate' | 'hold';

export function mergeSeries(
  history: HistoryResponse | undefined,
  series: ChartSeries[],
  convert: (v: number) => number = identity,
  estimate: Estimate = 'interpolate',
): Row[] {
  if (!history) return [];
  const bucketMs = history.bucket_seconds * 1000;
  const byTs = new Map<number, Row>();
  const rowAt = (ts: number) => {
    let row = byTs.get(ts);
    if (!row) {
      row = { ts } as Row;
      byTs.set(ts, row);
    }
    return row;
  };
  const tracks = history.series
    .filter((s) => series.some((x) => x.id === s.device_id))
    .map((s) => {
      const points = s.points
        .map((p) => ({ ts: new Date(p.ts).getTime(), avg: round2(convert(p.avg)), min: round2(convert(p.min)), max: round2(convert(p.max)) }))
        .sort((a, b) => a.ts - b.ts);
      return { id: s.device_id, points, gap: gapThreshold(points.map((p) => p.ts), bucketMs) };
    });

  for (const { id, points, gap } of tracks) {
    points.forEach((p, i) => {
      const row = rowAt(p.ts);
      row[id] = p.avg;
      row[`${id}__min`] = p.min;
      row[`${id}__max`] = p.max;
      row[`${id}__range`] = [p.min, p.max];
      // Sans ligne dans le silence, la courbe pleine le traverserait au lieu des pointillés.
      const next = points[i + 1];
      if (next && next.ts - p.ts > gap) rowAt(p.ts + bucketMs);
    });
  }

  const rows = [...byTs.values()].sort((a, b) => a.ts - b.ts);
  // Capteurs à cadences différentes : sans valeur intermédiaire, chaque courbe serait hachée
  // par les horodatages des autres. Un vrai silence du capteur est marqué (null), puis relié.
  for (const { id, points, gap } of tracks) {
    let j = 0;
    for (const row of rows) {
      if (row[id] !== undefined) continue;
      while (j + 1 < points.length && points[j + 1]!.ts <= row.ts) j++;
      const a = points[j];
      const b = points[j + 1];
      if (!a || !b || a.ts > row.ts) continue;
      if (b.ts - a.ts > gap) {
        row[id] = null;
        continue;
      }
      const t = estimate === 'hold' ? 0 : (row.ts - a.ts) / (b.ts - a.ts);
      const lerp = (x: number, y: number) => round2(x + (y - x) * t);
      row[id] = lerp(a.avg, b.avg);
      row[`${id}__range`] = [lerp(a.min, b.min), lerp(a.max, b.max)];
      row[`${id}__est`] = 1;
    }
  }
  return bridgeSilences(rows, tracks.map((t) => t.id), estimate);
}

/**
 * Supprime les trous entre deux valeurs d'une même série. Un silence du capteur (ligne à `null`)
 * est relié en pointillés par `<id>__gap`, de la dernière mesure avant lui à la première après.
 * Un vide sans silence, au raccord de l'aperçu et du détail rechargé au zoom, est comblé dans
 * la courbe elle-même. Les lignes modifiées sont copiées : celles reçues restent intactes.
 */
export function bridgeSilences(rows: Row[], ids: string[], estimate: Estimate = 'interpolate'): Row[] {
  const out = rows.slice();
  const copied = new Set<number>();
  const edit = (i: number) => {
    if (!copied.has(i)) {
      out[i] = { ...out[i]! };
      copied.add(i);
    }
    return out[i]!;
  };
  for (const id of ids) {
    let prev = -1;
    for (let i = 0; i < out.length; i++) {
      if (typeof out[i]![id] !== 'number') continue;
      if (prev >= 0 && i - prev > 1) {
        const a = out[prev]!;
        const b = out[i]!;
        const from = a[id] as number;
        const to = b[id] as number;
        const silent = out.slice(prev + 1, i).some((r) => r[id] === null);
        const at = (ts: number) => (estimate === 'hold' ? 0 : (ts - a.ts) / (b.ts - a.ts));
        const lerp = (x: number, y: number, t: number) => round2(x + (y - x) * t);
        const spanA = a[`${id}__range`];
        const spanB = b[`${id}__range`];
        if (silent) {
          edit(prev)[`${id}__gap`] = from;
          edit(i)[`${id}__gap`] = to;
        }
        for (let k = prev + 1; k < i; k++) {
          const row = edit(k);
          const t = at(row.ts);
          if (silent) {
            row[id] = null;
            // Non arrondi : des points arrondis ne seraient plus alignés et la courbe lissée ondulerait.
            row[`${id}__gap`] = from + (to - from) * t;
            continue;
          }
          row[id] = lerp(from, to, t);
          if (Array.isArray(spanA) && Array.isArray(spanB)) row[`${id}__range`] = [lerp(spanA[0], spanB[0], t), lerp(spanA[1], spanB[1], t)];
          row[`${id}__est`] = 1;
        }
      }
      prev = i;
    }
  }
  return out;
}

const numberAt = (row: Row | undefined, key: string): number | undefined => {
  const v = row?.[key];
  return typeof v === 'number' ? v : undefined;
};

/** Moyenne réellement mesurée (ni interpolée, ni coupure). */
const measuredAt = (row: Row, id: string): number | undefined => (row[`${id}__est`] === 1 ? undefined : numberAt(row, id));

export interface PeriodStats {
  last: number;
  lastTs: number;
  min: number;
  max: number;
}

export function periodStats(rows: Row[], id: string): PeriodStats | null {
  let stats: PeriodStats | null = null;
  for (const row of rows) {
    const avg = measuredAt(row, id);
    if (avg === undefined) continue;
    const min = numberAt(row, `${id}__min`) ?? avg;
    const max = numberAt(row, `${id}__max`) ?? avg;
    stats = stats
      ? { last: avg, lastTs: row.ts, min: Math.min(stats.min, min), max: Math.max(stats.max, max) }
      : { last: avg, lastTs: row.ts, min, max };
  }
  return stats;
}

export interface YScale {
  domain: [number, number];
  ticks: number[];
  digits: number;
  /** La plage de confort est assez proche des données pour être tracée. */
  band: boolean;
}

const MAX_Y_TICKS = 6;

/** Plus petit pas rond (1, 2, 5 × 10ⁿ) qui couvre [lo, hi] en au plus six graduations. */
function niceStep(lo: number, hi: number): number {
  const base = 10 ** Math.floor(Math.log10((hi - lo) / MAX_Y_TICKS));
  const steps = [1, 2, 5, 10, 20, 50].map((k) => k * base);
  return steps.find((step) => Math.ceil(hi / step) - Math.floor(lo / step) + 1 <= MAX_Y_TICKS) ?? steps[steps.length - 1]!;
}

const decimalsOf = (step: number) => (String(Number(step.toFixed(6))).split('.')[1] ?? '').length;

/**
 * Axe vertical à graduations rondes et décimales adaptées à l'amplitude (pas de « 20, 20, 21 »).
 * La plage de confort n'élargit l'axe que si elle est proche des mesures : un capteur extérieur
 * à 5 °C n'écrase pas sa courbe pour montrer une plage à 19–24 °C.
 */
export function yScale(values: number[], band?: ComfortBand): YScale | null {
  if (values.length === 0) return null;
  let lo = values.reduce((a, b) => Math.min(a, b));
  let hi = values.reduce((a, b) => Math.max(a, b));
  const reach = Math.max(hi - lo, 3);
  const near = band !== undefined && band.min <= hi + reach && band.max >= lo - reach;
  if (near) {
    lo = Math.min(lo, band.min);
    hi = Math.max(hi, band.max);
  }
  // Amplitude minimale d'une unité : une mesure stable ne doit pas grossir le bruit du capteur.
  if (hi - lo < 1) {
    const mid = (lo + hi) / 2;
    lo = mid - 0.5;
    hi = mid + 0.5;
  }
  const span = hi - lo;
  const padded = [lo - span * 0.04, hi + span * 0.04] as const;
  const step = niceStep(...padded);
  const digits = decimalsOf(step);
  const start = Math.floor(padded[0] / step);
  const end = Math.ceil(padded[1] / step);
  const ticks = Array.from({ length: end - start + 1 }, (_, i) => Number(((start + i) * step).toFixed(digits)));
  return { domain: [ticks[0]!, ticks[ticks.length - 1]!], ticks, digits, band: near };
}

/** Lignes de la vue, plus un voisin de chaque côté pour que les courbes touchent les bords. */
function sliceWindow(rows: Row[], [a, b]: TimeWindow): Row[] {
  const first = rows.findIndex((r) => r.ts >= a);
  const after = rows.findIndex((r) => r.ts > b);
  const start = first < 0 ? rows.length : first;
  const end = after < 0 ? rows.length : after;
  return rows.slice(Math.max(0, start - 1), Math.min(rows.length, end + 1));
}

/** Remplace les lignes de la zone `[from, to)` par celles, plus fines, du rechargement détaillé. */
function spliceRows(base: Row[], detail: Row[], [from, to]: TimeWindow): Row[] {
  return [...base.filter((r) => r.ts < from), ...detail, ...base.filter((r) => r.ts >= to)];
}

const PLOT_MARGIN = { top: 8, right: 12, bottom: 0, left: 0 };

type CurveType = NonNullable<CurveProps['type']>;

export type CurveShape = 'smooth' | 'linear' | 'step' | 'trend' | 'points';

/** Formes de tracé proposées ; `curve` sert aussi à la bande min–max, `note` complète la légende. */
export const CURVE_SHAPES: { value: CurveShape; label: string; title: string; curve: CurveType; note?: string }[] = [
  { value: 'smooth', label: 'Lissée', title: 'Courbe douce passant par chaque mesure', curve: 'monotone' },
  { value: 'linear', label: 'Segments', title: 'Segments droits entre les mesures', curve: 'linear' },
  { value: 'step', label: 'Paliers', title: 'Chaque valeur maintenue jusqu’à la mesure suivante', curve: 'stepAfter', note: 'palier : valeur maintenue jusqu’à la mesure suivante' },
  {
    value: 'trend',
    label: 'Tendance',
    title: 'Lissage fort qui atténue le bruit, sans passer exactement par chaque mesure',
    curve: 'basis',
    note: 'tendance lissée, qui ne passe pas exactement par chaque mesure',
  },
  { value: 'points', label: 'Points', title: 'Mesures seules, sans les relier', curve: 'linear', note: 'un point par intervalle mesuré' },
];

const CURVE_KEY = 'shd-history-curve';

function readCurve(): CurveShape {
  const value = readPref(CURVE_KEY);
  return CURVE_SHAPES.find((c) => c.value === value)?.value ?? 'smooth';
}

/** Pictogramme de chaque forme, tracé sur les quatre mêmes mesures. */
function CurveIcon({ shape }: { shape: CurveShape }) {
  const samples = [
    [2, 12],
    [6, 5],
    [10, 9.5],
    [14, 4],
  ] as const;
  return (
    <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="miter" aria-hidden>
      {shape === 'smooth' && <path d="M2 12C3.5 12 4 5 6 5S8 9.5 10 9.5 12 4 14 4" />}
      {shape === 'linear' && <polyline points={samples.map((p) => p.join(',')).join(' ')} />}
      {shape === 'step' && <path d="M2 12H6V5H10V9.5H14V4" />}
      {shape === 'trend' && <path d="M2 11.5C6 11 8.5 6 14 5" />}
      {(shape === 'linear' || shape === 'trend' || shape === 'points') &&
        samples.map(([x, y]) => (
          <circle key={x} cx={x} cy={y} r={shape === 'points' ? 1.6 : 1.1} fill="currentColor" stroke="none" opacity={shape === 'trend' ? 0.5 : 1} />
        ))}
    </svg>
  );
}

interface HistoryChartProps {
  kind: string;
  range: HistoryRange;
  series: ChartSeries[];
  temperatureUnit?: 'celsius' | 'fahrenheit';
  comfort?: ComfortBand;
  /** Fait de la vue zoomée la plage de la page (lien « Définir comme plage »). */
  onRangeChange?: (range: { from: number; to: number }) => void;
}

export function HistoryChart({ kind, range, series, temperatureUnit = 'celsius', comfort, onRangeChange }: HistoryChartProps) {
  const theme = useChartTheme();
  const [showTable, setShowTable] = useState(false);
  // Bande min–max : lisible pour une seule série, sur demande au-delà.
  const [rangeChoice, setRangeChoice] = useState<boolean | null>(null);
  const [hidden, setHidden] = useState<ReadonlySet<string>>(() => new Set());
  const [focused, setFocused] = useState<string | null>(null);
  const [curve, setCurve] = useState<CurveShape>(readCurve);
  // Le zoom appartient à une mesure et une plage : en changer revient à la vue complète.
  const context = `${kind}|${rangeKey(range)}`;
  const [zoom, setZoom] = useState<{ context: string; view: TimeWindow } | null>(null);
  const ids = series.map((s) => s.id);
  const query = useQuery({
    queryKey: keys.history(kind, rangeKey(range), ids.join(',')),
    queryFn: () => api.history(kind, range, ids),
    enabled: ids.length > 0,
    staleTime: 30_000,
    refetchInterval: 120_000,
    // Changer de période ou de pièce garde le tracé précédent (estompé) au lieu d'un squelette.
    placeholderData: keepPreviousData,
  });
  const extentFrom = query.data ? new Date(query.data.from).getTime() : null;
  const extentTo = query.data ? new Date(query.data.to).getTime() : null;
  const extent = useMemo<TimeWindow | null>(() => (extentFrom !== null && extentTo !== null ? [extentFrom, extentTo] : null), [extentFrom, extentTo]);
  // Une période glissante avance à chaque actualisation : la vue zoomée y est ramenée.
  const view = useMemo<TimeWindow | null>(() => {
    if (!extent || zoom?.context !== context) return null;
    const fitted = fitWindow(zoom.view[0], zoom.view[1], extent);
    return coversExtent(fitted, extent) ? null : fitted;
  }, [zoom, context, extent]);
  const setView = (next: TimeWindow | null) => setZoom(next ? { context, view: next } : null);

  // Zoom sur une longue période : la zone affichée est rechargée dans une résolution plus fine.
  const wanted = extent && query.data ? detailWindow(view, extent, query.data.bucket_seconds) : null;
  const detailKey = useDebouncedValue(wanted ? `${wanted[0]}_${wanted[1]}` : '', 300);
  const [detailFrom = 0, detailTo = 0] = detailKey ? detailKey.split('_').map(Number) : [];
  const detail = useQuery({
    queryKey: keys.history(kind, detailKey, ids.join(',')),
    queryFn: () => api.history(kind, { from: detailFrom, to: detailTo }, ids),
    enabled: detailKey !== '' && wanted !== null && ids.length > 0,
    staleTime: 60_000,
    placeholderData: keepPreviousData,
  });
  // Les données de remplacement peuvent encore venir d'une autre mesure ou d'autres capteurs.
  const detailData =
    wanted &&
    query.data &&
    detail.data &&
    detail.data.kind === kind &&
    detail.data.bucket_seconds < query.data.bucket_seconds &&
    ids.every((id) => detail.data.series.some((s) => s.device_id === id))
      ? detail.data
      : undefined;

  const storedUnit = query.data?.series.find((s) => s.unit)?.unit ?? '';
  const fahrenheit = kind === 'temperature' && storedUnit === '°C' && temperatureUnit === 'fahrenheit';
  const convert = fahrenheit ? celsiusToFahrenheit : identity;
  const unit = fahrenheit ? '°F' : storedUnit;
  const estimate: Estimate = curve === 'step' ? 'hold' : 'interpolate';
  const overviewRows = useMemo(
    () => mergeSeries(query.data, series, fahrenheit ? celsiusToFahrenheit : identity, estimate),
    [query.data, series, fahrenheit, estimate],
  );
  const rows = useMemo(() => {
    if (!detailData) return overviewRows;
    const fine = mergeSeries(detailData, series, fahrenheit ? celsiusToFahrenheit : identity, estimate);
    const spliced = spliceRows(overviewRows, fine, [new Date(detailData.from).getTime(), new Date(detailData.to).getTime()]);
    // Le détail ignore les mesures hors de sa zone : sans nouvelle passe, ses bords feraient des trous.
    return bridgeSilences(spliced, series.map((s) => s.id), estimate);
  }, [overviewRows, detailData, series, fahrenheit, estimate]);

  const visible = series.filter((s) => !hidden.has(s.id));
  const highlight = focused && !hidden.has(focused) ? focused : null;
  const showRange = rangeChoice ?? visible.length === 1;
  const domain: TimeWindow | null = view ?? extent;
  const shown = view ? sliceWindow(rows, view) : rows;
  // Courbes tracées de gauche à droite au premier affichage seulement (ni zoom ni rechargement).
  const reveal = useFirstReveal(rows.length > 0);
  const inView = domain ? shown.filter((r) => r.ts >= domain[0] && r.ts <= domain[1]) : shown;
  const band = comfort ? { min: round2(convert(comfort.min)), max: round2(convert(comfort.max)) } : undefined;
  const values: number[] = [];
  for (const row of inView) {
    for (const s of visible) {
      const span = row[`${s.id}__range`];
      if (showRange && Array.isArray(span)) values.push(span[0], span[1]);
      else if (typeof row[s.id] === 'number') values.push(row[s.id] as number);
    }
  }
  const scale = yScale(values, band);
  const stats = new Map(series.map((s) => [s.id, periodStats(inView, s.id)]));
  const xAxis = domain ? timeTicks(domain[0], domain[1]) : null;
  const formatValue = (v: number) => `${formatNumber(v)}${unit ? ` ${unit}` : ''}`;
  const tickUnit = unit === '°C' || unit === '°F' || unit === '%' ? ` ${unit}` : '';
  const yWidth = scale ? Math.max(36, Math.max(...scale.ticks.map((t) => (formatNumber(t, scale.digits) + tickUnit).length)) * 7 + 10) : 44;
  const inset = { left: showTable ? 0 : yWidth + PLOT_MARGIN.left, right: showTable ? 0 : PLOT_MARGIN.right };
  const gestures = useZoomGestures({ view: domain ?? [0, 1], extent: extent ?? [0, 1], inset, onChange: setView });
  const navigatorSeries = useMemo(
    () => series.filter((s) => !hidden.has(s.id)).map((s) => ({ id: s.id, color: colorForIndex(theme, s.colorIndex) })),
    [series, hidden, theme],
  );

  if (series.length === 0) return <EmptyState title="Aucun capteur sélectionné" />;
  if (query.isLoading || (query.isPlaceholderData && rows.length === 0)) return <Skeleton className="h-72 w-full" />;
  if (query.isError) return <ErrorState error={query.error} onRetry={() => void query.refetch()} />;
  if (rows.length === 0 || !extent || !domain || !query.data) {
    return (
      <EmptyState
        title={`Aucune donnée « ${kindLabel(kind)} » sur cette période`}
        description="Les mesures apparaîtront dès que les capteurs auront émis des messages valides."
      />
    );
  }

  const toggle = (id: string) => {
    if (!hidden.has(id) && visible.length === 1) return; // toujours au moins une courbe
    setHidden((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  };

  const span = domain[1] - domain[0];
  const zoomBy = (factor: number) => {
    const next = zoomWindow(domain, factor, (domain[0] + domain[1]) / 2, extent);
    setView(coversExtent(next, extent) ? null : next);
  };
  const panBy = (fraction: number) => setView(panWindow(domain, span * fraction, extent));
  const changeCurve = (value: CurveShape) => {
    setCurve(value);
    writePref(CURVE_KEY, value);
  };

  const CustomTooltip = ({ active, label, payload }: TooltipLikeProps) => {
    if (!active || !payload?.length) return null;
    // Une série peut figurer deux fois (courbe et pointillés d'un silence) : une seule ligne par capteur.
    const seen = new Set<string>();
    const items = payload
      .flatMap((p) => {
        const id = String(p.dataKey).replace(/__gap$/, '');
        if (seen.has(id) || !series.some((x) => x.id === id)) return [];
        const own = numberAt(p.payload, id);
        const value = own ?? (typeof p.value === 'number' ? p.value : undefined);
        if (value === undefined) return [];
        seen.add(id);
        return [{ ...p, value, dataKey: id, silent: own === undefined }];
      })
      .sort((a, b) => Number(b.value) - Number(a.value));
    if (items.length === 0) return null;
    return (
      <div className="rounded-lg border border-line bg-surface px-3 py-2 text-xs shadow-md">
        <p className="mb-1 font-medium text-ink">
          {new Date(Number(label)).toLocaleString('fr-FR', { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })}
        </p>
        {items.map((p) => {
          const s = series.find((x) => x.id === p.dataKey)!;
          const estimated = p.silent || p.payload?.[`${s.id}__est`] === 1;
          const min = numberAt(p.payload, `${s.id}__min`);
          const max = numberAt(p.payload, `${s.id}__max`);
          return (
            <p key={s.id} className="flex items-center gap-2 text-ink-2">
              <span className="inline-block h-0.5 w-3 rounded" style={{ background: p.color }} aria-hidden />
              <span>{s.label}</span>
              <span
                className="ml-auto pl-3 font-medium text-ink tabular"
                title={p.silent ? 'Aucune mesure reçue : estimée entre la mesure précédente et la suivante' : estimated ? 'Estimée entre deux mesures' : undefined}
              >
                {estimated ? '≈ ' : ''}
                {formatValue(Number(p.value))}
              </span>
              {showRange && !estimated && min !== undefined && max !== undefined && min !== max && (
                <span className="text-muted tabular">
                  ({formatNumber(min)} – {formatNumber(max)})
                </span>
              )}
            </p>
          );
        })}
      </div>
    );
  };

  const single = series.length === 1 ? stats.get(series[0]!.id) : null;
  const source = detailData ?? query.data;
  const selection = gestures.selection;
  const iconButton = 'h-7 px-1.5';
  const shape = CURVE_SHAPES.find((c) => c.value === curve)!;
  const pointsOnly = curve === 'points';

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        {series.length >= 2 ? (
          <ul className="flex flex-wrap gap-1.5" aria-label="Légende">
            {series.map((s) => {
              const st = stats.get(s.id);
              const off = hidden.has(s.id);
              return (
                <li key={s.id}>
                  <button
                    type="button"
                    aria-pressed={!off}
                    onClick={() => toggle(s.id)}
                    onMouseEnter={() => setFocused(s.id)}
                    onMouseLeave={() => setFocused(null)}
                    onFocus={() => setFocused(s.id)}
                    onBlur={() => setFocused(null)}
                    title={off ? 'Afficher la courbe' : 'Masquer la courbe'}
                    className={cn(
                      'flex items-center gap-2 rounded-lg border border-line px-2.5 py-1 text-sm transition-opacity hover:bg-surface-2',
                      off && 'opacity-45',
                    )}
                  >
                    <span className="inline-block h-0.5 w-4 rounded" style={{ background: off ? theme.axis : colorForIndex(theme, s.colorIndex) }} aria-hidden />
                    <span className={cn('text-ink-2', off && 'line-through')}>{s.label}</span>
                    {st && (
                      <>
                        <span className="font-medium text-ink tabular">{formatValue(st.last)}</span>
                        <span className="text-xs text-muted tabular" title={view ? 'Minimum – maximum sur la vue' : 'Minimum – maximum sur la période'}>
                          {formatNumber(st.min)} – {formatNumber(st.max)}
                        </span>
                      </>
                    )}
                  </button>
                </li>
              );
            })}
          </ul>
        ) : (
          single && (
            <p className="text-sm text-ink-2">
              {view ? 'En fin de vue' : 'Dernière mesure'} <span className="font-medium text-ink tabular">{formatValue(single.last)}</span>
              <span className="text-muted"> · </span>min <span className="text-ink tabular">{formatValue(single.min)}</span>
              <span className="text-muted"> · </span>max <span className="text-ink tabular">{formatValue(single.max)}</span>
            </p>
          )
        )}
        <div className="ml-auto flex flex-wrap items-center gap-1">
          <div role="toolbar" aria-label="Zoom et déplacement" className="flex items-center rounded-lg border border-line p-0.5">
            <Button size="sm" variant="ghost" className={iconButton} onClick={() => zoomBy(2)} disabled={!view} aria-label="Zoom arrière" title="Zoom arrière (−)">
              <ZoomOut className="size-4" aria-hidden />
            </Button>
            <Button size="sm" variant="ghost" className={iconButton} onClick={() => zoomBy(0.5)} disabled={span <= MIN_SPAN + 1000} aria-label="Zoom avant" title="Zoom avant (+)">
              <ZoomIn className="size-4" aria-hidden />
            </Button>
            <Button size="sm" variant="ghost" className={iconButton} onClick={() => panBy(-0.5)} disabled={domain[0] <= extent[0]} aria-label="Plus tôt" title="Plus tôt (←)">
              <ChevronLeft className="size-4" aria-hidden />
            </Button>
            <Button size="sm" variant="ghost" className={iconButton} onClick={() => panBy(0.5)} disabled={domain[1] >= extent[1]} aria-label="Plus tard" title="Plus tard (→)">
              <ChevronRight className="size-4" aria-hidden />
            </Button>
            <Button size="sm" variant="ghost" className={iconButton} onClick={() => setView(null)} disabled={!view} aria-label="Vue complète" title="Vue complète (Échap, double-clic)">
              <RotateCcw className="size-4" aria-hidden />
            </Button>
          </div>
          <div role="group" aria-label="Forme des courbes" className="flex items-center rounded-lg border border-line p-0.5">
            {CURVE_SHAPES.map((c) => (
              <Button
                key={c.value}
                size="sm"
                variant="ghost"
                className={cn(iconButton, curve === c.value && 'bg-accent-soft text-accent-ink hover:bg-accent-soft hover:text-accent-ink')}
                onClick={() => changeCurve(c.value)}
                disabled={showTable}
                aria-pressed={curve === c.value}
                aria-label={c.label}
                title={`${c.label} : ${c.title}`}
              >
                <CurveIcon shape={c.value} />
              </Button>
            ))}
          </div>
          <Button size="sm" variant="ghost" onClick={() => setRangeChoice(!showRange)} aria-pressed={showRange} title="Afficher les minimums et maximums de chaque intervalle">
            <ChartArea className="size-4" aria-hidden /> Min/max
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setShowTable((v) => !v)} aria-pressed={showTable}>
            {showTable ? <LineIcon className="size-4" aria-hidden /> : <Table2 className="size-4" aria-hidden />}
            {showTable ? 'Graphique' : 'Tableau'}
          </Button>
        </div>
      </div>

      <div className={cn('transition-opacity', query.isPlaceholderData && 'opacity-50')} aria-busy={query.isPlaceholderData}>
        {showTable ? (
          <div className="max-h-80 overflow-auto rounded-lg border border-line">
            <table className="w-full text-sm">
              <thead className="sticky top-0 bg-surface-2 text-left text-xs text-ink-2">
                <tr>
                  <th className="px-3 py-2 font-medium">Horodatage</th>
                  {visible.map((s) => (
                    <th key={s.id} className="px-3 py-2 text-right font-medium">
                      {s.label} ({unit}){showRange && <span className="block font-normal text-muted">moy. (min – max)</span>}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {inView
                  .filter((r) => visible.some((s) => measuredAt(r, s.id) !== undefined))
                  .reverse()
                  .map((r) => (
                    <tr key={r.ts} className="border-t border-line">
                      <td className="px-3 py-1.5 text-ink-2 tabular">{new Date(r.ts).toLocaleString('fr-FR', { dateStyle: 'short', timeStyle: 'short' })}</td>
                      {visible.map((s) => {
                        const avg = measuredAt(r, s.id);
                        const min = numberAt(r, `${s.id}__min`);
                        const max = numberAt(r, `${s.id}__max`);
                        return (
                          <td key={s.id} className="px-3 py-1.5 text-right text-ink tabular">
                            {avg === undefined ? '—' : formatNumber(avg)}
                            {showRange && avg !== undefined && min !== undefined && max !== undefined && (
                              <span className="ml-1 text-xs text-muted">
                                ({formatNumber(min)} – {formatNumber(max)})
                              </span>
                            )}
                          </td>
                        );
                      })}
                    </tr>
                  ))}
              </tbody>
            </table>
          </div>
        ) : (
          <div
            ref={gestures.ref}
            {...gestures.handlers}
            tabIndex={0}
            role="group"
            aria-roledescription="graphique zoomable"
            aria-label={`Historique ${kindLabel(kind)} (${unit}). Touches plus et moins pour zoomer, flèches pour se déplacer, Échap pour la vue complète.`}
            aria-keyshortcuts="+ - ArrowLeft ArrowRight Escape"
            className={cn(
              'h-72 w-full touch-pan-y rounded-md select-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent',
              gestures.panning ? 'cursor-grabbing' : 'cursor-crosshair',
              reveal && 'chart-reveal',
            )}
          >
            <ResponsiveContainer width="100%" height="100%">
              <ComposedChart data={shown} margin={PLOT_MARGIN}>
                <CartesianGrid
                  stroke={theme.grid}
                  strokeWidth={1}
                  verticalValues={xAxis ? (xAxis.step.unit === 'minute' || xAxis.step.unit === 'hour' ? xAxis.ticks.filter(isMidnight) : xAxis.ticks) : undefined}
                />
                {scale?.band && band && (
                  <>
                    <ReferenceArea y1={band.min} y2={band.max} fill={theme.good} fillOpacity={0.07} stroke="none" ifOverflow="hidden" />
                    <ReferenceLine y={band.min} stroke={theme.good} strokeOpacity={0.55} strokeDasharray="4 4" ifOverflow="hidden" />
                    <ReferenceLine y={band.max} stroke={theme.good} strokeOpacity={0.55} strokeDasharray="4 4" ifOverflow="hidden" />
                  </>
                )}
                <XAxis
                  dataKey="ts"
                  type="number"
                  scale="time"
                  domain={[domain[0], domain[1]]}
                  allowDataOverflow
                  ticks={xAxis?.ticks}
                  tickFormatter={(ts: number) => (xAxis ? formatTick(ts, xAxis.step) : '')}
                  stroke={theme.axis}
                  tick={{ fill: theme.ink2, fontSize: 12 }}
                  tickLine={false}
                  minTickGap={16}
                />
                <YAxis
                  width={yWidth}
                  domain={scale?.domain ?? ['auto', 'auto']}
                  ticks={scale?.ticks}
                  allowDataOverflow
                  tickFormatter={(v: number) => formatNumber(v, scale?.digits ?? 0)}
                  stroke={theme.axis}
                  tick={{ fill: theme.ink2, fontSize: 12 }}
                  tickLine={false}
                  axisLine={false}
                  unit={tickUnit}
                />
                <Tooltip content={CustomTooltip} active={gestures.active ? false : undefined} cursor={{ stroke: theme.axis, strokeWidth: 1 }} />
                {showRange &&
                  visible.map((s) => (
                    <Area
                      key={`${s.id}-range`}
                      type={shape.curve}
                      dataKey={`${s.id}__range`}
                      stroke="none"
                      fill={colorForIndex(theme, s.colorIndex)}
                      fillOpacity={(visible.length === 1 ? 0.18 : 0.1) * (highlight && highlight !== s.id ? 0.3 : 1)}
                      activeDot={false}
                      isAnimationActive={false}
                      connectNulls={false}
                      legendType="none"
                      tooltipType="none"
                    />
                  ))}
                {!pointsOnly &&
                  visible.map((s) => (
                    // Silence du capteur : ses deux bords sont reliés en pointillés plutôt que laissés en trou.
                    <Line
                      key={`${s.id}-gap`}
                      type={shape.curve}
                      dataKey={`${s.id}__gap`}
                      name={s.label}
                      stroke={colorForIndex(theme, s.colorIndex)}
                      strokeWidth={highlight === s.id ? 2 : 1.5}
                      strokeOpacity={highlight && highlight !== s.id ? 0.15 : 0.7}
                      strokeDasharray="4 4"
                      strokeLinecap="butt"
                      dot={false}
                      activeDot={{ r: 4, strokeWidth: 2, stroke: theme.surface }}
                      isAnimationActive={false}
                      connectNulls={false}
                      legendType="none"
                    />
                  ))}
                {visible.map((s) => (
                  <Line
                    key={s.id}
                    type={shape.curve}
                    dataKey={s.id}
                    name={s.label}
                    stroke={colorForIndex(theme, s.colorIndex)}
                    // Mode « Points » : trait invisible mais conservé, il colore le point survolé.
                    strokeWidth={pointsOnly ? 0 : highlight === s.id ? 2.5 : 2}
                    strokeOpacity={highlight && highlight !== s.id ? 0.2 : 1}
                    strokeLinejoin="round"
                    strokeLinecap="round"
                    dot={
                      pointsOnly
                        ? ({ cx, cy, payload }) =>
                            // Seules les vraies mesures : les valeurs interpolées n'alignent que les capteurs entre eux.
                            typeof cx === 'number' && typeof cy === 'number' && payload && measuredAt(payload as Row, s.id) !== undefined ? (
                              <circle
                                cx={cx}
                                cy={cy}
                                r={highlight === s.id ? 3 : 2.25}
                                fill={colorForIndex(theme, s.colorIndex)}
                                fillOpacity={highlight && highlight !== s.id ? 0.2 : 1}
                              />
                            ) : null
                        : false
                    }
                    activeDot={{ r: 4, strokeWidth: 2, stroke: theme.surface }}
                    isAnimationActive={false}
                    connectNulls={false}
                  />
                ))}
                {visible.map((s) => {
                  // Point sur la dernière mesure reçue, quand elle est dans la vue.
                  const last = periodStats(rows, s.id);
                  return (
                    last &&
                    last.lastTs >= domain[0] &&
                    last.lastTs <= domain[1] && (
                      <ReferenceDot
                        key={`${s.id}-last`}
                        x={last.lastTs}
                        y={last.last}
                        r={4}
                        fill={colorForIndex(theme, s.colorIndex)}
                        fillOpacity={highlight && highlight !== s.id ? 0.2 : 1}
                        stroke={theme.surface}
                        strokeWidth={2}
                      />
                    )
                  );
                })}
                {selection && selection[0] !== selection[1] && (
                  <ReferenceArea x1={selection[0]} x2={selection[1]} fill={theme.ink} fillOpacity={0.06} stroke={theme.axis} strokeOpacity={0.6} ifOverflow="hidden" />
                )}
              </ComposedChart>
            </ResponsiveContainer>
          </div>
        )}
      </div>

      <HistoryNavigator rows={overviewRows} series={navigatorSeries} extent={extent} view={view} onChange={setView} inset={inset} />
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs" aria-live="polite">
        {view ? (
          <>
            <span className="font-medium text-ink-2">Vue : {formatWindow(view)}</span>
            <button type="button" className="text-accent hover:underline" onClick={() => setView(null)}>
              Vue complète
            </button>
            {onRangeChange && (
              <button
                type="button"
                className="inline-flex items-center gap-1 text-accent hover:underline"
                onClick={() => onRangeChange({ from: Math.round(view[0]), to: Math.round(view[1]) })}
              >
                <CalendarRange className="size-3.5" aria-hidden /> Définir comme plage
              </button>
            )}
            {wanted && detail.isFetching && <span className="text-muted">Chargement du détail…</span>}
          </>
        ) : (
          <span className="text-muted">
            Glisser sur le graphique pour zoomer · Maj + glisser ou la barre ci-dessus pour se déplacer · Ctrl + molette ou pincement pour zoomer · double-clic pour revenir
          </span>
        )}
      </div>
      <p className="flex flex-wrap items-center gap-x-1 text-xs text-muted">
        <span>
          Moyennes par intervalle de {formatBucket(source.bucket_seconds)}
          {source.source === 'hourly' ? ' (agrégats horaires)' : ''}
          {showRange ? ' ; zone colorée : minimum et maximum de chaque intervalle' : ''}
          {shape.note ? ` ; ${shape.note}` : ''}
          {pointsOnly ? '' : ' ; pointillés : aucune mesure reçue, les relevés voisins sont reliés'}.
        </span>
        {scale?.band && band && !showTable && (
          <span className="inline-flex items-center gap-1.5">
            <span className="inline-block h-2.5 w-4 rounded-sm border-y border-dashed" style={{ borderColor: theme.good, background: `color-mix(in srgb, ${theme.good} 12%, transparent)` }} aria-hidden />
            Plage de confort {formatNumber(band.min)} – {formatValue(band.max)}
          </span>
        )}
      </p>
    </div>
  );
}
