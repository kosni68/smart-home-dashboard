import { useQueries } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { CartesianGrid, Line, LineChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';
import { api, keys } from '@/api/endpoints';
import { ErrorState, LoadingState } from '@/components/states';
import { Dialog } from '@/components/ui/dialog';
import { useChartTheme } from '@/features/charts/useChartTheme';
import { cn } from '@/lib/cn';
import type { ClimateView, HistoryResponse } from '@/types/api';
import { formatTemperature } from './climate';

/** Courbes d'un climatiseur : une seule échelle (°C), couleur fixe par grandeur. */
const SERIES = [
  { kind: 'temperature', key: 'room', label: 'Pièce', color: 0, dash: undefined, step: false },
  { kind: 'target_temperature', key: 'target', label: 'Consigne (en marche)', color: 1, dash: '6 4', step: true },
  { kind: 'outdoor_temperature', key: 'outside', label: 'Extérieur', color: 2, dash: undefined, step: false },
] as const;

type SeriesKey = (typeof SERIES)[number]['key'];
type Row = { t: number } & Partial<Record<SeriesKey, number>>;

const RANGES = [
  { id: '24h', label: '24 h' },
  { id: '7d', label: '7 jours' },
] as const;

/**
 * Regroupe les trois grandeurs sur une grille commune (2 min au moins, sinon
 * la granularité renvoyée) : les mesures d'une même minute partagent une ligne
 * et une absence réelle de données (climatiseur arrêté pour la consigne,
 * module muet) laisse un trou dans la courbe.
 */
export function mergeRows(responses: (HistoryResponse | undefined)[]): Row[] {
  const slotMs = Math.max(120, ...responses.map((r) => r?.bucket_seconds ?? 0)) * 1000;
  const rows = new Map<number, Row>();
  SERIES.forEach((s, i) => {
    for (const p of responses[i]?.series[0]?.points ?? []) {
      const slot = Math.floor(Date.parse(p.ts) / slotMs) * slotMs;
      const row = rows.get(slot) ?? { t: slot };
      row[s.key] = p.avg;
      rows.set(slot, row);
    }
  });
  const sorted = [...rows.values()].sort((a, b) => a.t - b.t);
  // Ligne vide dans un trou de plus de deux cases : la courbe s'interrompt.
  const out: Row[] = [];
  for (const row of sorted) {
    const prev = out[out.length - 1];
    if (prev && row.t - prev.t > 2 * slotMs) out.push({ t: prev.t + slotMs });
    out.push(row);
  }
  return out;
}

function stats(rows: Row[], key: SeriesKey): { last: number; min: number; max: number } | null {
  const values = rows.map((r) => r[key]).filter((v): v is number => v !== undefined);
  if (values.length === 0) return null;
  return { last: values[values.length - 1]!, min: Math.min(...values), max: Math.max(...values) };
}

export function ClimateHistoryDialog({ ac, onClose }: { ac: ClimateView; onClose: () => void }) {
  const [range, setRange] = useState<(typeof RANGES)[number]['id']>('24h');
  const theme = useChartTheme();
  const results = useQueries({
    queries: SERIES.map((s) => ({
      queryKey: keys.history(s.kind, range, ac.id),
      queryFn: () => api.history(s.kind, range, [ac.id]),
      staleTime: 60_000,
    })),
  });
  const loading = results.some((r) => r.isLoading);
  const failed = results.find((r) => r.isError);
  const rows = useMemo(() => mergeRows(results.map((r) => r.data)), [results]);
  const timeFormat = useMemo(
    () => new Intl.DateTimeFormat('fr-FR', range === '24h' ? { hour: '2-digit', minute: '2-digit' } : { weekday: 'short', day: 'numeric', hour: '2-digit' }),
    [range],
  );

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`Températures — ${ac.name}`} wide>
      <div className="flex flex-col gap-3">
        <div role="radiogroup" aria-label="Période" className="inline-flex self-start rounded-lg bg-surface-2 p-1">
          {RANGES.map((r) => (
            <button
              key={r.id}
              type="button"
              role="radio"
              aria-checked={range === r.id}
              onClick={() => setRange(r.id)}
              className={cn('rounded-md px-3 py-1 text-sm', range === r.id ? 'bg-surface text-ink shadow-sm' : 'text-ink-2 hover:text-ink')}
            >
              {r.label}
            </button>
          ))}
        </div>
        {loading && <LoadingState rows={3} />}
        {failed && <ErrorState error={failed.error} />}
        {!loading && !failed && rows.length < 2 && (
          <p className="text-sm text-ink-2">Pas encore assez de mesures : le module en publie une par minute environ.</p>
        )}
        {!loading && !failed && rows.length >= 2 && (
          <>
            <div className="h-64 w-full" role="img" aria-label={`Températures de « ${ac.name} » sur ${range === '24h' ? '24 heures' : '7 jours'}`}>
              <ResponsiveContainer width="100%" height="100%">
                <LineChart data={rows} margin={{ top: 8, right: 12, bottom: 0, left: 0 }}>
                  <CartesianGrid stroke={theme.grid} strokeDasharray="3 3" vertical={false} />
                  <XAxis
                    dataKey="t"
                    type="number"
                    scale="time"
                    domain={['dataMin', 'dataMax']}
                    tickFormatter={(t: number) => timeFormat.format(t)}
                    stroke={theme.axis}
                    tick={{ fill: theme.ink2, fontSize: 11 }}
                    minTickGap={40}
                  />
                  <YAxis
                    width={44}
                    stroke={theme.axis}
                    tick={{ fill: theme.ink2, fontSize: 11 }}
                    domain={['auto', 'auto']}
                    tickFormatter={(v: number) => `${v.toLocaleString('fr-FR', { maximumFractionDigits: 1 })}°`}
                  />
                  <Tooltip
                    cursor={{ stroke: theme.axis, strokeWidth: 1 }}
                    contentStyle={{ background: theme.surface, borderColor: theme.grid, borderRadius: 8, color: theme.ink, fontSize: 12 }}
                    labelFormatter={(t) => timeFormat.format(Number(t))}
                    formatter={(value, name) => [formatTemperature(Number(value)), SERIES.find((s) => s.key === name)?.label ?? String(name)]}
                  />
                  {SERIES.map((s) => (
                    <Line
                      key={s.key}
                      dataKey={s.key}
                      name={s.key}
                      type={s.step ? 'stepAfter' : 'monotone'}
                      stroke={theme.series[s.color]}
                      strokeWidth={2}
                      strokeDasharray={s.dash}
                      dot={false}
                      activeDot={{ r: 4, strokeWidth: 2, stroke: theme.surface }}
                      connectNulls={false}
                      isAnimationActive={false}
                    />
                  ))}
                </LineChart>
              </ResponsiveContainer>
            </div>
            {/* Légende et valeurs : l'identité de chaque courbe ne repose pas sur la seule couleur. */}
            <table className="w-full text-sm">
              <thead>
                <tr className="text-left text-xs text-muted">
                  <th className="py-1 font-normal">Courbe</th>
                  <th className="py-1 text-right font-normal">Dernière</th>
                  <th className="py-1 text-right font-normal">Min.</th>
                  <th className="py-1 text-right font-normal">Max.</th>
                </tr>
              </thead>
              <tbody>
                {SERIES.map((s) => {
                  const st = stats(rows, s.key);
                  return (
                    <tr key={s.key} className="border-t border-line">
                      <td className="py-1.5">
                        <span className="inline-flex items-center gap-2 text-ink">
                          <svg width="18" height="6" aria-hidden>
                            <line x1="0" y1="3" x2="18" y2="3" stroke={theme.series[s.color]} strokeWidth="2" strokeDasharray={s.dash} />
                          </svg>
                          {s.label}
                        </span>
                      </td>
                      <td className="py-1.5 text-right text-ink tabular">{st ? formatTemperature(st.last) : '—'}</td>
                      <td className="py-1.5 text-right text-ink-2 tabular">{st ? formatTemperature(st.min) : '—'}</td>
                      <td className="py-1.5 text-right text-ink-2 tabular">{st ? formatTemperature(st.max) : '—'}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </>
        )}
      </div>
    </Dialog>
  );
}
