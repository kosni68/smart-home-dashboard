import { Baby, Droplets, Thermometer } from 'lucide-react';
import { Link } from 'react-router';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatDuration, formatNumber, formatTemperature } from '@/lib/format';
import type { BabyphoneSettings, BabyphoneSound, BabyphoneView, BabyphoneZone, SensorView } from '@/types/api';
import { METER_MAX_DB, METER_MIN_DB, describeMonitoring, meterPercent } from './babyphone';

/** Indicateur du niveau sonore de la chambre, avec le seuil de détection. */
export function SoundMeter({ sound, threshold, large = false }: { sound: BabyphoneSound; threshold: number; large?: boolean }) {
  const level = sound.listening ? sound.level_db : null;
  const loud = level !== null && level >= threshold;
  return (
    <div className="flex flex-col gap-1">
      <div
        role="meter"
        aria-label="Niveau sonore de la chambre"
        aria-valuemin={METER_MIN_DB}
        aria-valuemax={METER_MAX_DB}
        aria-valuenow={Math.max(METER_MIN_DB, Math.min(METER_MAX_DB, level ?? METER_MIN_DB))}
        aria-valuetext={level === null ? 'aucune mesure' : `${Math.round(level)} dB`}
        className={cn('relative overflow-hidden rounded-full bg-surface-2', large ? 'h-4' : 'h-2.5')}
      >
        <div
          className={cn('h-full rounded-full transition-[width] duration-300', sound.noise ? 'bg-critical' : loud ? 'bg-warning' : 'bg-good')}
          style={{ width: `${meterPercent(level)}%` }}
        />
        <span aria-hidden className="absolute inset-y-0 w-0.5 bg-ink/60" style={{ left: `${meterPercent(threshold)}%` }} />
      </div>
      <div className="flex justify-between gap-2 text-xs text-muted tabular">
        <span>{level === null ? 'aucune mesure' : `${Math.round(level)} dB`}</span>
        <span>seuil {threshold} dB</span>
      </div>
    </div>
  );
}

/** État sonore en une ligne : calme, pleurs en cours, écoute interrompue. */
export function NoiseState({ sound, settings, large = false }: { sound: BabyphoneSound; settings: BabyphoneSettings; large?: boolean }) {
  const now = useNow(1000);
  const size = large ? 'text-2xl' : 'text-base';
  if (!settings.camera_id) return <p className={cn(size, 'font-semibold text-ink-2')}>Aucune caméra choisie</p>;
  if (!settings.sound_detection) return <p className={cn(size, 'font-semibold text-ink-2')}>Détection du son désactivée</p>;
  if (sound.error) {
    return (
      <p className={cn(size, 'font-semibold text-warning')}>
        Écoute interrompue <span className="block text-sm font-normal text-ink-2">{sound.error}</span>
      </p>
    );
  }
  if (!sound.listening) return <p className={cn(size, 'font-semibold text-ink-2')}>Connexion au son de la caméra…</p>;
  if (sound.noise) {
    const since = sound.noise_since ? (now - new Date(sound.noise_since).getTime()) / 1000 : 0;
    return (
      <p role="status" className={cn(size, 'font-semibold text-critical')}>
        Pleurs ou bruit {since >= 1 ? `depuis ${formatDuration(since)}` : 'en cours'}
      </p>
    );
  }
  return (
    <p role="status" className={cn(size, 'font-semibold text-good')}>
      Calme
      {sound.last_noise_at && (
        <span className="ml-2 text-sm font-normal text-ink-2">
          dernier bruit <TimeAgo iso={sound.last_noise_at} />
        </span>
      )}
    </p>
  );
}

const zoneLabel: Record<BabyphoneZone, string> = { ok: 'dans la plage', low: 'trop basse', high: 'trop haute' };

/** Température et humidité de la chambre, colorées selon les plages du babyphone. */
export function RoomClimate({
  sensor,
  settings,
  temperatureZone,
  humidityZone,
  unit,
  large = false,
}: {
  sensor: SensorView | undefined;
  settings: BabyphoneSettings;
  temperatureZone: BabyphoneZone;
  humidityZone: BabyphoneZone;
  unit: 'celsius' | 'fahrenheit';
  large?: boolean;
}) {
  if (!settings.sensor_device_id) return null;
  if (!sensor) return <p className="text-sm text-ink-2">Capteur de la chambre introuvable.</p>;
  const t = sensor.readings.find((r) => r.kind === 'temperature');
  const h = sensor.readings.find((r) => r.kind === 'humidity');
  const tone = (zone: BabyphoneZone) => (zone === 'ok' ? 'text-ink' : 'text-critical');
  return (
    <div className="flex flex-wrap items-end gap-x-6 gap-y-2">
      <span className="inline-flex items-center gap-1.5" title={`Température ${zoneLabel[temperatureZone]} (${settings.temperature_min} à ${settings.temperature_max} °C)`}>
        <Thermometer className={cn(large ? 'size-6' : 'size-4', 'text-ink-2')} aria-hidden />
        <span className={cn('font-semibold tabular', large ? 'text-4xl' : 'text-xl', tone(temperatureZone))}>{t ? formatTemperature(t.value, unit) : '—'}</span>
        {temperatureZone !== 'ok' && <Badge tone="critical">{zoneLabel[temperatureZone]}</Badge>}
      </span>
      {h && (
        <span className="inline-flex items-center gap-1.5" title={`Humidité ${zoneLabel[humidityZone]} (${settings.humidity_min} à ${settings.humidity_max} %)`}>
          <Droplets className={cn(large ? 'size-5' : 'size-4', 'text-ink-2')} aria-hidden />
          <span className={cn('tabular', large ? 'text-2xl' : 'text-base', tone(humidityZone))}>{formatNumber(h.value, 0)} %</span>
          {humidityZone !== 'ok' && <Badge tone="warning">{zoneLabel[humidityZone]}</Badge>}
        </span>
      )}
    </div>
  );
}

/** Bloc de la vue d'ensemble et du kiosque. */
export function BabyphoneCard({
  data,
  settings,
  sensor,
  unit,
}: {
  data: BabyphoneView | undefined;
  settings: BabyphoneSettings;
  sensor: SensorView | undefined;
  unit: 'celsius' | 'fahrenheit';
}) {
  return (
    <Card className={cn(data?.sound.noise && 'border-critical')}>
      <CardHeader
        title={settings.name}
        description={data ? describeMonitoring(data, settings) : undefined}
        icon={<Baby className="size-4" aria-hidden />}
        actions={
          <Link to="/babyphone" className="text-sm text-accent hover:underline">
            Voir et écouter →
          </Link>
        }
      />
      <CardBody className="flex flex-col gap-3">
        {data ? (
          <>
            <NoiseState sound={data.sound} settings={settings} />
            {settings.camera_id && settings.sound_detection && <SoundMeter sound={data.sound} threshold={settings.sound_threshold_db} />}
            <RoomClimate sensor={sensor} settings={settings} temperatureZone={data.temperature_zone} humidityZone={data.humidity_zone} unit={unit} />
          </>
        ) : (
          <p className="text-sm text-ink-2">Chargement…</p>
        )}
      </CardBody>
    </Card>
  );
}
