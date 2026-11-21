import { useQuery } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, BellRing, Check, Droplets, LayoutGrid, Maximize, Minimize, RotateCcw, Settings2, X } from 'lucide-react';
import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { ErrorState, LoadingState } from '@/components/states';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Dialog } from '@/components/ui/dialog';
import { Field, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { CameraPlayer } from '@/features/cameras/CameraPlayer';
import { VentilationAdvice } from '@/features/comfort/VentilationAdvice';
import { HouseModeSelector } from '@/features/house/HouseMode';
import { burnInPosition, isWithin, loadKioskPrefs, saveKioskPrefs, type KioskPrefs } from '@/features/kiosk/kiosk';
import { KioskSky } from '@/features/kiosk/KioskSky';
import { setHomePosition } from '@/lib/sun';
import { OverviewGrid } from '@/features/overview/OverviewGrid';
import { defaultKioskLayout, isDefaultLayout, loadKioskLayout, saveKioskLayout, type OverviewLayout } from '@/features/overview/layout';
import { useOverviewWidgets } from '@/features/overview/widgets';
import { useBabyphoneSettings } from '@/features/babyphone/babyphone';
import { useNow } from '@/hooks/useNow';
import { useWakeLock } from '@/hooks/useWakeLock';
import { cn } from '@/lib/cn';
import { formatNumber, formatTemperature, formatTime, freshnessOf } from '@/lib/format';
import { describeWeather } from '@/lib/weather';
import { Sparkline } from '@/features/sensors/Sparkline';
import { useSparklines, withLatest, type SparkPoint } from '@/features/sensors/sparklines';
import { LiveFlash, LiveValue } from '@/components/LiveValue';
import { WeatherIcon } from '@/components/WeatherIcon';
import type { ComfortSettings, Extremes, Overview, SensorView, SettingsResponse } from '@/types/api';

/** Durée d'affichage après un toucher pendant la veille de nuit. */
const WAKE_MS = 60_000;

function useFullscreen() {
  const [active, setActive] = useState(() => typeof document !== 'undefined' && Boolean(document.fullscreenElement));
  useEffect(() => {
    const onChange = () => setActive(Boolean(document.fullscreenElement));
    document.addEventListener('fullscreenchange', onChange);
    return () => document.removeEventListener('fullscreenchange', onChange);
  }, []);
  const toggle = useCallback(() => {
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
    else void document.documentElement.requestFullscreen?.().catch(() => undefined);
  }, []);
  return { active, toggle, supported: typeof document !== 'undefined' && Boolean(document.documentElement.requestFullscreen) };
}

export function KioskPage() {
  const now = useNow(1000);
  const [prefs, setPrefs] = useState<KioskPrefs>(loadKioskPrefs);
  const [editing, setEditing] = useState(false);
  const [layout, setLayout] = useState<OverviewLayout>(loadKioskLayout);
  const [arranging, setArranging] = useState(false);
  const [wakeUntil, setWakeUntil] = useState(0);
  const fullscreen = useFullscreen();
  const overview = useQuery({ queryKey: keys.overview, queryFn: api.overview, refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const unit = settings.data?.general?.temperature_unit ?? 'celsius';
  const date = new Date(now);
  // Pas de veille pendant la personnalisation de la disposition.
  const sleeping = prefs.nightEnabled && isWithin(date, prefs.nightStart, prefs.nightEnd) && now > wakeUntil && !arranging;
  useWakeLock(prefs.keepAwake);
  // Position de la maison pour les heures du soleil (ciel) : réglages de la météo, à défaut lieu des prévisions.
  const position = settings.data?.weather?.latitude != null ? settings.data.weather : overview.data?.weather.snapshot?.location;
  useEffect(() => setHomePosition(position?.latitude, position?.longitude), [position?.latitude, position?.longitude]);

  const update = (next: KioskPrefs) => {
    setPrefs(next);
    saveKioskPrefs(next);
  };

  const updateLayout = (next: OverviewLayout) => {
    setLayout(next);
    saveKioskLayout(next);
  };

  if (sleeping) {
    // L'horloge change de place chaque minute (glissement lent) : rien ne reste figé sur l'écran toute la nuit.
    const spot = burnInPosition(now);
    return (
      <button
        type="button"
        className="relative min-h-dvh w-full cursor-pointer overflow-hidden bg-black text-neutral-500"
        onClick={() => setWakeUntil(Date.now() + WAKE_MS)}
        aria-label="Veille de nuit : toucher pour afficher le tableau de bord"
      >
        <span
          className="sleep-clock absolute flex flex-col items-center gap-3"
          data-testid="sleep-clock"
          style={{ left: `${spot.x}%`, top: `${spot.y}%`, translate: `-${spot.x}% -${spot.y}%` }}
        >
          <span className="text-7xl font-light tabular">{date.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' })}</span>
          {(overview.data?.active_alert_count ?? 0) > 0 && (
            <span className="inline-flex items-center gap-2 text-lg text-red-400">
              <BellRing className="size-5" aria-hidden /> {overview.data!.active_alert_count} alerte(s) active(s)
            </span>
          )}
        </span>
      </button>
    );
  }

  return (
    <div className="relative isolate min-h-dvh px-4 py-4 sm:px-6">
      {prefs.sky && <KioskSky now={now} weatherCode={overview.data?.weather.snapshot?.data.current.weather_code} />}
      <header className="mb-4 flex flex-wrap items-center gap-x-6 gap-y-2">
        <div className="flex items-baseline gap-4">
          <span className="text-5xl font-semibold tracking-tight text-ink tabular sm:text-6xl">
            {date.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' })}
          </span>
          <span className="text-lg text-ink-2 capitalize">{date.toLocaleDateString('fr-FR', { weekday: 'long', day: 'numeric', month: 'long' })}</span>
        </div>
        {overview.data && <WeatherNow data={overview.data} unit={unit} />}
        {arranging ? (
          <div className="ml-auto flex items-center gap-2">
            <Button size="sm" variant="ghost" onClick={() => updateLayout(defaultKioskLayout)} disabled={isDefaultLayout(layout, defaultKioskLayout)}>
              <RotateCcw className="size-4" aria-hidden /> Disposition par défaut
            </Button>
            <Button size="sm" variant="primary" onClick={() => setArranging(false)}>
              <Check className="size-4" aria-hidden /> Terminer
            </Button>
          </div>
        ) : (
          <div className="ml-auto flex items-center gap-1">
            {fullscreen.supported && (
              <KioskIcon label={fullscreen.active ? 'Quitter le plein écran' : 'Plein écran'} onClick={fullscreen.toggle}>
                {fullscreen.active ? <Minimize className="size-5" /> : <Maximize className="size-5" />}
              </KioskIcon>
            )}
            <KioskIcon label="Personnaliser la disposition" onClick={() => setArranging(true)}>
              <LayoutGrid className="size-5" />
            </KioskIcon>
            <KioskIcon label="Réglages du kiosque" onClick={() => setEditing(true)}>
              <Settings2 className="size-5" />
            </KioskIcon>
            <Link to="/" className="rounded-lg p-2.5 text-ink-2 hover:bg-surface-2 hover:text-ink" aria-label="Quitter le mode kiosque" title="Quitter le mode kiosque">
              <X className="size-5" />
            </Link>
          </div>
        )}
      </header>

      {overview.isLoading && <LoadingState rows={3} />}
      {overview.isError && <ErrorState error={overview.error} onRetry={() => void overview.refetch()} />}
      {overview.data && (
        <div className="flex flex-col gap-4">
          {overview.data.active_alerts.length > 0 && (
            <div role="alert" className="flex flex-col gap-1 rounded-xl border border-critical/40 bg-critical-soft px-4 py-3">
              {overview.data.active_alerts.slice(0, 3).map((a) => (
                <p key={a.id} className="flex items-start gap-2 text-base text-ink">
                  <BellRing className="mt-1 size-4 shrink-0 text-critical" aria-hidden />
                  {a.message}
                </p>
              ))}
              {overview.data.active_alert_count > 3 && <p className="text-sm text-ink-2">et {overview.data.active_alert_count - 3} autre(s)</p>}
            </div>
          )}
          <KioskBoard data={overview.data} settings={settings.data} cameraId={prefs.cameraId} now={now} layout={layout} editing={arranging} onLayoutChange={updateLayout} />
        </div>
      )}

      {editing && (
        <KioskSettings
          prefs={prefs}
          cameras={overview.data?.cameras.filter((c) => c.enabled).map((c) => ({ id: c.id, name: c.name })) ?? []}
          onChange={update}
          onClose={() => setEditing(false)}
        />
      )}
    </div>
  );
}

function KioskIcon({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" onClick={onClick} className="rounded-lg p-2.5 text-ink-2 hover:bg-surface-2 hover:text-ink" aria-label={label} title={label}>
      {children}
    </button>
  );
}

function WeatherNow({ data, unit }: { data: Overview; unit: 'celsius' | 'fahrenheit' }) {
  const c = data.weather.snapshot?.data.current;
  if (!c || c.temperature === null) return null;
  const { label } = describeWeather(c.weather_code, c.is_day ?? true);
  return (
    <div className="flex items-center gap-2 text-ink-2">
      <WeatherIcon code={c.weather_code} isDay={c.is_day ?? true} className="size-11" />
      <span className="text-3xl font-medium text-ink tabular">
        <LiveValue value={c.temperature}>{formatTemperature(c.temperature, unit)}</LiveValue>
      </span>
      <span className="text-base">{label}</span>
    </div>
  );
}

function RoomTile({
  sensor,
  unit,
  now,
  extremes,
  history,
  comfort,
}: {
  sensor: SensorView;
  unit: 'celsius' | 'fahrenheit';
  now: number;
  extremes?: Extremes;
  history?: SparkPoint[];
  comfort?: ComfortSettings;
}) {
  const t = sensor.readings.find((r) => r.kind === 'temperature');
  const h = sensor.readings.find((r) => r.kind === 'humidity');
  const freshness = freshnessOf(sensor.last_update, t?.ts_source, now, sensor.stale_after_seconds, sensor.offline_after_seconds);
  const stale = freshness !== 'fresh';
  const spark = t ? withLatest(history, { ts: t.ts, value: t.value }) : [];
  return (
    <Card className={cn('relative flex flex-col gap-1 p-4', stale && 'opacity-60')}>
      <LiveFlash value={t?.value} />
      <span className="truncate text-base font-medium text-ink-2">{sensor.room_name ?? sensor.name}</span>
      <div className="flex items-end gap-4">
        <span className="text-5xl font-semibold tracking-tight text-ink tabular">
          <LiveValue value={t?.value}>{t ? formatTemperature(t.value, unit) : '—'}</LiveValue>
        </span>
        {h && (
          <span className="mb-1.5 inline-flex items-center gap-1 text-xl text-ink-2 tabular">
            <Droplets className="size-5" aria-hidden />
            <LiveValue value={h.value}>{formatNumber(h.value, 0)} %</LiveValue>
          </span>
        )}
      </div>
      {spark.length >= 2 && (
        <Sparkline
          points={spark}
          band={comfort ? { min: comfort.temperature_min, max: comfort.temperature_max } : undefined}
          label={`${sensor.room_name ?? sensor.name} : températures des dernières 24 h`}
          className="my-1 h-10"
        />
      )}
      <div className="flex flex-wrap gap-x-4 text-sm text-ink-2">
        {extremes && extremes.count > 1 && (
          <>
            <span className="inline-flex items-center gap-0.5 tabular">
              <ArrowDown className="size-3.5 text-accent" aria-label="Minimum du jour" /> {formatTemperature(extremes.min, unit)}
            </span>
            <span className="inline-flex items-center gap-0.5 tabular">
              <ArrowUp className="size-3.5 text-serious" aria-label="Maximum du jour" /> {formatTemperature(extremes.max, unit)}
            </span>
          </>
        )}
        {stale && <span className="text-warning">mesure ancienne ({formatTime(sensor.last_update)})</span>}
      </div>
    </Card>
  );
}

/** Blocs du kiosque : les siens, en grand, et ceux de la vue d'ensemble, disposés comme l'utilisateur le souhaite. */
function KioskBoard({
  data,
  settings,
  cameraId,
  now,
  layout,
  editing,
  onLayoutChange,
}: {
  data: Overview;
  settings: SettingsResponse | undefined;
  cameraId: string | null;
  now: number;
  layout: OverviewLayout;
  editing: boolean;
  onLayoutChange: (layout: OverviewLayout) => void;
}) {
  const general = settings?.general;
  const unit = general?.temperature_unit ?? 'celsius';
  const extremes = useQuery({ queryKey: keys.extremes('temperature'), queryFn: () => api.extremes('temperature'), refetchInterval: 300_000 });
  const overviewWidgets = useOverviewWidgets({
    data,
    unit,
    showHumidity: general?.show_humidity ?? true,
    previews: general?.dashboard_camera_previews ?? 2,
    outdoorId: general?.outdoor_device_id ?? null,
    commandsEnabled: settings?.security?.device_commands_enabled ?? false,
  });
  const babyphone = useBabyphoneSettings();
  const rooms = data.sensors.filter((s) => s.enabled);
  const sparklines = useSparklines('temperature', rooms.filter((s) => s.readings.some((r) => r.kind === 'temperature')).map((s) => s.device_id));
  const camera = data.cameras.find((c) => c.id === cameraId && c.enabled);

  const widgets = {
    ...overviewWidgets,
    'kiosk-rooms':
      rooms.length > 0 ? (
        <section aria-label="Températures" className="grid grid-cols-1 content-start gap-3 @md:grid-cols-2 @4xl:grid-cols-3 @7xl:grid-cols-4 @[100rem]:grid-cols-5 @[120rem]:grid-cols-6">
          {rooms.map((s) => (
            <RoomTile
              key={s.device_id}
              sensor={s}
              unit={unit}
              now={now}
              extremes={extremes.data?.items.find((e) => e.device_id === s.device_id)}
              history={sparklines.get(s.device_id)}
              comfort={settings?.comfort}
            />
          ))}
        </section>
      ) : null,
    'house-mode': (
      <Card className="p-4">
        <h2 className="mb-3 text-lg font-semibold text-ink">Mode de la maison</h2>
        <HouseModeSelector large />
      </Card>
    ),
    // Version en grand de l'aération de la vue d'ensemble.
    ventilation: (
      <Card className="p-4">
        <h2 className="mb-3 text-lg font-semibold text-ink">Aération</h2>
        <VentilationAdvice unit={unit} large />
      </Card>
    ),
    'kiosk-camera': camera ? (
      <Card className="p-2">
        <CameraPlayer camera={camera} useSubstream />
      </Card>
    ) : null,
  };

  return (
    <OverviewGrid
      layout={layout}
      widgets={widgets}
      editing={editing}
      onChange={onLayoutChange}
      exclude={babyphone.enabled ? undefined : ['babyphone']}
      placeholders={{ 'kiosk-camera': 'Aucune caméra choisie : sélectionnez-la dans les réglages du kiosque, en haut à droite.' }}
    />
  );
}

function KioskSettings({
  prefs,
  cameras,
  onChange,
  onClose,
}: {
  prefs: KioskPrefs;
  cameras: { id: string; name: string }[];
  onChange: (p: KioskPrefs) => void;
  onClose: () => void;
}) {
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Réglages du kiosque" description="Enregistrés sur cet appareil uniquement.">
      <div className="flex flex-col gap-4">
        <Field label="Caméra affichée">
          {(p) => (
            <Select {...p} value={prefs.cameraId ?? ''} onChange={(e) => onChange({ ...prefs, cameraId: e.target.value || null })}>
              <option value="">Aucune</option>
              {cameras.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Switch
          checked={prefs.nightEnabled}
          onCheckedChange={(nightEnabled) => onChange({ ...prefs, nightEnabled })}
          label="Veille de nuit"
          description="Écran noir avec l'heure seule ; un toucher affiche le tableau de bord pendant une minute."
        />
        {prefs.nightEnabled && (
          <div className="grid grid-cols-2 gap-3">
            <Field label="Début">{(p) => <Input {...p} type="time" value={prefs.nightStart} onChange={(e) => e.target.value && onChange({ ...prefs, nightStart: e.target.value })} />}</Field>
            <Field label="Fin">{(p) => <Input {...p} type="time" value={prefs.nightEnd} onChange={(e) => e.target.value && onChange({ ...prefs, nightEnd: e.target.value })} />}</Field>
          </div>
        )}
        <Switch
          checked={prefs.sky}
          onCheckedChange={(sky) => onChange({ ...prefs, sky })}
          label="Ciel animé en fond"
          description="Couleurs du ciel selon l'heure du soleil (aube, jour, crépuscule, nuit) ; pluie, neige ou orage selon la météo."
        />
        <Switch
          checked={prefs.keepAwake}
          onCheckedChange={(keepAwake) => onChange({ ...prefs, keepAwake })}
          label="Garder l'écran allumé"
          description="Empêche la mise en veille automatique de la tablette (navigateurs compatibles)."
        />
        {prefs.keepAwake && !window.isSecureContext && (
          <p className="rounded-lg bg-warning-soft p-3 text-sm text-ink">
            Sans effet en HTTP : le navigateur n'autorise le maintien de l'écran allumé qu'en HTTPS. Ouvrez le kiosque par son adresse https://… (service HTTPS, profil Compose « https »).
          </p>
        )}
        <p className="text-xs text-muted">
          Astuce : activez « Consultation sans connexion » (Configuration › Sécurité) pour une tablette sans compte, ou connectez-la avec un compte lecteur.
        </p>
      </div>
    </Dialog>
  );
}
