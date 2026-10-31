import { useQuery } from '@tanstack/react-query';
import { Droplet, Moon } from 'lucide-react';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Badge, type Tone } from '@/components/ui/badge';
import { formatDuration, formatNumber, formatTemperature } from '@/lib/format';
import type { ComfortInsights, ComfortSettings, MoldRisk, RiskLevel, RoomInsight, SeriesStats } from '@/types/api';

type Unit = 'celsius' | 'fahrenheit';

const riskLabels: Record<RiskLevel, { label: string; tone: Tone }> = {
  low: { label: 'Risque faible', tone: 'good' },
  moderate: { label: 'Risque modéré', tone: 'warning' },
  high: { label: 'Risque élevé', tone: 'critical' },
};

/** « Nuit du 26 au 27 octobre, 20:00 → 07:00 ». */
export function describeNight(night: ComfortInsights['night']): string {
  const from = new Date(night.from);
  const to = new Date(night.to);
  const time = (d: Date) => d.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });
  const sameDay = from.toDateString() === to.toDateString();
  const day = (d: Date, month: boolean) => d.toLocaleDateString('fr-FR', month ? { day: 'numeric', month: 'long' } : { day: 'numeric' });
  const dates = sameDay ? `Le ${day(to, true)}` : `Nuit du ${day(from, from.getMonth() !== to.getMonth())} au ${day(to, true)}`;
  return `${dates}, ${time(from)} → ${time(to)}`;
}

/** Barre de répartition du temps : sous la plage, dans la plage, au-dessus. */
function ComfortBar({ stats, label }: { stats: SeriesStats; label: string }) {
  const total = Math.max(1, stats.covered_seconds);
  const below = (stats.below_seconds / total) * 100;
  const above = (stats.above_seconds / total) * 100;
  return (
    <div
      className="flex h-2 overflow-hidden rounded-full bg-good/70"
      role="img"
      aria-label={`${label} : ${formatNumber(below, 0)} % du temps sous la plage, ${formatNumber(above, 0)} % au-dessus`}
    >
      <div className="h-full bg-accent" style={{ width: `${below}%` }} />
      <div className="h-full flex-1" />
      <div className="h-full bg-serious" style={{ width: `${above}%` }} />
    </div>
  );
}

function NightBlock({ room, settings, windowSeconds, unit }: { room: RoomInsight; settings: ComfortSettings; windowSeconds: number; unit: Unit }) {
  const t = room.night.temperature;
  const h = room.night.humidity;
  if (!t && !h) return <p className="text-sm text-muted">Aucune mesure cette nuit-là.</p>;
  return (
    <div className="flex flex-col gap-2 text-sm">
      {t && (
        <>
          <p className="text-ink">
            <span className="text-lg font-semibold tabular">{formatTemperature(t.avg, unit)}</span>
            <span className="text-ink-2"> en moyenne · </span>
            <span className="tabular">
              {formatTemperature(t.min, unit)} → {formatTemperature(t.max, unit)}
            </span>
          </p>
          <ComfortBar stats={t} label="Température" />
          <p className="text-xs text-ink-2">
            {t.below_seconds > 0 ? `${formatDuration(t.below_seconds)} sous ${formatTemperature(settings.temperature_min, unit)}` : `Jamais sous ${formatTemperature(settings.temperature_min, unit)}`}
            {' · '}
            {t.above_seconds > 0 ? `${formatDuration(t.above_seconds)} au-dessus de ${formatTemperature(settings.temperature_max, unit)}` : `jamais au-dessus de ${formatTemperature(settings.temperature_max, unit)}`}
          </p>
          {t.covered_seconds < windowSeconds * 0.8 && (
            <p className="text-xs text-warning">Mesures sur {formatDuration(t.covered_seconds)} seulement ({formatDuration(windowSeconds)} de nuit).</p>
          )}
        </>
      )}
      {h && (
        <p className="inline-flex items-center gap-1 text-xs text-ink-2">
          <Droplet className="size-3.5" aria-hidden />
          Humidité moyenne {formatNumber(h.avg, 0)} % ({formatNumber(h.min, 0)} → {formatNumber(h.max, 0)} %)
        </p>
      )}
    </div>
  );
}

function MoldBlock({ mold }: { mold: MoldRisk }) {
  return (
    <div className="flex flex-col gap-1.5 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-ink-2">Moisissures</span>
        {mold.level ? <Badge tone={riskLabels[mold.level].tone}>{riskLabels[mold.level].label}</Badge> : <Badge>Données insuffisantes</Badge>}
      </div>
      <ul className="flex flex-col gap-0.5 text-xs text-ink-2">
        {mold.avg_humidity_7d !== null && (
          <li>
            7 jours : {formatNumber(mold.avg_humidity_7d, 0)} % en moyenne, {formatDuration((mold.humid_hours_7d ?? 0) * 3600)} au-dessus de 70 %
          </li>
        )}
        {mold.avg_humidity_7d === null && <li>Moins de 24 h d’humidité mesurée sur 7 jours.</li>}
        {mold.cold_spot_humidity !== null && <li>Points froids (ponts thermiques) : ≈ {formatNumber(mold.cold_spot_humidity, 0)} % estimés</li>}
        {mold.reasons.map((r) => (
          <li key={r} className="text-ink">
            {r}
          </li>
        ))}
      </ul>
    </div>
  );
}

export function RoomInsightCard({ room, insights, unit }: { room: RoomInsight; insights: ComfortInsights; unit: Unit }) {
  const windowSeconds = (new Date(insights.night.to).getTime() - new Date(insights.night.from).getTime()) / 1000;
  return (
    <article className="flex flex-col gap-3 rounded-xl border border-line p-3" aria-label={room.room_name ?? room.name}>
      <h3 className="text-sm font-semibold text-ink">{room.room_name ?? room.name}</h3>
      <NightBlock room={room} settings={insights.settings} windowSeconds={windowSeconds} unit={unit} />
      <div className="border-t border-line pt-2">
        <MoldBlock mold={room.mold} />
      </div>
    </article>
  );
}

/** Résumé de la dernière nuit et risque de moisissure, pièce par pièce. */
export function ComfortInsightsPanel({ unit }: { unit: Unit }) {
  const insights = useQuery({ queryKey: keys.comfortInsights, queryFn: api.comfortInsights, staleTime: 300_000, refetchInterval: 600_000 });
  if (insights.isLoading) return <LoadingState rows={2} />;
  if (insights.isError) return <ErrorState error={insights.error} onRetry={() => void insights.refetch()} />;
  const data = insights.data;
  if (!data || data.rooms.length === 0) {
    return <EmptyState icon={<Moon className="size-6" />} title="Aucune pièce mesurée" description="Les capteurs intérieurs de température ou d'humidité apparaîtront ici." />;
  }
  return (
    <div className="flex flex-col gap-3">
      <p className="inline-flex items-center gap-1.5 text-sm text-ink-2">
        <Moon className="size-4" aria-hidden />
        {describeNight(data.night)}
      </p>
      <div className="grid grid-cols-1 gap-3 @xl:grid-cols-2 @4xl:grid-cols-3 @7xl:grid-cols-4 @[100rem]:grid-cols-5 @[120rem]:grid-cols-6">
        {data.rooms.map((room) => (
          <RoomInsightCard key={room.device_id} room={room} insights={data} unit={unit} />
        ))}
      </div>
    </div>
  );
}
