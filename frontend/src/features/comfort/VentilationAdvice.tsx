import { useQuery } from '@tanstack/react-query';
import { Check, CheckCircle2, DoorClosed, Timer, Wind, X, type LucideIcon } from 'lucide-react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Badge, type Tone } from '@/components/ui/badge';
import { cn } from '@/lib/cn';
import { formatNumber, formatTemperature } from '@/lib/format';
import type { AirState, ComfortReport, Verdict } from '@/types/api';

export const verdictStyles: Record<Verdict, { tone: Tone; icon: LucideIcon }> = {
  open: { tone: 'good', icon: Wind },
  brief: { tone: 'accent', icon: Timer },
  closed: { tone: 'warning', icon: DoorClosed },
  neutral: { tone: 'neutral', icon: CheckCircle2 },
};

function describeAir(air: AirState, unit: 'celsius' | 'fahrenheit'): string {
  const parts = [formatTemperature(air.temperature, unit)];
  if (air.humidity !== null) parts.push(`${formatNumber(air.humidity, 0)} %`);
  if (air.absolute_humidity !== null) parts.push(`${formatNumber(air.absolute_humidity)} g/m³`);
  return parts.join(' · ');
}

export function useComfort() {
  return useQuery({ queryKey: keys.comfort, queryFn: api.comfort, refetchInterval: 300_000, staleTime: 60_000 });
}

export function VentilationAdvice({ unit = 'celsius', large = false }: { unit?: 'celsius' | 'fahrenheit'; large?: boolean }) {
  const comfort = useComfort();
  if (comfort.isLoading) return <LoadingState rows={2} />;
  if (comfort.isError) return <ErrorState error={comfort.error} onRetry={() => void comfort.refetch()} />;
  return <AdviceContent report={comfort.data!} unit={unit} large={large} />;
}

export function AdviceContent({ report, unit, large = false }: { report: ComfortReport; unit: 'celsius' | 'fahrenheit'; large?: boolean }) {
  if (!report.outdoor || report.rooms.length === 0) {
    return (
      <EmptyState
        title="Conseil indisponible"
        description={
          <>
            {report.reason ?? 'Données insuffisantes.'}{' '}
            {!large && (
              <Link to="/settings?tab=general" className="text-accent hover:underline">
                Configurer
              </Link>
            )}
          </>
        }
      />
    );
  }
  const o = report.outdoor;
  return (
    <div className="flex flex-col gap-3">
      <p className={cn('text-ink-2', large ? 'text-base' : 'text-sm')}>
        Dehors ({o.source === 'sensor' ? 'capteur' : 'météo'}) : <span className="text-ink tabular">{describeAir(o.air, unit)}</span>
        {o.raining && ' · pluie'}
      </p>
      <ul className="flex flex-col gap-3">
        {report.rooms.map((r) => {
          const style = verdictStyles[r.advice.verdict];
          const Icon = style.icon;
          return (
            <li key={r.device_id} className="flex flex-col gap-1.5 border-b border-line pb-3 last:border-0 last:pb-0">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className={cn('font-medium text-ink', large ? 'text-lg' : 'text-sm')}>{r.room_name ?? r.name}</span>
                <Badge tone={style.tone} className={large ? 'px-3 py-1 text-sm' : undefined}>
                  <Icon className="size-3.5" aria-hidden />
                  {r.advice.summary}
                </Badge>
              </div>
              <p className="text-xs text-muted tabular">
                {describeAir(r.indoor, unit)}
                {r.indoor.dew_point !== null && ` · point de rosée ${formatTemperature(r.indoor.dew_point, unit)}`}
              </p>
              {(r.advice.pros.length > 0 || r.advice.cons.length > 0) && (
                <ul className={cn('flex flex-col gap-0.5', large ? 'text-sm' : 'text-xs')}>
                  {r.advice.pros.map((p) => (
                    <li key={p} className="flex items-start gap-1.5 text-ink-2">
                      <Check className="mt-0.5 size-3.5 shrink-0 text-good" aria-label="Pour" />
                      {p}
                    </li>
                  ))}
                  {r.advice.cons.map((c) => (
                    <li key={c} className="flex items-start gap-1.5 text-ink-2">
                      <X className="mt-0.5 size-3.5 shrink-0 text-critical" aria-label="Contre" />
                      {c}
                    </li>
                  ))}
                </ul>
              )}
            </li>
          );
        })}
      </ul>
      {!large && (
        <p className="text-xs text-muted">
          Confort visé : {formatNumber(report.settings.temperature_min, 0)}–{formatNumber(report.settings.temperature_max, 0)} °C, {formatNumber(report.settings.humidity_min, 0)}–
          {formatNumber(report.settings.humidity_max, 0)} % d'humidité. Comparaison en humidité absolue.
        </p>
      )}
    </div>
  );
}
