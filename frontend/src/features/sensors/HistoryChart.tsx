import { useQuery } from '@tanstack/react-query';
import { ChartArea, Table2, LineChart as LineIcon } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Area, CartesianGrid, ComposedChart, Line, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, Skeleton } from '@/components/states';
import { Button } from '@/components/ui/button';
import { formatNumber, kindLabel } from '@/lib/format';
import type { HistoryResponse } from '@/types/api';
import { colorForIndex, useChartTheme } from '../charts/useChartTheme';

export interface ChartSeries {
  id: string;
  label: string;
  /** Rang de l'entité dans la liste complète des capteurs (couleur stable). */
  colorIndex: number;
}

export type HistoryRange = '24h' | '7d' | '30d';

/**
 * Une ligne par horodatage : moyenne sous l'identifiant de la série, et
 * `<id>__min`, `<id>__max`, `<id>__range` ([min, max], bande du graphique).
 */
type Row = { ts: number } & Record<string, number | [number, number] | null>;

interface TooltipLikeProps {
  active?: boolean;
  label?: unknown;
  payload?: ReadonlyArray<{ dataKey?: unknown; value?: unknown; color?: string; payload?: Row }>;
}

const round2 = (v: number) => Math.round(v * 100) / 100;

export function mergeSeries(history: HistoryResponse | undefined, series: ChartSeries[]): Row[] {
  if (!history) return [];
  const byTs = new Map<number, Row>();
  for (const s of history.series) {
    if (!series.some((x) => x.id === s.device_id)) continue;
    for (const p of s.points) {
      const ts = new Date(p.ts).getTime();
      const row = byTs.get(ts) ?? ({ ts } as Row);
      row[s.device_id] = round2(p.avg);
      row[`${s.device_id}__min`] = round2(p.min);
      row[`${s.device_id}__max`] = round2(p.max);
      row[`${s.device_id}__range`] = [round2(p.min), round2(p.max)];
      byTs.set(ts, row);
    }
  }
  return [...byTs.values()].sort((a, b) => a.ts - b.ts);
}

const numberAt = (row: Row | undefined, key: string): number | undefined => {
  const v = row?.[key];
  return typeof v === 'number' ? v : undefined;
};

function tickFormatter(range: HistoryRange) {
  return (ts: number) => {
    const d = new Date(ts);
    return range === '24h'
      ? d.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' })
      : d.toLocaleDateString('fr-FR', { day: '2-digit', month: '2-digit' });
  };
}

export function HistoryChart({ kind, range, series }: { kind: string; range: HistoryRange; series: ChartSeries[] }) {
  const theme = useChartTheme();
  const [showTable, setShowTable] = useState(false);
  // Bande min–max : lisible pour une seule série, sur demande au-delà.
  const [rangeChoice, setRangeChoice] = useState<boolean | null>(null);
  const showRange = rangeChoice ?? series.length === 1;
  const ids = series.map((s) => s.id);
  const query = useQuery({
    queryKey: keys.history(kind, range, ids.join(',')),
    queryFn: () => api.history(kind, range, ids),
    enabled: ids.length > 0,
    staleTime: 30_000,
    refetchInterval: 120_000,
  });
  const rows = useMemo(() => mergeSeries(query.data, series), [query.data, series]);
  const unit = query.data?.series.find((s) => s.unit)?.unit ?? '';
  const formatTick = tickFormatter(range);
  const from = query.data ? new Date(query.data.from).getTime() : undefined;
  const to = query.data ? new Date(query.data.to).getTime() : undefined;

  if (series.length === 0) return <EmptyState title="Aucun capteur sélectionné" />;
  if (query.isLoading) return <Skeleton className="h-72 w-full" />;
  if (query.isError) return <ErrorState error={query.error} onRetry={() => void query.refetch()} />;
  if (rows.length === 0) {
    return (
      <EmptyState
        title={`Aucune donnée « ${kindLabel(kind)} » sur cette période`}
        description="Les mesures apparaîtront dès que les capteurs auront émis des messages valides."
      />
    );
  }

  const CustomTooltip = ({ active, label, payload }: TooltipLikeProps) => {
    if (!active || !payload?.length) return null;
    return (
      <div className="rounded-lg border border-line bg-surface px-3 py-2 text-xs shadow-md">
        <p className="mb-1 font-medium text-ink">{new Date(Number(label)).toLocaleString('fr-FR', { dateStyle: 'short', timeStyle: 'short' })}</p>
        {payload.map((p) => {
          const s = series.find((x) => x.id === p.dataKey);
          if (!s) return null;
          const min = numberAt(p.payload, `${s.id}__min`);
          const max = numberAt(p.payload, `${s.id}__max`);
          return (
            <p key={String(p.dataKey)} className="flex items-center gap-2 text-ink-2">
              <span className="inline-block h-0.5 w-3 rounded" style={{ background: p.color }} aria-hidden />
              <span>{s.label}</span>
              <span className="ml-auto pl-3 font-medium text-ink tabular">
                {formatNumber(Number(p.value))} {unit}
              </span>
              {showRange && min !== undefined && max !== undefined && min !== max && (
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

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        {series.length >= 2 && (
          <ul className="flex flex-wrap gap-x-4 gap-y-1" aria-label="Légende">
            {series.map((s) => (
              <li key={s.id} className="flex items-center gap-1.5 text-sm text-ink-2">
                <span className="inline-block h-0.5 w-4 rounded" style={{ background: colorForIndex(theme, s.colorIndex) }} aria-hidden />
                {s.label}
              </li>
            ))}
          </ul>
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

      {showTable ? (
        <div className="max-h-80 overflow-auto rounded-lg border border-line">
          <table className="w-full text-sm">
            <thead className="sticky top-0 bg-surface-2 text-left text-xs text-ink-2">
              <tr>
                <th className="px-3 py-2 font-medium">Horodatage</th>
                {series.map((s) => (
                  <th key={s.id} className="px-3 py-2 text-right font-medium">
                    {s.label} ({unit}){showRange && <span className="block font-normal text-muted">moy. (min – max)</span>}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {[...rows].reverse().map((r) => (
                <tr key={r.ts} className="border-t border-line">
                  <td className="px-3 py-1.5 text-ink-2 tabular">{new Date(r.ts).toLocaleString('fr-FR', { dateStyle: 'short', timeStyle: 'short' })}</td>
                  {series.map((s) => {
                    const avg = numberAt(r, s.id);
                    const min = numberAt(r, `${s.id}__min`);
                    const max = numberAt(r, `${s.id}__max`);
                    return (
                      <td key={s.id} className="px-3 py-1.5 text-right text-ink tabular">
                        {avg === undefined ? '—' : formatNumber(avg)}
                        {showRange && min !== undefined && max !== undefined && (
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
              <CartesianGrid stroke={theme.grid} strokeWidth={1} vertical={false} />
              <XAxis
                dataKey="ts"
                type="number"
                scale="time"
                domain={from !== undefined && to !== undefined ? [from, to] : ['dataMin', 'dataMax']}
                tickFormatter={formatTick}
                stroke={theme.axis}
                tick={{ fill: theme.ink2, fontSize: 12 }}
                tickLine={false}
                minTickGap={32}
              />
              <YAxis
                width={44}
                domain={['auto', 'auto']}
                tickFormatter={(v: number) => formatNumber(v, 0)}
                stroke={theme.axis}
                tick={{ fill: theme.ink2, fontSize: 12 }}
                tickLine={false}
                axisLine={false}
                unit={unit === '°C' || unit === '%' ? ` ${unit}` : ''}
              />
              <Tooltip content={CustomTooltip} cursor={{ stroke: theme.axis, strokeDasharray: '3 3' }} />
              {showRange &&
                series.map((s) => (
                  <Area
                    key={`${s.id}-range`}
                    type="monotone"
                    dataKey={`${s.id}__range`}
                    stroke="none"
                    fill={colorForIndex(theme, s.colorIndex)}
                    fillOpacity={series.length === 1 ? 0.18 : 0.1}
                    activeDot={false}
                    isAnimationActive={false}
                    connectNulls={false}
                    legendType="none"
                    tooltipType="none"
                  />
                ))}
              {series.map((s) => (
                <Line
                  key={s.id}
                  type="monotone"
                  dataKey={s.id}
                  name={s.label}
                  stroke={colorForIndex(theme, s.colorIndex)}
                  strokeWidth={2}
                  dot={false}
                  activeDot={{ r: 4, strokeWidth: 2, stroke: theme.surface }}
                  isAnimationActive={false}
                  connectNulls={false}
                />
              ))}
            </ComposedChart>
          </ResponsiveContainer>
        </div>
      )}
      {query.data && (
        <p className="text-xs text-muted">
          Moyennes par intervalle de {Math.round(query.data.bucket_seconds / 60)} min
          {query.data.source === 'hourly' ? ' (agrégats horaires)' : ''}
          {showRange ? ' ; zone colorée : minimum et maximum de chaque intervalle' : ''}.
        </p>
      )}
    </div>
  );
}
