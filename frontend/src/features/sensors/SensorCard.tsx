import { BatteryMedium, Droplets, Info } from 'lucide-react';
import { StatusBadge, TimeAgo, sensorHealthStatus } from '@/components/status';
import { Card } from '@/components/ui/card';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatDuration, formatReading, freshnessOf, kindLabel, liveHealth } from '@/lib/format';
import type { SensorView } from '@/types/api';

export function SensorCard({
  sensor,
  temperatureUnit = 'celsius',
  showHumidity = true,
  compact = false,
}: {
  sensor: SensorView;
  temperatureUnit?: 'celsius' | 'fahrenheit';
  showHumidity?: boolean;
  compact?: boolean;
}) {
  const now = useNow();
  const temperature = sensor.readings.find((r) => r.kind === 'temperature');
  const humidity = sensor.readings.find((r) => r.kind === 'humidity');
  const battery = sensor.readings.find((r) => r.kind === 'battery');
  const others = sensor.readings.filter((r) => !['temperature', 'humidity', 'battery'].includes(r.kind));
  const primary = temperature ?? others[0];
  const latest = sensor.last_update ?? primary?.ts ?? null;
  const freshness = freshnessOf(latest, primary?.ts_source, now, sensor.stale_after_seconds, sensor.offline_after_seconds);
  const health = liveHealth(sensor.health, freshness);
  const lastError = sensor.bindings.find((b) => b.last_error && (!b.last_valid_at || (b.last_error_at ?? '') > b.last_valid_at));
  const dimmed = health === 'offline' || health === 'stale';

  return (
    <Card className="flex flex-col gap-3 p-4 animate-fade-in" data-testid={`sensor-${sensor.device_id}`}>
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <h3 className="truncate text-sm font-semibold text-ink">{sensor.room_name ?? sensor.name}</h3>
          {sensor.room_name && <p className="truncate text-xs text-muted">{sensor.name}</p>}
        </div>
        <StatusBadge def={sensorHealthStatus(health)} />
      </div>

      {primary ? (
        <div className={cn('flex items-end gap-4', dimmed && 'opacity-60')}>
          <p className={cn('font-semibold tracking-tight text-ink', compact ? 'text-3xl' : 'text-4xl')} aria-label={`${kindLabel(primary.kind)} ${formatReading(primary, temperatureUnit)}`}>
            {formatReading(primary, temperatureUnit)}
          </p>
          <div className="mb-1 flex flex-col gap-0.5 text-sm text-ink-2">
            {showHumidity && humidity && (
              <span className="inline-flex items-center gap-1" title="Humidité relative">
                <Droplets className="size-3.5" aria-hidden />
                {formatReading(humidity)}
              </span>
            )}
            {battery && (
              <span className="inline-flex items-center gap-1" title="Batterie">
                <BatteryMedium className="size-3.5" aria-hidden />
                {formatReading(battery)}
              </span>
            )}
          </div>
        </div>
      ) : (
        <p className="text-sm text-ink-2">
          Aucune mesure reçue — surveillance depuis {formatDuration((now - new Date(sensor.monitoring_since).getTime()) / 1000)}.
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
