import { useQuery } from '@tanstack/react-query';
import type { ChangeEvent } from 'react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { Field, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { monitoringLabels, useBabyphone } from '@/features/babyphone/babyphone';
import { SoundMeter } from '@/features/babyphone/BabyphoneStatus';
import type { BabyphoneMonitoring, BabyphoneSettings as Settings, Severity } from '@/types/api';
import { SectionCard } from './SectionCard';
import { ShellyCameraControls } from './ShellyCameraControls';
import { useSection } from './useSection';

/** Réglages du babyphone, dont l'interrupteur qui masque ou affiche tout le module. */
export function BabyphoneSettings() {
  const s = useSection('babyphone');
  const d = s.draft;
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras, staleTime: 30_000 });
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors, staleTime: 30_000 });
  const cameraSettings = useQuery({ queryKey: keys.settings, queryFn: api.settings, select: (r) => r.cameras });
  // Niveau en direct pour régler le seuil (module affiché et caméra enregistrés).
  const live = useBabyphone(Boolean(s.query.data?.babyphone?.enabled));
  const camera = cameras.data?.find((c) => c.id === d?.camera_id);
  const savedPrefix = s.query.data?.babyphone?.camera_mqtt_prefix || null;
  const detects = camera ? camera.onvif_enabled || camera.motion_detection : false;
  const set = <K extends keyof Settings>(key: K) => (value: Settings[K]) => s.update({ [key]: value } as Partial<Settings>);
  const number = (key: keyof Settings) => (e: ChangeEvent<HTMLInputElement>) => s.update({ [key]: Number(e.target.value) } as Partial<Settings>);

  return (
    <SectionCard
      title="Babyphone"
      description="Surveillance de la chambre d'un enfant par une caméra : image et son en direct, détection des pleurs, température de la chambre et alertes."
      loading={s.query.isLoading}
      loadError={s.query.error}
      dirty={s.dirty}
      saving={s.saving}
      error={s.rawError}
      onSave={s.save}
      onReset={s.reset}
    >
      {d && (
        <>
          <div className="flex flex-col gap-3 rounded-xl border border-line bg-surface-2/40 p-3">
            <Switch
              checked={d.enabled}
              onCheckedChange={set('enabled')}
              label="Afficher le module Babyphone"
              description="Masqué : la page, l'entrée du menu et les blocs de la vue d'ensemble et du kiosque disparaissent pour tous les utilisateurs, et l'écoute du son est arrêtée. Les réglages sont conservés."
            />
            <Field label="Nom" hint="Titre de la page, des blocs et des notifications" error={s.fieldError('name')} className="sm:max-w-sm">
              {(p) => <Input {...p} value={d.name} maxLength={40} onChange={(e) => s.update({ name: e.target.value })} />}
            </Field>
          </div>

          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Caméra de la chambre</legend>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <Field label="Caméra" error={s.fieldError('camera_id')}>
                {(p) => (
                  <Select {...p} value={d.camera_id ?? ''} onChange={(e) => s.update({ camera_id: e.target.value || null })}>
                    <option value="">Aucune</option>
                    {cameras.data?.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                        {c.enabled ? '' : ' (désactivée)'}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
              <Field label="Son analysé" hint="Le flux secondaire coûte moins cher à relayer ; à défaut, le flux principal est écouté.">
                {(p) => (
                  <Select {...p} value={d.sound_stream} onChange={(e) => s.update({ sound_stream: e.target.value as Settings['sound_stream'] })}>
                    <option value="sub">Flux secondaire (si disponible)</option>
                    <option value="main">Flux principal</option>
                  </Select>
                )}
              </Field>
            </div>
            <Switch
              checked={d.use_substream}
              onCheckedChange={set('use_substream')}
              label="Image du flux secondaire sur la page"
              description="Moins de données sur le réseau et le téléphone, image moins nette."
            />
            {cameras.data?.length === 0 && (
              <p className="text-sm text-ink-2">
                Aucune caméra : ajoutez-en une dans l'onglet{' '}
                <Link to="/settings?tab=cameras" className="text-accent hover:underline">
                  Caméras
                </Link>
                .
              </p>
            )}
          </fieldset>

          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Caméra Shelly (MQTT)</legend>
            <Field
              label="Préfixe MQTT de la caméra"
              hint="Caméra Shelly uniquement : « Topic prefix » de ses réglages MQTT (identifiant de l'appareil par défaut, ex. shellycamera-a0b1c2). Vide : aucun réglage de la caméra depuis le tableau de bord."
              error={s.fieldError('camera_mqtt_prefix')}
              className="sm:max-w-md"
            >
              {(p) => (
                <Input
                  {...p}
                  value={d.camera_mqtt_prefix ?? ''}
                  maxLength={300}
                  placeholder="shellycamera-a0b1c2"
                  spellCheck={false}
                  autoCapitalize="none"
                  onChange={(e) => s.update({ camera_mqtt_prefix: e.target.value.trim() || null })}
                />
              )}
            </Field>
            {savedPrefix && savedPrefix === (d.camera_mqtt_prefix ?? null) ? (
              <ShellyCameraControls prefix={savedPrefix} commandsEnabled={Boolean(s.query.data?.security?.device_commands_enabled)} />
            ) : (
              d.camera_mqtt_prefix && <p className="text-xs text-muted">Enregistrez les réglages pour lire la vision de nuit et la sensibilité du mouvement de la caméra.</p>
            )}
            <p className="text-xs text-muted">
              Sur la caméra, activez MQTT vers le même broker avec l'option « RPC over MQTT » (activée d'usine). Les changements sont appliqués immédiatement à la caméra, sans le bouton « Enregistrer ».
            </p>
          </fieldset>

          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Détection des pleurs</legend>
            <Switch
              checked={d.sound_detection}
              onCheckedChange={set('sound_detection')}
              label="Écouter le son de la caméra"
              description="Le serveur mesure le niveau sonore en continu (piste audio seule, la caméra reste connectée en permanence) et signale les pleurs."
            />
            {d.sound_detection && (
              <>
                <Field
                  label={`Seuil du bruit : ${d.sound_threshold_db} dB`}
                  hint="Plus le seuil est bas, plus le babyphone est sensible. Réglez-le un peu au-dessus du niveau de la chambre calme."
                  error={s.fieldError('sound_threshold_db')}
                >
                  {(p) => <input {...p} type="range" min={-80} max={-10} step={1} value={d.sound_threshold_db} onChange={number('sound_threshold_db')} className="w-full accent-[var(--accent)]" />}
                </Field>
                {live.data?.sound.listening ? (
                  <div className="flex flex-col gap-1">
                    <span className="text-xs text-ink-2">Niveau actuel de la chambre (seuil en cours d'édition) :</span>
                    <SoundMeter sound={live.data.sound} threshold={d.sound_threshold_db} />
                  </div>
                ) : (
                  <p className="text-xs text-muted">Le niveau en direct s'affiche ici une fois le module affiché, la caméra choisie et les réglages enregistrés.</p>
                )}
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <Field label="Durée avant l'alerte (s)" hint="Bruit cumulé, courtes pauses comprises : ignore une porte qui claque" error={s.fieldError('sound_trigger_seconds')}>
                    {(p) => <Input {...p} type="number" min={1} max={60} value={d.sound_trigger_seconds} onChange={number('sound_trigger_seconds')} />}
                  </Field>
                  <Field label="Calme qui clôt un épisode (s)" error={s.fieldError('sound_calm_seconds')}>
                    {(p) => <Input {...p} type="number" min={5} max={600} value={d.sound_calm_seconds} onChange={number('sound_calm_seconds')} />}
                  </Field>
                </div>
              </>
            )}
          </fieldset>

          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Température de la chambre</legend>
            <Field label="Capteur" hint="Température et humidité affichées sur la page" error={s.fieldError('sensor_device_id')} className="sm:max-w-md">
              {(p) => (
                <Select {...p} value={d.sensor_device_id ?? ''} onChange={(e) => s.update({ sensor_device_id: e.target.value || null })}>
                  <option value="">Aucun</option>
                  {sensors.data?.map((x) => (
                    <option key={x.device_id} value={x.device_id}>
                      {x.room_name ? `${x.room_name} — ${x.name}` : x.name}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
              <Field label="Température min. (°C)" hint="18 °C recommandés" error={s.fieldError('temperature_min')}>
                {(p) => <Input {...p} type="number" step="0.5" value={d.temperature_min} onChange={number('temperature_min')} />}
              </Field>
              <Field label="Température max. (°C)" hint="20 à 21 °C au plus" error={s.fieldError('temperature_max')}>
                {(p) => <Input {...p} type="number" step="0.5" value={d.temperature_max} onChange={number('temperature_max')} />}
              </Field>
              <Field label="Humidité min. (%)" error={s.fieldError('humidity_min')}>
                {(p) => <Input {...p} type="number" step="1" value={d.humidity_min} onChange={number('humidity_min')} />}
              </Field>
              <Field label="Humidité max. (%)" error={s.fieldError('humidity_max')}>
                {(p) => <Input {...p} type="number" step="1" value={d.humidity_max} onChange={number('humidity_max')} />}
              </Field>
            </div>
            <Switch checked={d.temperature_alerts} onCheckedChange={set('temperature_alerts')} label="Alerter quand la température ou l'humidité sort de sa plage" />
          </fieldset>

          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Surveillance et alertes</legend>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <Field label="Surveillance" hint="Quand les alertes sont envoyées ; l'écoute et le journal restent actifs en permanence">
                {(p) => (
                  <Select {...p} value={d.monitoring} onChange={(e) => s.update({ monitoring: e.target.value as BabyphoneMonitoring })}>
                    {(Object.keys(monitoringLabels) as BabyphoneMonitoring[]).map((m) => (
                      <option key={m} value={m}>
                        {monitoringLabels[m]}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
              {d.monitoring === 'schedule' && (
                <>
                  <Field label="Début" hint="Heure locale (sieste ou nuit)" error={s.fieldError('schedule_start')}>
                    {(p) => <Input {...p} type="time" value={d.schedule_start} onChange={(e) => e.target.value && s.update({ schedule_start: e.target.value })} />}
                  </Field>
                  <Field label="Fin" error={s.fieldError('schedule_end')}>
                    {(p) => <Input {...p} type="time" value={d.schedule_end} onChange={(e) => e.target.value && s.update({ schedule_end: e.target.value })} />}
                  </Field>
                </>
              )}
            </div>
            {d.monitoring === 'manual' && <p className="text-xs text-muted">Tout utilisateur connecté arme ou désarme la surveillance depuis la page du babyphone.</p>}
            <Switch
              checked={d.motion_alerts}
              onCheckedChange={set('motion_alerts')}
              label="Alerter aussi sur les mouvements"
              description={
                camera && !detects
                  ? 'Sans effet pour l\'instant : activez la détection ONVIF ou l\'analyse de l\'image de cette caméra (onglet Caméras).'
                  : 'Mouvements signalés par la caméra (ONVIF ou analyse de l\'image).'
              }
            />
            <Switch
              checked={d.notifications}
              onCheckedChange={set('notifications')}
              label="Envoyer des notifications"
              description="Interface, notifications Web Push des appareils abonnés et notifications push (ntfy, Gotify, Telegram) selon l'onglet Notifications."
            />
            {d.notifications && (
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label="Gravité des notifications" hint="Les canaux ignorent les notifications sous leur gravité minimale">
                  {(p) => (
                    <Select {...p} value={d.notification_severity} onChange={(e) => s.update({ notification_severity: e.target.value as Exclude<Severity, 'debug'> })}>
                      <option value="info">Info</option>
                      <option value="warning">Avertissement</option>
                      <option value="error">Erreur</option>
                      <option value="critical">Critique</option>
                    </Select>
                  )}
                </Field>
                <Field label="Délai entre deux notifications (min)" hint="Par nature (pleurs, mouvement, température) ; 0 : à chaque fois" error={s.fieldError('notification_interval_minutes')}>
                  {(p) => <Input {...p} type="number" min={0} max={120} value={d.notification_interval_minutes} onChange={number('notification_interval_minutes')} />}
                </Field>
              </div>
            )}
            {d.notifications && (
              <Switch checked={d.notification_photo} onCheckedChange={set('notification_photo')} label="Joindre une photo de la chambre" description="Notifications ntfy et Telegram uniquement." />
            )}
            <Switch
              checked={d.record_on_sound}
              onCheckedChange={set('record_on_sound')}
              label="Enregistrer la vidéo lors des pleurs"
              description={
                cameraSettings.data && !cameraSettings.data.recording_enabled
                  ? 'Sans effet pour l\'instant : l\'enregistrement vidéo est désactivé (onglet Caméras).'
                  : 'Pendant la surveillance ; la vidéo apparaît dans la chronologie de la caméra.'
              }
            />
            {d.record_on_sound && (
              <Field label="Durée de l'enregistrement (s)" error={s.fieldError('record_seconds')} className="sm:max-w-xs">
                {(p) => <Input {...p} type="number" min={10} max={1800} value={d.record_seconds} onChange={number('record_seconds')} />}
              </Field>
            )}
          </fieldset>
        </>
      )}
    </SectionCard>
  );
}
