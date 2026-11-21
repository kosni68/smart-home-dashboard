import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Select } from '@/components/ui/form';
import { ComfortInsightsPanel } from '@/features/comfort/ComfortInsights';
import { HistoryChart, type ChartSeries, type ComfortBand, type HistoryRange } from '@/features/sensors/HistoryChart';
import { CustomRangeFields, RangePresets } from '@/features/sensors/RangePicker';
import { SensorCard } from '@/features/sensors/SensorCard';
import { useSparklines } from '@/features/sensors/sparklines';
import { kindLabel } from '@/lib/format';

export function TemperaturesPage() {
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors, refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const extremes = useQuery({ queryKey: keys.extremes('temperature'), queryFn: () => api.extremes('temperature'), staleTime: 60_000, refetchInterval: 300_000 });
  const [range, setRange] = useState<HistoryRange>('24h');
  const [kind, setKind] = useState('temperature');
  const [room, setRoom] = useState('all');

  const all = useMemo(() => sensors.data ?? [], [sensors.data]);
  const kinds = useMemo(() => {
    const set = new Set<string>(['temperature']);
    all.forEach((s) => s.readings.forEach((r) => set.add(r.kind)));
    return [...set];
  }, [all]);
  const rooms = useMemo(() => [...new Map(all.filter((s) => s.room_id).map((s) => [s.room_id!, s.room_name ?? ''])).entries()], [all]);
  const visible = useMemo(() => all.filter((s) => room === 'all' || s.room_id === room), [all, room]);
  const sparklines = useSparklines('temperature', all.filter((s) => s.readings.some((r) => r.kind === 'temperature')).map((s) => s.device_id));
  // La couleur suit l'entité (rang dans la liste complète), pas sa position filtrée.
  const series: ChartSeries[] = useMemo(
    () =>
      visible.map((s) => ({
        id: s.device_id,
        label: s.room_name ?? s.name,
        colorIndex: all.findIndex((x) => x.device_id === s.device_id),
      })),
    [all, visible],
  );
  const unit = settings.data?.general?.temperature_unit ?? 'celsius';
  const comfort = settings.data?.comfort;
  const comfortBand: ComfortBand | undefined =
    comfort && kind === 'temperature'
      ? { min: comfort.temperature_min, max: comfort.temperature_max }
      : comfort && kind === 'humidity'
        ? { min: comfort.humidity_min, max: comfort.humidity_max }
        : undefined;

  return (
    <>
      <PageHeader title="Températures" description="Mesures actuelles, fraîcheur des données et historique des capteurs" />
      {sensors.isLoading && <LoadingState rows={3} />}
      {sensors.isError && <ErrorState error={sensors.error} onRetry={() => void sensors.refetch()} />}
      {sensors.data && all.length === 0 && (
        <NotConfigured
          description="Aucun capteur n'est configuré."
          steps={['Ajoutez un équipement de type « Capteur » dans Pièces et équipements.', 'Associez-lui un topic MQTT et un décodage.']}
          link={{ to: '/rooms', label: 'Pièces et équipements' }}
        />
      )}
      {all.length > 0 && (
        <div className="flex flex-col gap-5">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3 3xl:grid-cols-4 4xl:grid-cols-6">
            {visible.map((s) => (
              <SensorCard
                key={s.device_id}
                sensor={s}
                temperatureUnit={unit}
                showHumidity={settings.data?.general?.show_humidity ?? true}
                extremes={extremes.data?.items.find((e) => e.device_id === s.device_id)}
                history={sparklines.get(s.device_id)}
                comfort={comfort}
              />
            ))}
          </div>

          <Card>
            <CardHeader
              title="Nuit et humidité"
              description="Résumé de la dernière nuit et risque de moisissure par pièce, d'après les plages de confort (Configuration › Confort)."
            />
            <CardBody className="@container">
              <ComfortInsightsPanel unit={unit} />
            </CardBody>
          </Card>

          <Card>
            <CardHeader
              title={`Historique — ${kindLabel(kind)}`}
              description="Survolez la courbe pour lire les valeurs ; cliquez sur un capteur de la légende pour masquer ou afficher sa courbe."
              actions={
                <div className="flex flex-wrap items-center gap-2">
                  <RangePresets value={range} onChange={setRange} />
                  <Select aria-label="Type de mesure" value={kind} onChange={(e) => setKind(e.target.value)} className="h-9 w-40">
                    {kinds.map((k) => (
                      <option key={k} value={k}>
                        {kindLabel(k)}
                      </option>
                    ))}
                  </Select>
                  <Select aria-label="Pièce" value={room} onChange={(e) => setRoom(e.target.value)} className="h-9 w-48">
                    <option value="all">Toutes les pièces</option>
                    {rooms.map(([id, name]) => (
                      <option key={id} value={id}>
                        {name}
                      </option>
                    ))}
                  </Select>
                </div>
              }
            />
            <CardBody className="flex flex-col gap-4">
              {typeof range !== 'string' && <CustomRangeFields value={range} onChange={setRange} />}
              <HistoryChart kind={kind} range={range} series={series} temperatureUnit={unit} comfort={comfortBand} onRangeChange={setRange} />
            </CardBody>
          </Card>
          <p className="text-xs text-muted">
            Seuils de fraîcheur configurables par liaison MQTT (
            <Link to="/rooms" className="text-accent hover:underline">
              Pièces et équipements
            </Link>
            ). Une absence de message n'est signalée qu'au-delà du délai configuré, adapté à la fréquence d'émission du capteur.
          </p>
        </div>
      )}
    </>
  );
}
