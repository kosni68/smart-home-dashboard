import { ArrowDown, ArrowDownRight, ArrowRight, ArrowUp, ArrowUpRight, Flame, Info } from 'lucide-react';
import { LiveFlash, LiveValue } from '@/components/LiveValue';
import { RingGauge, type GaugeTone } from '@/components/RingGauge';
import { StatusBadge, TimeAgo, sensorHealthStatus } from '@/components/status';
import { Card } from '@/components/ui/card';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatDuration, formatNumber, formatReading, formatTemperature, formatTime, freshnessOf, isSmokeAlarm, kindLabel, liveHealth } from '@/lib/format';
import type { ComfortSettings, Extremes, Reading, SensorView } from '@/types/api';
import { Sparkline } from './Sparkline';
import { trendOf, withLatest, type SparkPoint, type Trend } from './sparklines';

type Unit = 'celsius' | 'fahrenheit';

/** Écart de température en °C converti dans l'unité affichée (sans le décalage de 32 °F). */
export function formatTemperatureDelta(delta: number, unit: Unit = 'celsius'): string {
  const d = unit === 'fahrenheit' ? (delta * 9) / 5 : delta;
  return `${d > 0 ? '+' : d < 0 ? '−' : '±'}${formatNumber(Math.abs(d), 1)} ${unit === 'fahrenheit' ? '°F' : '°C'}`;
}

/** Variation de température sous laquelle elle est dite stable (°C sur environ 1 h). */
const TREND_THRESHOLD = 0.3;

function TrendMark({ trend, unit }: { trend: Trend; unit: Unit }) {
  const minutes = Math.round(trend.spanMs / 60_000);
  const span = minutes >= 55 ? 'en 1 h' : `en ${minutes} min`;
  const delta = formatTemperatureDelta(trend.delta, unit);
  const { icon: Icon, text, className } =
    trend.direction === 'up'
      ? { icon: ArrowUpRight, text: `En hausse : ${delta} ${span}`, className: 'text-serious' }
      : trend.direction === 'down'
        ? { icon: ArrowDownRight, text: `En baisse : ${delta} ${span}`, className: 'text-accent' }
        : { icon: ArrowRight, text: `Stable : ${delta} ${span}`, className: 'text-muted' };
  return (
    <span className={cn('inline-flex items-center gap-0.5 text-xs font-medium tabular', className)} title={text} aria-label={text}>
      <Icon className="size-4" aria-hidden />
      {trend.direction !== 'flat' && <span aria-hidden>{delta}</span>}
    </span>
  );
}

function humidityTone(value: number, comfort?: ComfortSettings): GaugeTone {
  if (!comfort) return 'accent';
  return value >= comfort.humidity_min && value <= comfort.humidity_max ? 'good' : 'warning';
}

function batteryTone(value: number): GaugeTone {
  return value >= 50 ? 'good' : value >= 20 ? 'warning' : 'critical';
}

/** Humidité et batterie en jauges circulaires : la valeur au centre, le nom de la mesure dessous. */
function ReadingGauges({ humidity, battery, comfort, small }: { humidity?: Reading; battery?: Reading; comfort?: ComfortSettings; small: boolean }) {
  if (!humidity && !battery) return null;
  const size = small ? 'sm' : 'md';
  return (
    <div className="ml-auto flex items-start gap-2.5">
      {humidity && (
        <RingGauge
          value={humidity.value}
          tone={humidityTone(humidity.value, comfort)}
          band={comfort ? { min: comfort.humidity_min, max: comfort.humidity_max } : undefined}
          label={`Humidité relative ${formatReading(humidity)}`}
          caption="Humidité"
          size={size}
        >
          {formatReading(humidity)}
        </RingGauge>
      )}
      {battery && (
        <RingGauge value={battery.value} tone={batteryTone(battery.value)} label={`Batterie ${formatReading(battery)}`} caption="Batterie" size={size}>
          {formatReading(battery)}
        </RingGauge>
      )}
    </div>
  );
}

export function SensorCard({
  sensor,
  temperatureUnit = 'celsius',
  showHumidity = true,
  compact = false,
  extremes,
  history,
  comfort,
}: {
  sensor: SensorView;
  temperatureUnit?: Unit;
  showHumidity?: boolean;
  compact?: boolean;
  /** Minimum et maximum de température de la journée. */
  extremes?: Extremes;
  /** Températures des dernières 24 h (mini-courbe et tendance). */
  history?: SparkPoint[];
  /** Plages de confort (fond de la mini-courbe, couleur de la jauge d'humidité). */
  comfort?: ComfortSettings;
}) {
  const now = useNow();
  const temperature = sensor.readings.find((r) => r.kind === 'temperature');
  const humidity = sensor.readings.find((r) => r.kind === 'humidity');
  const battery = sensor.readings.find((r) => r.kind === 'battery');
  const others = sensor.readings.filter((r) => !['temperature', 'humidity', 'battery'].includes(r.kind));
  const smoke = sensor.readings.find((r) => r.kind === 'smoke');
  // Une alarme passe avant tout et reste affichée même si le détecteur s'est tu depuis.
  const smokeAlarm = smoke !== undefined && isSmokeAlarm(smoke);
  const primary = (smokeAlarm ? smoke : undefined) ?? temperature ?? others[0];
  const latest = sensor.last_update ?? primary?.ts ?? null;
  const freshness = freshnessOf(latest, primary?.ts_source, now, sensor.stale_after_seconds, sensor.offline_after_seconds);
  const health = liveHealth(sensor.health, freshness);
  const lastError = sensor.bindings.find((b) => b.last_error && (!b.last_valid_at || (b.last_error_at ?? '') > b.last_valid_at));
  const dimmed = !smokeAlarm && (health === 'offline' || health === 'stale');
  const spark = temperature ? withLatest(history, { ts: temperature.ts, value: temperature.value }) : [];
  const trend = temperature && !dimmed ? trendOf(spark, TREND_THRESHOLD) : null;
  const sparkValues = spark.map((p) => p.v);

  return (
    <Card
      className={cn('relative flex flex-col gap-3 p-4 animate-fade-in', smokeAlarm && 'border-critical bg-critical-soft')}
      data-testid={`sensor-${sensor.device_id}`}
    >
      <LiveFlash value={smokeAlarm ? undefined : primary?.value} />
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <h3 className="truncate text-sm font-semibold text-ink">{sensor.room_name ?? sensor.name}</h3>
          {sensor.room_name && <p className="truncate text-xs text-muted">{sensor.name}</p>}
        </div>
        <StatusBadge def={sensorHealthStatus(health)} />
      </div>

      {primary ? (
        <div className={cn('flex flex-wrap items-center gap-x-3 gap-y-2', dimmed && 'opacity-60')}>
          <p
            className={cn(
              'inline-flex items-center gap-2 font-semibold tracking-tight whitespace-nowrap',
              smokeAlarm ? 'text-critical' : 'text-ink',
              primary.kind === 'smoke' ? 'text-2xl' : compact ? 'text-3xl' : 'text-4xl',
            )}
            role={smokeAlarm ? 'alert' : undefined}
            aria-label={`${kindLabel(primary.kind)} ${formatReading(primary, temperatureUnit)}`}
          >
            {smokeAlarm && <Flame className="size-6 shrink-0" aria-hidden />}
            <LiveValue value={primary.value}>{formatReading(primary, temperatureUnit)}</LiveValue>
          </p>
          {trend && primary === temperature && <TrendMark trend={trend} unit={temperatureUnit} />}
          <ReadingGauges humidity={showHumidity ? humidity : undefined} battery={battery} comfort={comfort} small={compact} />
        </div>
      ) : (
        <p className="text-sm text-ink-2">
          Aucune mesure reçue — surveillance depuis {formatDuration((now - new Date(sensor.monitoring_since).getTime()) / 1000)}.
        </p>
      )}

      {primary === temperature && spark.length >= 2 && (
        <Sparkline
          points={spark}
          band={comfort ? { min: comfort.temperature_min, max: comfort.temperature_max } : undefined}
          label={`Température des dernières 24 h : de ${formatTemperature(Math.min(...sparkValues), temperatureUnit)} à ${formatTemperature(Math.max(...sparkValues), temperatureUnit)}`}
          className={cn(dimmed && 'opacity-60')}
        />
      )}

      {extremes && temperature && extremes.count > 1 && (
        <p className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-ink-2" aria-label="Minimum et maximum du jour">
          <span className="text-muted">Aujourd'hui</span>
          <span className="inline-flex items-center gap-0.5" title={`Minimum à ${formatTime(extremes.min_ts)}`}>
            <ArrowDown className="size-3 text-accent" aria-hidden />
            <span className="text-ink tabular">{formatTemperature(extremes.min, temperatureUnit)}</span>
            <span className="text-muted">({formatTime(extremes.min_ts)})</span>
          </span>
          <span className="inline-flex items-center gap-0.5" title={`Maximum à ${formatTime(extremes.max_ts)}`}>
            <ArrowUp className="size-3 text-serious" aria-hidden />
            <span className="text-ink tabular">{formatTemperature(extremes.max, temperatureUnit)}</span>
            <span className="text-muted">({formatTime(extremes.max_ts)})</span>
          </span>
        </p>
      )}

      {!compact && others.length > 0 && primary !== others[0] && (
        <ul className="flex flex-wrap gap-x-3 gap-y-1 text-xs text-ink-2">
          {others.map((r) => (
            <li key={r.kind}>
              {kindLabel(r.kind)} : <span className="text-ink tabular">{formatReading(r, temperatureUnit)}</span>
            </li>
          ))}
        </ul>
      )}

      <div className="mt-auto flex flex-col gap-1 text-xs text-muted">
        {latest ? (
          <span>
            Dernière mesure <TimeAgo iso={latest} />
          </span>
        ) : (
          <span>Aucun message reçu sur {sensor.bindings.map((b) => b.filter).join(', ') || 'aucun topic'}</span>
        )}
        {primary?.ts_source === 'retained_undated' && (
          <span className="inline-flex items-center gap-1">
            <Info className="size-3" aria-hidden /> Valeur retenue par le broker : date réelle inconnue
          </span>
        )}
        {lastError && !compact && <span className="text-critical">Dernier message invalide : {lastError.last_error}</span>}
      </div>
    </Card>
  );
}
