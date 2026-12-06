import { useQuery } from '@tanstack/react-query';
import { Flame, ShieldCheck } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { HistoryChart, type ChartSeries, type HistoryRange } from '@/features/sensors/HistoryChart';
import { CustomRangeFields, RangePresets } from '@/features/sensors/RangePicker';
import { SensorCard } from '@/features/sensors/SensorCard';
import { isSmokeAlarm } from '@/lib/format';
import { cn } from '@/lib/cn';
import type { SensorView } from '@/types/api';

/** Un détecteur de fumée est un capteur qui remonte une mesure « fumée » (ex. Shelly Plus Smoke). */
const isSmokeDetector = (s: SensorView) => s.readings.some((r) => r.kind === 'smoke');

export function SmokeDetectorsPage() {
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors, refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const [range, setRange] = useState<HistoryRange>('7d');

  const detectors = useMemo(() => (sensors.data ?? []).filter(isSmokeDetector), [sensors.data]);
  const alarms = detectors.filter((s) => s.readings.some(isSmokeAlarm));
  const series: ChartSeries[] = useMemo(() => detectors.map((s, i) => ({ id: s.device_id, label: s.room_name ?? s.name, colorIndex: i })), [detectors]);
  const withBattery = detectors.some((s) => s.readings.some((r) => r.kind === 'battery'));

  return (
    <>
      <PageHeader title="Détecteurs de fumée" description="État de chaque détecteur, niveau de batterie et dernières nouvelles reçues" />
      {sensors.isLoading && <LoadingState rows={2} />}
      {sensors.isError && <ErrorState error={sensors.error} onRetry={() => void sensors.refetch()} />}
      {sensors.data && detectors.length === 0 && (
        <NotConfigured
          description="Aucun détecteur de fumée n'est encore connu."
          steps={[
            'Ajoutez un équipement de type « Capteur » (ex. Shelly Plus Smoke) dans Pièces et équipements.',
            'Associez-lui son topic MQTT : la mesure « Fumée » est reconnue automatiquement.',
          ]}
          link={{ to: '/rooms', label: 'Pièces et équipements' }}
        />
      )}
      {detectors.length > 0 && (
        <div className="flex flex-col gap-5">
          <p
            role={alarms.length > 0 ? 'alert' : 'status'}
            className={cn(
              'flex items-center gap-3 rounded-xl border px-4 py-3 text-sm font-medium',
              alarms.length > 0 ? 'border-critical bg-critical-soft text-critical' : 'border-line bg-surface-2 text-ink',
            )}
          >
            {alarms.length > 0 ? <Flame className="size-5 shrink-0" aria-hidden /> : <ShieldCheck className="size-5 shrink-0 text-accent" aria-hidden />}
            {alarms.length > 0
              ? `Fumée détectée : ${alarms.map((s) => s.room_name ?? s.name).join(', ')}`
              : `Aucune fumée détectée — ${detectors.length} détecteur${detectors.length > 1 ? 's' : ''} surveillé${detectors.length > 1 ? 's' : ''}`}
          </p>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3 3xl:grid-cols-4 4xl:grid-cols-6">
            {detectors.map((s) => (
              <SensorCard key={s.device_id} sensor={s} temperatureUnit={settings.data?.general?.temperature_unit ?? 'celsius'} showHumidity={false} />
            ))}
          </div>

          {withBattery && (
            <Card>
              <CardHeader
                title="Batterie"
                description="Niveau de batterie de chaque détecteur ; pensez à la remplacer avant qu'elle ne soit vide."
                actions={<RangePresets value={range} onChange={setRange} />}
              />
              <CardBody className="flex flex-col gap-4">
                {typeof range !== 'string' && <CustomRangeFields value={range} onChange={setRange} />}
                <HistoryChart kind="battery" range={range} series={series} temperatureUnit="celsius" onRangeChange={setRange} />
              </CardBody>
            </Card>
          )}
          <p className="text-xs text-muted">
            Un détecteur sur batterie ne se réveille qu'à intervalles longs : l'absence de message est signalée au-delà du délai configuré (
            <Link to="/rooms" className="text-accent hover:underline">
              Pièces et équipements
            </Link>
            ). Une alerte « Fumée détectée » se règle dans{' '}
            <Link to="/alerts" className="text-accent hover:underline">
              Alertes et événements
            </Link>
            .
          </p>
        </div>
      )}
    </>
  );
}
