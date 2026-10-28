import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { ChartArea, Table2, LineChart as LineIcon } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Area, CartesianGrid, ComposedChart, Line, ReferenceArea, ReferenceDot, ReferenceLine, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, Skeleton } from '@/components/states';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/cn';
import { celsiusToFahrenheit, formatNumber, kindLabel } from '@/lib/format';
import type { HistoryResponse } from '@/types/api';
import { colorForIndex, useChartTheme } from '../charts/useChartTheme';

export interface ChartSeries {
  id: string;
  label: string;
  /** Rang de l'entité dans la liste complète des capteurs (couleur stable). */
  colorIndex: number;
}

export type HistoryRange = '24h' | '7d' | '30d';

/** Plage de confort, dans l'unité de stockage de la mesure (°C pour les températures). */
export interface ComfortBand {
  min: number;
  max: number;
}

/**
 * Une ligne par horodatage : moyenne sous l'identifiant de la série, et
 * `<id>__min`, `<id>__max`, `<id>__range` ([min, max], bande du graphique).
 * `<id>__est` marque une valeur interpolée entre deux mesures ; `null` coupe la courbe.
 */
type Row = { ts: number } & Record<string, number | [number, number] | null>;

interface TooltipLikeProps {
  active?: boolean;
  label?: unknown;
  payload?: ReadonlyArray<{ dataKey?: unknown; value?: unknown; color?: string; payload?: Row }>;
}

const round2 = (v: number) => Math.round(v * 100) / 100;
const identity = (v: number) => v;

/** Écart (en intervalles) au-delà duquel deux mesures consécutives ne sont plus reliées. */
const GAP_BUCKETS = 3;

/** Écart maximal entre deux mesures reliées : au-delà, le capteur est considéré muet. */
export function gapThreshold(times: number[], bucketMs: number): number {
  const steps = times
    .slice(1)
    .map((t, i) => t - times[i]!)
    .sort((a, b) => a - b);
  const median = steps.length > 0 ? steps[Math.floor((steps.length - 1) / 2)]! : bucketMs;
  return Math.max(GAP_BUCKETS * bucketMs, 2.5 * median);
}

export function mergeSeries(history: HistoryResponse | undefined, series: ChartSeries[], convert: (v: number) => number = identity): Row[] {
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
      // Sans ligne dans le trou, Recharts relierait ses deux bords d'un trait droit.
      const next = points[i + 1];
      if (next && next.ts - p.ts > gap) rowAt(p.ts + bucketMs);
    });
  }

  const rows = [...byTs.values()].sort((a, b) => a.ts - b.ts);
  // Capteurs à cadences différentes : sans valeur intermédiaire, chaque courbe serait hachée
  // par les horodatages des autres. Un vrai silence du capteur reste une coupure (null).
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
      const t = (row.ts - a.ts) / (b.ts - a.ts);
      const lerp = (x: number, y: number) => round2(x + (y - x) * t);
      row[id] = lerp(a.avg, b.avg);
      row[`${id}__range`] = [lerp(a.min, b.min), lerp(a.max, b.max)];
      row[`${id}__est`] = 1;
    }
  }
  return rows;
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

/** Graduations alignées sur l'heure locale : toutes les 3 h (24 h), chaque minuit (7 j), chaque lundi (30 j). */
export function timeTicks(from: number, to: number, range: HistoryRange): number[] {
  const d = new Date(from);
  d.setMinutes(0, 0, 0);
  if (range !== '24h') d.setHours(0);
  const ticks: number[] = [];
  for (let guard = 0; d.getTime() <= to && guard < 1000; guard++) {
    const aligned = range === '24h' ? d.getHours() % 3 === 0 : range === '7d' || d.getDay() === 1;
    if (aligned && d.getTime() >= from) ticks.push(d.getTime());
    if (range === '24h') d.setHours(d.getHours() + 1);
    else d.setDate(d.getDate() + 1);
  }
  return ticks;
}

const isMidnight = (ts: number) => {
  const d = new Date(ts);
  return d.getHours() === 0 && d.getMinutes() === 0;
};

function tickFormatter(range: HistoryRange) {
  return (ts: number) => {
    const d = new Date(ts);
    if (range === '30d') return d.toLocaleDateString('fr-FR', { day: '2-digit', month: '2-digit' });
    if (range === '7d' || isMidnight(ts)) return d.toLocaleDateString('fr-FR', { weekday: 'short', day: 'numeric' });
    return d.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });
  };
}

interface HistoryChartProps {
  kind: string;
  range: HistoryRange;
  series: ChartSeries[];
  temperatureUnit?: 'celsius' | 'fahrenheit';
  comfort?: ComfortBand;
}

export function HistoryChart({ kind, range, series, temperatureUnit = 'celsius', comfort }: HistoryChartProps) {
  const theme = useChartTheme();
  const [showTable, setShowTable] = useState(false);
  // Bande min–max : lisible pour une seule série, sur demande au-delà.
  const [rangeChoice, setRangeChoice] = useState<boolean | null>(null);
  const [hidden, setHidden] = useState<ReadonlySet<string>>(() => new Set());
  const [focused, setFocused] = useState<string | null>(null);
  const ids = series.map((s) => s.id);
  const query = useQuery({
    queryKey: keys.history(kind, range, ids.join(',')),
    queryFn: () => api.history(kind, range, ids),
    enabled: ids.length > 0,
    staleTime: 30_000,
    refetchInterval: 120_000,
    // Changer de période ou de pièce garde le tracé précédent (estompé) au lieu d'un squelette.
    placeholderData: keepPreviousData,
  });
  const storedUnit = query.data?.series.find((s) => s.unit)?.unit ?? '';
  const fahrenheit = kind === 'temperature' && storedUnit === '°C' && temperatureUnit === 'fahrenheit';
  const convert = fahrenheit ? celsiusToFahrenheit : identity;
  const unit = fahrenheit ? '°F' : storedUnit;
  const rows = useMemo(() => mergeSeries(query.data, series, fahrenheit ? celsiusToFahrenheit : identity), [query.data, series, fahrenheit]);

  const visible = series.filter((s) => !hidden.has(s.id));
  const highlight = focused && !hidden.has(focused) ? focused : null;
  const showRange = rangeChoice ?? visible.length === 1;
  const band = comfort ? { min: round2(convert(comfort.min)), max: round2(convert(comfort.max)) } : undefined;
  const values: number[] = [];
  for (const row of rows) {
    for (const s of visible) {
      const span = row[`${s.id}__range`];
      if (showRange && Array.isArray(span)) values.push(span[0], span[1]);
      else if (typeof row[s.id] === 'number') values.push(row[s.id] as number);
    }
  }
  const scale = yScale(values, band);
  const stats = new Map(series.map((s) => [s.id, periodStats(rows, s.id)]));
  const from = query.data ? new Date(query.data.from).getTime() : undefined;
  const to = query.data ? new Date(query.data.to).getTime() : undefined;
  const xTicks = from !== undefined && to !== undefined ? timeTicks(from, to, range) : undefined;
  const formatTick = tickFormatter(range);
  const formatValue = (v: number) => `${formatNumber(v)}${unit ? ` ${unit}` : ''}`;
  const tickUnit = unit === '°C' || unit === '°F' || unit === '%' ? ` ${unit}` : '';
  const yWidth = scale ? Math.max(36, Math.max(...scale.ticks.map((t) => (formatNumber(t, scale.digits) + tickUnit).length)) * 7 + 10) : 44;

  if (series.length === 0) return <EmptyState title="Aucun capteur sélectionné" />;
  if (query.isLoading || (query.isPlaceholderData && rows.length === 0)) return <Skeleton className="h-72 w-full" />;
  if (query.isError) return <ErrorState error={query.error} onRetry={() => void query.refetch()} />;
  if (rows.length === 0) {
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

  const CustomTooltip = ({ active, label, payload }: TooltipLikeProps) => {
    if (!active || !payload?.length) return null;
    const items = payload
      .filter((p) => typeof p.value === 'number' && series.some((x) => x.id === p.dataKey))
      .sort((a, b) => Number(b.value) - Number(a.value));
    if (items.length === 0) return null;
    return (
      <div className="rounded-lg border border-line bg-surface px-3 py-2 text-xs shadow-md">
        <p className="mb-1 font-medium text-ink">
          {new Date(Number(label)).toLocaleString('fr-FR', { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })}
        </p>
        {items.map((p) => {
          const s = series.find((x) => x.id === p.dataKey)!;
          const estimated = p.payload?.[`${s.id}__est`] === 1;
          const min = numberAt(p.payload, `${s.id}__min`);
          const max = numberAt(p.payload, `${s.id}__max`);
          return (
            <p key={s.id} className="flex items-center gap-2 text-ink-2">
              <span className="inline-block h-0.5 w-3 rounded" style={{ background: p.color }} aria-hidden />
              <span>{s.label}</span>
              <span className="ml-auto pl-3 font-medium text-ink tabular" title={estimated ? 'Estimée entre deux mesures' : undefined}>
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
                        <span className="text-xs text-muted tabular" title="Minimum – maximum sur la période">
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
              Dernière mesure <span className="font-medium text-ink tabular">{formatValue(single.last)}</span>
              <span className="text-muted"> · </span>min <span className="text-ink tabular">{formatValue(single.min)}</span>
              <span className="text-muted"> · </span>max <span className="text-ink tabular">{formatValue(single.max)}</span>
            </p>
          )
        )}
        <div className="ml-auto flex gap-1">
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
                {rows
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
          <div className="h-72 w-full" role="img" aria-label={`Historique ${kindLabel(kind)} (${unit})`}>
            <ResponsiveContainer width="100%" height="100%">
              <ComposedChart data={rows} margin={{ top: 8, right: 12, bottom: 0, left: 0 }}>
                <CartesianGrid
                  stroke={theme.grid}
                  strokeWidth={1}
                  verticalValues={xTicks ? (range === '24h' ? xTicks.filter(isMidnight) : xTicks) : undefined}
                  vertical={xTicks !== undefined}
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
                  domain={from !== undefined && to !== undefined ? [from, to] : ['dataMin', 'dataMax']}
                  ticks={xTicks}
                  tickFormatter={formatTick}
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
                <Tooltip content={CustomTooltip} cursor={{ stroke: theme.axis, strokeWidth: 1 }} />
                {showRange &&
                  visible.map((s) => (
                    <Area
                      key={`${s.id}-range`}
                      type="monotone"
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
                {visible.map((s) => (
                  <Line
                    key={s.id}
                    type="monotone"
                    dataKey={s.id}
                    name={s.label}
                    stroke={colorForIndex(theme, s.colorIndex)}
                    strokeWidth={highlight === s.id ? 2.5 : 2}
                    strokeOpacity={highlight && highlight !== s.id ? 0.2 : 1}
                    strokeLinejoin="round"
                    strokeLinecap="round"
                    dot={false}
                    activeDot={{ r: 4, strokeWidth: 2, stroke: theme.surface }}
                    isAnimationActive={false}
                    connectNulls={false}
                  />
                ))}
                {visible.map((s) => {
                  const st = stats.get(s.id);
                  return (
                    st && (
                      <ReferenceDot
                        key={`${s.id}-last`}
                        x={st.lastTs}
                        y={st.last}
                        r={4}
                        fill={colorForIndex(theme, s.colorIndex)}
                        fillOpacity={highlight && highlight !== s.id ? 0.2 : 1}
                        stroke={theme.surface}
                        strokeWidth={2}
                      />
                    )
                  );
                })}
              </ComposedChart>
            </ResponsiveContainer>
          </div>
        )}
      </div>
      {query.data && (
        <p className="flex flex-wrap items-center gap-x-1 text-xs text-muted">
          <span>
            Moyennes par intervalle de {Math.round(query.data.bucket_seconds / 60)} min
            {query.data.source === 'hourly' ? ' (agrégats horaires)' : ''}
            {showRange ? ' ; zone colorée : minimum et maximum de chaque intervalle' : ''} ; courbe interrompue : aucune mesure reçue.
          </span>
          {scale?.band && band && !showTable && (
            <span className="inline-flex items-center gap-1.5">
              <span className="inline-block h-2.5 w-4 rounded-sm border-y border-dashed" style={{ borderColor: theme.good, background: `color-mix(in srgb, ${theme.good} 12%, transparent)` }} aria-hidden />
              Plage de confort {formatNumber(band.min)} – {formatValue(band.max)}
            </span>
          )}
        </p>
      )}
    </div>
  );
}
