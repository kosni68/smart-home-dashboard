import { useQuery } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, BellRing, Droplets, Maximize, Minimize, Settings2, X } from 'lucide-react';
import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { ErrorState, LoadingState } from '@/components/states';
import { Card } from '@/components/ui/card';
import { Dialog } from '@/components/ui/dialog';
import { Field, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { CameraPlayer } from '@/features/cameras/CameraPlayer';
import { VentilationAdvice } from '@/features/comfort/VentilationAdvice';
import { HouseModeSelector } from '@/features/house/HouseMode';
import { isWithin, loadKioskPrefs, saveKioskPrefs, type KioskPrefs } from '@/features/kiosk/kiosk';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatNumber, formatTemperature, formatTime, freshnessOf } from '@/lib/format';
import { describeWeather } from '@/lib/weather';
import type { Extremes, Overview, SensorView } from '@/types/api';

/** Durée d'affichage après un toucher pendant la veille de nuit. */
const WAKE_MS = 60_000;

/** Garde l'écran allumé tant que la page est visible (si le navigateur le permet). */
function useWakeLock(enabled: boolean) {
  useEffect(() => {
    const nav = navigator as Navigator & { wakeLock?: { request: (type: 'screen') => Promise<{ release: () => Promise<void> }> } };
    if (!enabled || !nav.wakeLock) return;
    let lock: { release: () => Promise<void> } | null = null;
    let cancelled = false;
    const acquire = () => {
      if (document.visibilityState !== 'visible') return;
      nav.wakeLock
        ?.request('screen')
        .then((l) => {
          if (cancelled) void l.release();
          else lock = l;
        })
        .catch(() => undefined);
    };
    acquire();
    document.addEventListener('visibilitychange', acquire);
    return () => {
      cancelled = true;
      document.removeEventListener('visibilitychange', acquire);
      void lock?.release().catch(() => undefined);
    };
  }, [enabled]);
}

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
  const [wakeUntil, setWakeUntil] = useState(0);
  const fullscreen = useFullscreen();
  const overview = useQuery({ queryKey: keys.overview, queryFn: api.overview, refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const extremes = useQuery({ queryKey: keys.extremes('temperature'), queryFn: () => api.extremes('temperature'), refetchInterval: 300_000 });
  const unit = settings.data?.general?.temperature_unit ?? 'celsius';
  const date = new Date(now);
  const sleeping = prefs.nightEnabled && isWithin(date, prefs.nightStart, prefs.nightEnd) && now > wakeUntil;
  useWakeLock(prefs.keepAwake);

  const update = (next: KioskPrefs) => {
    setPrefs(next);
    saveKioskPrefs(next);
  };

  if (sleeping) {
    return (
      <button
        type="button"
        className="flex min-h-dvh w-full cursor-pointer flex-col items-center justify-center gap-3 bg-black text-neutral-500"
        onClick={() => setWakeUntil(Date.now() + WAKE_MS)}
        aria-label="Veille de nuit : toucher pour afficher le tableau de bord"
      >
        <span className="text-7xl font-light tabular">{date.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' })}</span>
        {(overview.data?.active_alert_count ?? 0) > 0 && (
          <span className="inline-flex items-center gap-2 text-lg text-red-400">
            <BellRing className="size-5" aria-hidden /> {overview.data!.active_alert_count} alerte(s) active(s)
          </span>
        )}
      </button>
    );
  }

  return (
    <div className="min-h-dvh px-4 py-4 sm:px-6">
      <header className="mb-4 flex flex-wrap items-center gap-x-6 gap-y-2">
        <div className="flex items-baseline gap-4">
          <span className="text-5xl font-semibold tracking-tight text-ink tabular sm:text-6xl">
            {date.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' })}
          </span>
          <span className="text-lg text-ink-2 capitalize">{date.toLocaleDateString('fr-FR', { weekday: 'long', day: 'numeric', month: 'long' })}</span>
        </div>
        {overview.data && <WeatherNow data={overview.data} unit={unit} />}
        <div className="ml-auto flex items-center gap-1">
          {fullscreen.supported && (
            <KioskIcon label={fullscreen.active ? 'Quitter le plein écran' : 'Plein écran'} onClick={fullscreen.toggle}>
              {fullscreen.active ? <Minimize className="size-5" /> : <Maximize className="size-5" />}
            </KioskIcon>
          )}
          <KioskIcon label="Réglages du kiosque" onClick={() => setEditing(true)}>
            <Settings2 className="size-5" />
          </KioskIcon>
          <Link to="/" className="rounded-lg p-2.5 text-ink-2 hover:bg-surface-2 hover:text-ink" aria-label="Quitter le mode kiosque" title="Quitter le mode kiosque">
            <X className="size-5" />
          </Link>
        </div>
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
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-5">
            <section aria-label="Températures" className="grid grid-cols-1 content-start gap-3 sm:grid-cols-2 lg:col-span-3">
              {overview.data.sensors
                .filter((s) => s.enabled)
                .map((s) => (
                  <RoomTile key={s.device_id} sensor={s} unit={unit} now={now} extremes={extremes.data?.items.find((e) => e.device_id === s.device_id)} />
                ))}
            </section>
            <div className="flex flex-col gap-4 lg:col-span-2">
              <Card className="p-4">
                <h2 className="mb-3 text-lg font-semibold text-ink">Mode de la maison</h2>
                <HouseModeSelector large />
              </Card>
              <Card className="p-4">
                <h2 className="mb-3 text-lg font-semibold text-ink">Aération</h2>
                <VentilationAdvice unit={unit} large />
              </Card>
            </div>
          </div>
          {prefs.cameraId && <KioskCamera data={overview.data} cameraId={prefs.cameraId} />}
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
  const { label, icon: Icon } = describeWeather(c.weather_code, c.is_day ?? true);
  return (
    <div className="flex items-center gap-2 text-ink-2">
      <Icon className="size-8" aria-hidden />
      <span className="text-3xl font-medium text-ink tabular">{formatTemperature(c.temperature, unit)}</span>
      <span className="text-base">{label}</span>
    </div>
  );
}

function RoomTile({ sensor, unit, now, extremes }: { sensor: SensorView; unit: 'celsius' | 'fahrenheit'; now: number; extremes?: Extremes }) {
  const t = sensor.readings.find((r) => r.kind === 'temperature');
  const h = sensor.readings.find((r) => r.kind === 'humidity');
  const freshness = freshnessOf(sensor.last_update, t?.ts_source, now, sensor.stale_after_seconds, sensor.offline_after_seconds);
  const stale = freshness !== 'fresh';
  return (
    <Card className={cn('flex flex-col gap-1 p-4', stale && 'opacity-60')}>
      <span className="truncate text-base font-medium text-ink-2">{sensor.room_name ?? sensor.name}</span>
      <div className="flex items-end gap-4">
        <span className="text-5xl font-semibold tracking-tight text-ink tabular">{t ? formatTemperature(t.value, unit) : '—'}</span>
        {h && (
          <span className="mb-1.5 inline-flex items-center gap-1 text-xl text-ink-2 tabular">
            <Droplets className="size-5" aria-hidden />
            {formatNumber(h.value, 0)} %
          </span>
        )}
      </div>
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

function KioskCamera({ data, cameraId }: { data: Overview; cameraId: string }) {
  const camera = data.cameras.find((c) => c.id === cameraId && c.enabled);
  if (!camera) return null;
  return (
    <Card className="p-2">
      <CameraPlayer camera={camera} useSubstream />
    </Card>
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
