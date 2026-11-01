import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Baby, Bell, EyeOff, Moon, Settings2, Shield, ShieldOff, Volume2, VolumeX } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { Link, useNavigate } from 'react-router';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Switch } from '@/components/ui/switch';
import { describeMonitoring, loadBabyphonePrefs, playChime, saveBabyphonePrefs, useBabyphone, useBabyphoneSettings, type BabyphonePrefs } from '@/features/babyphone/babyphone';
import { NoiseState, RoomClimate, SoundMeter } from '@/features/babyphone/BabyphoneStatus';
import { CameraPlayer } from '@/features/cameras/CameraPlayer';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { useWakeLock } from '@/hooks/useWakeLock';
import { cn } from '@/lib/cn';
import { formatTime } from '@/lib/format';
import type { BabyphoneSettings, BabyphoneView, EventRecord } from '@/types/api';

export function BabyphonePage() {
  const { settings, loading } = useBabyphoneSettings();
  const { isAdmin } = useAuth();

  if (loading) return <LoadingState rows={3} />;
  if (!settings?.enabled) {
    return (
      <>
        <PageHeader title="Babyphone" />
        <EmptyState
          icon={<EyeOff className="size-6" aria-hidden />}
          title="Module babyphone masqué"
          description={isAdmin ? 'Affichez-le pour retrouver la page, son entrée dans le menu et ses blocs.' : 'Un administrateur peut l\'afficher depuis Configuration › Babyphone.'}
          action={isAdmin && settings ? <VisibilityButton settings={settings} /> : undefined}
        />
      </>
    );
  }
  return <BabyphoneMonitor settings={settings} />;
}

/** Masque ou affiche tout le module (administrateurs). */
function VisibilityButton({ settings }: { settings: BabyphoneSettings }) {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const { push } = useToast();
  const [confirm, setConfirm] = useState(false);
  const toggle = useMutation({
    mutationFn: () => api.updateSettings('babyphone', { ...settings, enabled: !settings.enabled }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.settings });
      push({ title: settings.enabled ? 'Babyphone masqué' : 'Babyphone affiché', tone: 'success' });
      if (settings.enabled) void navigate('/');
    },
    onError: (e) => push({ title: 'Modification impossible', message: errorMessage(e), tone: 'error' }),
  });
  if (!settings.enabled) {
    return (
      <Button variant="primary" onClick={() => toggle.mutate()} loading={toggle.isPending}>
        <Baby className="size-4" aria-hidden /> Afficher le module
      </Button>
    );
  }
  return (
    <>
      <Button size="sm" variant="ghost" onClick={() => setConfirm(true)}>
        <EyeOff className="size-4" aria-hidden /> Masquer le module
      </Button>
      <ConfirmDialog
        open={confirm}
        onOpenChange={setConfirm}
        title="Masquer le babyphone ?"
        description="La page, l'entrée du menu et les blocs disparaissent pour tous les utilisateurs et l'écoute du son s'arrête : plus aucune alerte de pleurs. Les réglages sont conservés ; Configuration › Babyphone permet de le réafficher."
        confirmLabel="Masquer"
        loading={toggle.isPending}
        onConfirm={() => toggle.mutate()}
      />
    </>
  );
}

function BabyphoneMonitor({ settings }: { settings: BabyphoneSettings }) {
  const { isAdmin, user } = useAuth();
  const babyphone = useBabyphone(true);
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras, staleTime: 30_000 });
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors, staleTime: 30_000, enabled: Boolean(settings.sensor_device_id) });
  const unit = useQuery({ queryKey: keys.settings, queryFn: api.settings, select: (s) => s.general?.temperature_unit ?? 'celsius' }).data ?? 'celsius';
  const [prefs, setPrefs] = useState<BabyphonePrefs>(loadBabyphonePrefs);
  const [soundOn, setSoundOn] = useState(prefs.listen);
  const [soundBlocked, setSoundBlocked] = useState(false);
  useWakeLock(prefs.keepAwake);

  const updatePrefs = (patch: Partial<BabyphonePrefs>) => {
    const next = { ...prefs, ...patch };
    setPrefs(next);
    saveBabyphonePrefs(next);
  };

  // Bip sur cet appareil au début de chaque épisode de bruit.
  const noise = babyphone.data?.sound.noise ?? false;
  const previousNoise = useRef(noise);
  useEffect(() => {
    if (noise && !previousNoise.current && prefs.chime) playChime();
    previousNoise.current = noise;
  }, [noise, prefs.chime]);

  const camera = cameras.data?.find((c) => c.id === settings.camera_id);
  const sensor = sensors.data?.find((s) => s.device_id === settings.sensor_device_id);
  const data = babyphone.data;

  return (
    <>
      <PageHeader
        title={settings.name}
        description={data ? describeMonitoring(data, settings) : undefined}
        actions={
          <>
            {settings.monitoring === 'manual' && user && data && <ArmButton data={data} />}
            {isAdmin && (
              <>
                <Link to="/settings?tab=babyphone">
                  <Button size="sm" variant="ghost">
                    <Settings2 className="size-4" aria-hidden /> Réglages
                  </Button>
                </Link>
                <VisibilityButton settings={settings} />
              </>
            )}
          </>
        }
      />
      {babyphone.isError && <ErrorState error={babyphone.error} onRetry={() => void babyphone.refetch()} />}
      {!settings.camera_id ? (
        <NotConfigured
          description="Choisissez la caméra de la chambre pour voir l'image, écouter le son et détecter les pleurs."
          link={isAdmin ? { to: '/settings?tab=babyphone', label: 'Configurer le babyphone' } : undefined}
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
          <Card className={cn('lg:col-span-2', noise && 'border-critical')}>
            <CardBody className="flex flex-col gap-3">
              {cameras.isLoading ? (
                <LoadingState rows={2} />
              ) : camera ? (
                <div className="relative">
                  <CameraPlayer
                    camera={camera}
                    useSubstream={settings.use_substream}
                    sound={soundOn}
                    onSoundChange={(on) => {
                      setSoundOn(on);
                      setSoundBlocked(false);
                    }}
                    volume={prefs.volume}
                    onSoundBlocked={() => {
                      setSoundOn(false);
                      setSoundBlocked(true);
                    }}
                  />
                  {prefs.audioOnly && (
                    <button
                      type="button"
                      onClick={() => updatePrefs({ audioOnly: false })}
                      className="absolute inset-0 flex flex-col items-center justify-center gap-3 rounded-xl bg-black p-6 text-neutral-300"
                      aria-label="Écran noir : toucher pour afficher l'image"
                    >
                      <Moon className="size-8 text-neutral-500" aria-hidden />
                      <span className={cn('text-xl font-semibold', noise ? 'text-red-400' : 'text-neutral-300')}>{noise ? 'Pleurs ou bruit' : 'Calme'}</span>
                      <span className="text-xs text-neutral-500">Écoute seule — toucher pour afficher l'image</span>
                    </button>
                  )}
                </div>
              ) : (
                <ErrorState title="Caméra introuvable" error={new Error('La caméra choisie a été supprimée : choisissez-en une autre dans les réglages du babyphone.')} />
              )}
              {soundBlocked && (
                <div role="status" className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-warning-soft px-3 py-2 text-sm text-ink">
                  Le navigateur a bloqué le son à l'ouverture de la page.
                  <Button
                    size="sm"
                    variant="primary"
                    onClick={() => {
                      setSoundBlocked(false);
                      setSoundOn(true);
                    }}
                  >
                    <Volume2 className="size-4" aria-hidden /> Écouter
                  </Button>
                </div>
              )}
              <div className="flex flex-wrap items-center gap-3">
                <Button
                  variant={soundOn ? 'primary' : 'secondary'}
                  onClick={() => {
                    setSoundOn(!soundOn);
                    setSoundBlocked(false);
                  }}
                  aria-pressed={soundOn}
                >
                  {soundOn ? <Volume2 className="size-4" aria-hidden /> : <VolumeX className="size-4" aria-hidden />}
                  {soundOn ? 'Son activé' : 'Son coupé'}
                </Button>
                <label className="flex min-w-40 flex-1 items-center gap-2 text-sm text-ink-2">
                  Volume
                  <input
                    type="range"
                    min={0}
                    max={1}
                    step={0.05}
                    value={prefs.volume}
                    onChange={(e) => updatePrefs({ volume: Number(e.target.value) })}
                    className="w-full accent-[var(--accent)]"
                    aria-label="Volume"
                  />
                </label>
                <Button variant={prefs.audioOnly ? 'primary' : 'secondary'} onClick={() => updatePrefs({ audioOnly: !prefs.audioOnly })} aria-pressed={prefs.audioOnly}>
                  <Moon className="size-4" aria-hidden /> Écran noir
                </Button>
              </div>
            </CardBody>
          </Card>

          <div className="flex flex-col gap-4">
            <Card>
              <CardHeader title="Chambre" icon={<Baby className="size-4" aria-hidden />} />
              <CardBody className="flex flex-col gap-4">
                {data ? (
                  <>
                    <NoiseState sound={data.sound} settings={settings} large />
                    {settings.sound_detection && <SoundMeter sound={data.sound} threshold={settings.sound_threshold_db} large />}
                    <RoomClimate sensor={sensor} settings={settings} temperatureZone={data.temperature_zone} humidityZone={data.humidity_zone} unit={unit} large />
                    <Badge tone={data.monitoring_active ? 'good' : 'neutral'} className="self-start">
                      {data.monitoring_active ? <Shield className="size-3.5" aria-hidden /> : <ShieldOff className="size-3.5" aria-hidden />}
                      {data.monitoring_active ? (settings.notifications ? 'Alertes envoyées' : 'Surveillance active, notifications désactivées') : 'Alertes en pause'}
                    </Badge>
                  </>
                ) : (
                  <LoadingState rows={2} />
                )}
              </CardBody>
            </Card>
            <Card>
              <CardHeader title="Cet appareil" description="Réglages propres à ce téléphone ou cette tablette." />
              <CardBody className="flex flex-col gap-3">
                <Switch checked={prefs.listen} onCheckedChange={(listen) => updatePrefs({ listen })} label="Écouter dès l'ouverture de la page" description="Le navigateur peut exiger un toucher avant de diffuser le son." />
                <Switch checked={prefs.keepAwake} onCheckedChange={(keepAwake) => updatePrefs({ keepAwake })} label="Garder l'écran allumé" description="Navigateurs compatibles, en HTTPS." />
                <Switch
                  checked={prefs.chime}
                  onCheckedChange={(chime) => {
                    updatePrefs({ chime });
                    if (chime) playChime();
                  }}
                  label="Bip au début des pleurs"
                  description="Joué sur cet appareil tant que la page est ouverte, même son coupé."
                />
              </CardBody>
            </Card>
          </div>
        </div>
      )}
      {data && <Journal data={data} />}
    </>
  );
}

function ArmButton({ data }: { data: BabyphoneView }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const arm = useMutation({
    mutationFn: (armed: boolean) => api.setBabyphoneArmed(armed),
    onSuccess: (status) => {
      qc.setQueryData<BabyphoneView>(keys.babyphone, (old) => (old ? { ...old, ...status } : old));
      push({ title: status.arm.armed ? 'Surveillance armée' : 'Surveillance désarmée', tone: 'success' });
    },
    onError: (e) => push({ title: 'Modification impossible', message: errorMessage(e), tone: 'error' }),
  });
  const armed = data.arm.armed;
  return (
    <Button size="sm" variant={armed ? 'secondary' : 'primary'} loading={arm.isPending} onClick={() => arm.mutate(!armed)}>
      {armed ? <ShieldOff className="size-4" aria-hidden /> : <Shield className="size-4" aria-hidden />}
      {armed ? 'Désarmer' : 'Armer la surveillance'}
    </Button>
  );
}

const journalKinds: Record<string, { tone: 'critical' | 'warning' | 'good' | 'neutral'; label: string }> = {
  sound: { tone: 'critical', label: 'Pleurs' },
  sound_end: { tone: 'good', label: 'Calme' },
  motion: { tone: 'warning', label: 'Mouvement' },
  temperature: { tone: 'warning', label: 'Température' },
  humidity: { tone: 'warning', label: 'Humidité' },
};

function kindOf(e: EventRecord): string | null {
  const details = e.details as { kind?: unknown } | null;
  return typeof details?.kind === 'string' ? details.kind : null;
}

/** Journal des dernières 24 h (pleurs, mouvements, température, armement). */
function Journal({ data }: { data: BabyphoneView }) {
  const episodes = data.journal.filter((e) => kindOf(e) === 'sound').length;
  return (
    <Card className="mt-4">
      <CardHeader
        title="Dernières 24 heures"
        icon={<Bell className="size-4" aria-hidden />}
        description={episodes === 0 ? 'Aucun épisode de pleurs.' : `${episodes} épisode${episodes > 1 ? 's' : ''} de pleurs ou de bruit.`}
      />
      <CardBody>
        {data.journal.length === 0 ? (
          <EmptyState title="Rien à signaler" description="Les pleurs, mouvements et écarts de température de la chambre apparaîtront ici." />
        ) : (
          <ul className="flex flex-col divide-y divide-line">
            {data.journal.map((e, i) => {
              const kind = journalKinds[kindOf(e) ?? ''];
              return (
                <li key={e.id ?? i} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2">
                  <span className="w-12 shrink-0 text-sm text-muted tabular">{formatTime(e.ts)}</span>
                  {kind ? <Badge tone={kind.tone}>{kind.label}</Badge> : <Badge>Info</Badge>}
                  <span className="min-w-0 flex-1 text-sm break-words text-ink">{e.message}</span>
                </li>
              );
            })}
          </ul>
        )}
      </CardBody>
    </Card>
  );
}
