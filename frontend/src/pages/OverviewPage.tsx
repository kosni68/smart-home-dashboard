import { useState, type ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import { BellRing, Blinds, Check, CloudSun, Cpu, Flower2, LayoutGrid, ListChecks, Map as MapIcon, MonitorPlay, Moon, Plug, RefreshCw, RotateCcw, Thermometer, Video, Warehouse, Wind, Zap } from 'lucide-react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { StatusBadge, TimeAgo, cameraStatus, mqttStatus, sensorHealthStatus, severityStatus } from '@/components/status';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { CameraPlayer } from '@/features/cameras/CameraPlayer';
import { PollenNow } from '@/features/allergies/Pollen';
import { ComfortInsightsPanel } from '@/features/comfort/ComfortInsights';
import { VentilationAdvice } from '@/features/comfort/VentilationAdvice';
import { ShutterGroupControls, ShutterRow } from '@/features/devices/ShutterControls';
import { GateRow } from '@/features/devices/GateControls';
import { SwitchRow } from '@/features/devices/SwitchControls';
import { OverviewGrid } from '@/features/overview/OverviewGrid';
import { defaultOverviewLayout, loadOverviewLayout, saveOverviewLayout, type OverviewLayout, type WidgetId } from '@/features/overview/layout';
import { PlanCanvas, usePlanData } from '@/features/plan/FloorPlan';
import { SensorCard } from '@/features/sensors/SensorCard';
import { useAuth } from '@/hooks/useAuth';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatAgo, formatDateTime, formatNumber, formatTemperature, freshnessOf, liveHealth } from '@/lib/format';
import { hasPollenData } from '@/lib/pollen';
import { describeWeather } from '@/lib/weather';
import type { FloorPlan, Overview } from '@/types/api';

export function OverviewPage() {
  const overview = useQuery({ queryKey: keys.overview, queryFn: api.overview, refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const general = settings.data?.general;
  const [layout, setLayout] = useState<OverviewLayout>(loadOverviewLayout);
  const [editing, setEditing] = useState(false);
  const isDefault = JSON.stringify(layout) === JSON.stringify(defaultOverviewLayout);

  const updateLayout = (next: OverviewLayout) => {
    setLayout(next);
    saveOverviewLayout(next);
  };

  return (
    <>
      <PageHeader
        title="Vue d'ensemble"
        description={
          overview.data ? (
            <span>
              Dernière actualisation : <span title={formatDateTime(overview.data.server_time)}>{formatAgo(overview.data.server_time)}</span> · mises à jour en temps réel
            </span>
          ) : undefined
        }
        actions={
          editing ? (
            <>
              <Button size="sm" variant="ghost" onClick={() => updateLayout(defaultOverviewLayout)} disabled={isDefault}>
                <RotateCcw className="size-4" aria-hidden /> Disposition par défaut
              </Button>
              <Button size="sm" variant="primary" onClick={() => setEditing(false)}>
                <Check className="size-4" aria-hidden /> Terminer
              </Button>
            </>
          ) : (
            <>
              <Link to="/kiosk">
                <Button size="sm" variant="ghost">
                  <MonitorPlay className="size-4" aria-hidden /> Mode kiosque
                </Button>
              </Link>
              <Button size="sm" variant="ghost" onClick={() => setEditing(true)}>
                <LayoutGrid className="size-4" aria-hidden /> Personnaliser
              </Button>
              <Button size="sm" onClick={() => void overview.refetch()} loading={overview.isFetching}>
                <RefreshCw className="size-4" aria-hidden /> Actualiser
              </Button>
            </>
          )
        }
      />
      {editing && (
        <p role="status" className="mb-4 rounded-xl border border-accent/40 bg-accent-soft px-4 py-3 text-sm text-ink">
          <strong>Personnalisation :</strong> glissez un bloc par sa poignée pour le déplacer (au clavier : Espace, puis les flèches). Les boutons − et + changent sa
          largeur sur grand écran, l'œil le masque. La disposition est enregistrée sur cet appareil.
        </p>
      )}
      {overview.isLoading && <LoadingState rows={4} />}
      {overview.isError && <ErrorState error={overview.error} onRetry={() => void overview.refetch()} />}
      {overview.data && (
        <OverviewContent
          data={overview.data}
          unit={general?.temperature_unit ?? 'celsius'}
          showHumidity={general?.show_humidity ?? true}
          previews={general?.dashboard_camera_previews ?? 2}
          outdoorId={general?.outdoor_device_id ?? null}
          commandsEnabled={settings.data?.security?.device_commands_enabled ?? false}
          layout={layout}
          editing={editing}
          onLayoutChange={updateLayout}
        />
      )}
    </>
  );
}

function OverviewContent({
  data,
  unit,
  showHumidity,
  previews,
  outdoorId,
  commandsEnabled,
  layout,
  editing,
  onLayoutChange,
}: {
  data: Overview;
  unit: 'celsius' | 'fahrenheit';
  showHumidity: boolean;
  previews: number;
  outdoorId: string | null;
  commandsEnabled: boolean;
  layout: OverviewLayout;
  editing: boolean;
  onLayoutChange: (layout: OverviewLayout) => void;
}) {
  const now = useNow();
  const { isAdmin } = useAuth();
  const extremes = useQuery({ queryKey: keys.extremes('temperature'), queryFn: () => api.extremes('temperature'), staleTime: 60_000, refetchInterval: 300_000 });
  const shutters = useQuery({ queryKey: keys.shutters, queryFn: api.shutters, staleTime: 30_000 });
  const switches = useQuery({ queryKey: keys.switches, queryFn: api.switches, staleTime: 30_000 });
  const gates = useQuery({ queryKey: keys.gates, queryFn: api.gates, staleTime: 30_000 });
  const plans = useQuery({ queryKey: keys.floorPlans, queryFn: api.floorPlans, staleTime: 300_000 });
  const plan = plans.data?.find((p) => p.image_type);
  const healthOf = (s: Overview['sensors'][number]) =>
    liveHealth(s.health, freshnessOf(s.last_update, s.readings[0]?.ts_source, now, s.stale_after_seconds, s.offline_after_seconds));
  const available = data.sensors.filter((s) => healthOf(s) === 'ok').length;
  const outdoor = data.sensors.find((s) => s.device_id === outdoorId);
  const outdoorTemp = outdoor?.readings.find((r) => r.kind === 'temperature');
  const indoor = data.sensors.filter((s) => s.device_id !== outdoorId);
  const weather = data.weather.snapshot?.data.current;
  const pollen = data.weather.snapshot?.data.pollen;
  const cameras = data.cameras.filter((c) => c.enabled).slice(0, previews);

  const widgets: Record<WidgetId, ReactNode> = {
    'stat-outdoor': (
      <StatTile
        icon={<Thermometer className="size-4" aria-hidden />}
        label="Extérieur (capteur)"
        value={outdoorTemp ? formatTemperature(outdoorTemp.value, unit) : '—'}
        hint={outdoor ? (outdoorTemp ? <TimeAgo iso={outdoorTemp.ts} /> : 'aucune mesure reçue') : 'capteur extérieur non défini'}
      />
    ),
    'stat-weather': (
      <StatTile
        icon={<CloudSun className="size-4" aria-hidden />}
        label="Météo"
        value={weather?.temperature !== null && weather?.temperature !== undefined ? formatTemperature(weather.temperature, unit) : '—'}
        hint={
          data.weather.snapshot ? (
            <>
              {describeWeather(weather?.weather_code, weather?.is_day ?? true).label} · <TimeAgo iso={data.weather.snapshot.fetched_at} />
            </>
          ) : data.weather.configured ? (
            'en attente des premières données'
          ) : (
            'non configurée'
          )
        }
      />
    ),
    'stat-sensors': (
      <StatTile
        icon={<Cpu className="size-4" aria-hidden />}
        label="Capteurs à jour"
        value={`${available} / ${data.sensors.length}`}
        hint={
          <span className="inline-flex items-center gap-1.5">
            MQTT <StatusBadge def={mqttStatus(data.mqtt.state)} />
          </span>
        }
      />
    ),
    'stat-alerts': (
      <StatTile
        icon={<BellRing className="size-4" aria-hidden />}
        label="Alertes actives"
        value={String(data.active_alert_count)}
        hint={data.active_alert_count === 0 ? 'aucune alerte' : <Link to="/alerts" className="text-accent hover:underline">voir les alertes</Link>}
      />
    ),

    temperatures: (
      <section aria-labelledby="temps-title">
        <div className="mb-3 flex items-center justify-between">
          <h2 id="temps-title" className="text-base font-semibold text-ink">
            Températures des pièces
          </h2>
          <Link to="/temperatures" className="text-sm text-accent hover:underline">
            Historique →
          </Link>
        </div>
        {data.sensors.length === 0 ? (
          <NotConfigured description="Aucun capteur n'est configuré." link={{ to: '/rooms', label: 'Ajouter un capteur' }} />
        ) : (
          <div className="grid grid-cols-1 gap-3 @xl:grid-cols-2 @4xl:grid-cols-3 @7xl:grid-cols-4 @[100rem]:grid-cols-5 @[120rem]:grid-cols-6">
            {[...indoor, ...(outdoor ? [outdoor] : [])].map((s) => (
              <SensorCard
                key={s.device_id}
                sensor={s}
                temperatureUnit={unit}
                showHumidity={showHumidity}
                compact
                extremes={extremes.data?.items.find((e) => e.device_id === s.device_id)}
              />
            ))}
          </div>
        )}
      </section>
    ),

    plan: plan ? <OverviewPlan plan={plan} /> : null,

    ventilation:
      data.sensors.length > 0 ? (
        <Card>
          <CardHeader title="Aération" description="Faut-il ouvrir les fenêtres ? Comparaison de l'air intérieur et extérieur." icon={<Wind className="size-4" aria-hidden />} />
          <CardBody>
            <VentilationAdvice unit={unit} />
          </CardBody>
        </Card>
      ) : null,

    comfort:
      data.sensors.length > 0 ? (
        <Card>
          <CardHeader
            title="Nuit et humidité"
            description="Dernière nuit et risque de moisissure par pièce."
            icon={<Moon className="size-4" aria-hidden />}
            actions={
              <Link to="/temperatures" className="text-sm text-accent hover:underline">
                Historique →
              </Link>
            }
          />
          <CardBody className="@container">
            <ComfortInsightsPanel unit={unit} />
          </CardBody>
        </Card>
      ) : null,

    cameras: (
      <Card>
        <CardHeader
          title="Caméras"
          icon={<Video className="size-4" aria-hidden />}
          actions={
            <Link to="/cameras" className="text-sm text-accent hover:underline">
              Toutes les caméras →
            </Link>
          }
        />
        <CardBody>
          {data.cameras.length === 0 ? (
            <NotConfigured description="Aucune caméra configurée." link={{ to: '/settings?tab=cameras', label: 'Ajouter une caméra' }} />
          ) : previews === 0 ? (
            <ul className="flex flex-col gap-2">
              {data.cameras.map((c) => (
                <li key={c.id} className="flex items-center justify-between text-sm">
                  <span className="text-ink">{c.name}</span>
                  <StatusBadge def={cameraStatus(c.status.state)} />
                </li>
              ))}
            </ul>
          ) : (
            <div className={cn('grid grid-cols-1 gap-3', cameras.length > 1 && '@xl:grid-cols-2')}>
              {cameras.map((c) => (
                <CameraPlayer key={c.id} camera={c} useSubstream={cameras.length > 1} />
              ))}
            </div>
          )}
          {!data.gateway.reachable && data.gateway.enabled && data.gateway.last_check_at && (
            <p className="mt-3 text-sm text-critical">Passerelle vidéo injoignable : {data.gateway.last_error}</p>
          )}
        </CardBody>
      </Card>
    ),

    alerts: (
      <Card>
        <CardHeader title="Alertes actives" icon={<BellRing className="size-4" aria-hidden />} />
        <CardBody>
          {data.active_alerts.length === 0 ? (
            <EmptyState title="Aucune alerte active" />
          ) : (
            <ul className="flex flex-col gap-3">
              {data.active_alerts.map((a) => (
                <li key={a.id} className="flex flex-col gap-1 border-b border-line pb-3 last:border-0 last:pb-0">
                  <div className="flex items-center justify-between gap-2">
                    <StatusBadge def={severityStatus(a.severity)} />
                    <span className="text-xs text-muted">
                      <TimeAgo iso={a.started_at} />
                    </span>
                  </div>
                  <p className="text-sm text-ink">{a.message}</p>
                  {a.acknowledged_at && <p className="text-xs text-muted">Acquittée par {a.acknowledged_by}</p>}
                </li>
              ))}
            </ul>
          )}
        </CardBody>
      </Card>
    ),

    system: (
      <Card>
        <CardHeader title="Système" icon={<Cpu className="size-4" aria-hidden />} actions={<Link to="/health" className="text-sm text-accent hover:underline">Détails →</Link>} />
        <CardBody className="flex flex-col gap-3 text-sm">
          <Row label="Broker MQTT" value={<StatusBadge def={mqttStatus(data.mqtt.state)} />} />
          <Row label="Dernier message MQTT" value={<TimeAgo iso={data.mqtt.last_message_at} />} />
          <Row
            label="Passerelle vidéo"
            value={
              <StatusBadge
                def={
                  !data.gateway.enabled
                    ? { tone: 'neutral', icon: Video, label: 'Désactivée' }
                    : data.gateway.reachable
                      ? cameraStatus('online')
                      : data.gateway.last_check_at
                        ? cameraStatus('unreachable')
                        : cameraStatus('unknown')
                }
              />
            }
          />
          <Row label="Disponibilité des capteurs" value={`${available} / ${data.sensors.length} à jour`} />
          <ul className="flex flex-col gap-1.5">
            {data.sensors.map((s) => (
              <li key={s.device_id} className="flex items-center justify-between gap-2">
                <span className="truncate text-ink-2">{s.room_name ?? s.name}</span>
                <StatusBadge def={sensorHealthStatus(healthOf(s))} />
              </li>
            ))}
          </ul>
        </CardBody>
      </Card>
    ),

    weather: (
      <Card>
        <CardHeader title="Météo actuelle" icon={<CloudSun className="size-4" aria-hidden />} actions={<Link to="/weather" className="text-sm text-accent hover:underline">Prévisions →</Link>} />
        <CardBody>
          {!data.weather.configured || !data.weather.enabled ? (
            <NotConfigured description="Choisissez une localisation pour afficher la météo." link={{ to: '/settings?tab=weather', label: 'Configurer la météo' }} />
          ) : !weather ? (
            <EmptyState title="Météo en attente" description={data.weather.status.last_error ?? 'Première récupération en cours.'} />
          ) : (
            <WeatherMini data={data} unit={unit} />
          )}
        </CardBody>
      </Card>
    ),

    pollen: (
      <Card>
        <CardHeader title="Pollens" icon={<Flower2 className="size-4" aria-hidden />} actions={<Link to="/allergies" className="text-sm text-accent hover:underline">Journal →</Link>} />
        <CardBody>
          {!data.weather.configured || !data.weather.enabled ? (
            <NotConfigured description="Les pollens suivent la localisation du module météo." link={{ to: '/settings?tab=weather', label: 'Configurer la météo' }} />
          ) : !pollen ? (
            <EmptyState title="Pollens en attente" description={data.weather.status.pollen_error ?? 'Première récupération en cours.'} />
          ) : !hasPollenData(pollen.current) ? (
            <EmptyState title="Aucune donnée pollinique" description="Prévisions disponibles en Europe uniquement." />
          ) : (
            <PollenNow levels={pollen.current} compact />
          )}
        </CardBody>
      </Card>
    ),

    energy: (
      <Card>
        <CardHeader title="Énergie" icon={<Zap className="size-4" aria-hidden />} actions={<Link to="/energy" className="text-sm text-accent hover:underline">Détails →</Link>} />
        <CardBody>
          {data.energy_configured ? (
            <p className="text-sm text-ink-2">Sources configurées : consultez la page Énergie pour le détail.</p>
          ) : (
            <NotConfigured title="En attente de configuration" description="Aucune source photovoltaïque ou compteur n'est encore raccordé." />
          )}
        </CardBody>
      </Card>
    ),

    shutters:
      shutters.data && shutters.data.length > 0 ? (
        <Card>
          <CardHeader
            title="Volets roulants"
            icon={<Blinds className="size-4" aria-hidden />}
            actions={<Link to="/shutters" className="text-sm text-accent hover:underline">Détails →</Link>}
          />
          <CardBody>
            <ul className="flex flex-col divide-y divide-line">
              {isAdmin && shutters.data.length > 1 && (
                <li className="flex items-center gap-3 py-2">
                  <span className="grid h-8 w-7 shrink-0 place-items-center text-ink-2">
                    <Blinds className="size-4" aria-hidden />
                  </span>
                  <span className="text-sm font-medium text-ink">Tous les volets</span>
                  <div className="ml-auto">
                    <ShutterGroupControls shutters={shutters.data} scope="tous les volets" commandsEnabled={commandsEnabled} compact />
                  </div>
                </li>
              )}
              {shutters.data.map((s) => (
                <ShutterRow key={s.id} shutter={s} commandsEnabled={commandsEnabled} />
              ))}
            </ul>
          </CardBody>
        </Card>
      ) : null,

    switches:
      switches.data && switches.data.length > 0 ? (
        <Card>
          <CardHeader
            title="Prises et interrupteurs"
            icon={<Plug className="size-4" aria-hidden />}
            actions={<Link to="/switches" className="text-sm text-accent hover:underline">Détails →</Link>}
          />
          <CardBody>
            <ul className="flex flex-col divide-y divide-line">
              {switches.data.map((sw) => (
                <SwitchRow key={sw.id} sw={sw} commandsEnabled={commandsEnabled} />
              ))}
            </ul>
          </CardBody>
        </Card>
      ) : null,

    gates:
      gates.data && gates.data.length > 0 ? (
        <Card>
          <CardHeader
            title="Garage et portail"
            icon={<Warehouse className="size-4" aria-hidden />}
            actions={<Link to="/gates" className="text-sm text-accent hover:underline">Détails →</Link>}
          />
          <CardBody>
            <ul className="flex flex-col divide-y divide-line">
              {gates.data.map((g) => (
                <GateRow key={g.id} gate={g} commandsEnabled={commandsEnabled} />
              ))}
            </ul>
          </CardBody>
        </Card>
      ) : null,

    events: (
      <Card>
        <CardHeader title="Derniers événements" icon={<ListChecks className="size-4" aria-hidden />} actions={<Link to="/alerts?tab=events" className="text-sm text-accent hover:underline">Journal complet →</Link>} />
        <CardBody>
          {data.recent_events.length === 0 ? (
            <EmptyState title="Aucun événement" />
          ) : (
            <ul className="flex flex-col divide-y divide-line">
              {data.recent_events.map((e, i) => (
                <li key={e.id ?? i} className="flex flex-col gap-1 py-2 @lg:flex-row @lg:items-center @lg:gap-3">
                  <span className="w-28 shrink-0 text-xs text-muted">
                    <TimeAgo iso={e.ts} />
                  </span>
                  <StatusBadge def={severityStatus(e.severity)} className="self-start @lg:self-auto" />
                  <span className="min-w-0 text-sm break-words text-ink">{e.message}</span>
                </li>
              ))}
            </ul>
          )}
        </CardBody>
      </Card>
    ),
  };

  return (
    <div className="flex flex-col gap-4">
      {data.mqtt.state !== 'connected' && (
        <div role="status" className="rounded-xl border border-warning/50 bg-warning-soft px-4 py-3 text-sm text-ink">
          <strong>Broker MQTT : {mqttStatus(data.mqtt.state).label.toLowerCase()}.</strong>{' '}
          {data.mqtt.detail ?? data.mqtt.last_error ?? ''} Les températures affichées sont les dernières valeurs connues.{' '}
          <Link to="/health" className="text-accent hover:underline">
            Diagnostic
          </Link>
        </div>
      )}
      <OverviewGrid layout={layout} widgets={widgets} editing={editing} onChange={onLayoutChange} />
    </div>
  );
}

function OverviewPlan({ plan }: { plan: FloorPlan }) {
  const data = usePlanData();
  return (
    <Card>
      <CardHeader
        title={plan.name}
        icon={<MapIcon className="size-4" aria-hidden />}
        actions={
          <Link to="/plan" className="text-sm text-accent hover:underline">
            Tous les plans →
          </Link>
        }
      />
      <CardBody>
        <PlanCanvas plan={plan} items={plan.items} data={data} />
      </CardBody>
    </Card>
  );
}

function StatTile({ icon, label, value, hint }: { icon: ReactNode; label: string; value: string; hint?: ReactNode }) {
  return (
    <Card className="flex flex-col gap-1 p-4">
      <span className="flex items-center gap-1.5 text-xs font-medium text-ink-2">
        {icon}
        {label}
      </span>
      <span className="text-2xl font-semibold tracking-tight text-ink sm:text-3xl">{value}</span>
      {hint && <span className="text-xs text-muted">{hint}</span>}
    </Card>
  );
}

function Row({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-3">
      <span className="text-ink-2">{label}</span>
      <span className="text-right text-ink">{value}</span>
    </div>
  );
}

function WeatherMini({ data, unit }: { data: Overview; unit: 'celsius' | 'fahrenheit' }) {
  const snap = data.weather.snapshot!;
  const c = snap.data.current;
  const { label, icon: Icon } = describeWeather(c.weather_code, c.is_day ?? true);
  return (
    <div className="flex flex-col gap-2 text-sm">
      <div className="flex items-center gap-3">
        <Icon className="size-10 text-ink-2" aria-hidden />
        <div>
          <p className="text-2xl font-semibold text-ink">{formatTemperature(c.temperature, unit)}</p>
          <p className="text-ink-2">{label}</p>
        </div>
      </div>
      <p className="text-ink-2">
        Ressenti {formatTemperature(c.apparent_temperature, unit)} · Humidité {formatNumber(c.humidity, 0)} % · Vent {formatNumber(c.wind_speed, 0)} km/h
      </p>
      <p className="text-xs text-muted">
        {data.weather.location_name ?? 'Localisation configurée'} · {snap.attribution} · mise à jour <TimeAgo iso={snap.fetched_at} />
        {data.weather.stale && ' (données anciennes)'}
      </p>
    </div>
  );
}
