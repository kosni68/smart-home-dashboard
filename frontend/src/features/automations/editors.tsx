import { useQuery } from '@tanstack/react-query';
import { Trash2 } from 'lucide-react';
import { useState, type ReactNode } from 'react';
import { api, keys } from '@/api/endpoints';
import { Button } from '@/components/ui/button';
import { Field, Input, Select } from '@/components/ui/form';
import { alertKindLabels, alertKindOrder } from '@/features/alerts/kinds';
import { cameraDetects, cameraEventLabels, cameraHasPhoto, detectionLabels, needsDetection } from '@/features/cameras/Detection';
import { climateModeLabels, climateModes, fanSpeedLabels, fanSpeeds } from '@/features/climate/climate';
import { commandLabels, scenarioCommands, scenarioCommandsFor } from '@/features/devices/commands';
import { houseModeOrder, houseModes } from '@/features/house/HouseMode';
import { isoDay, taxa } from '@/lib/pollen';
import type {
  Action,
  AlertKind,
  CameraEvent,
  CameraView,
  ClimateMode,
  ClimateSettings,
  CompareOp,
  Condition,
  Detection,
  Device,
  DeviceCommand,
  FanSpeed,
  HouseMode,
  LocationTracker,
  SunEvent,
  Trigger,
} from '@/types/api';
import { parsePhoto, photoValue, shiftTime, sunEventLabels } from './scenario';
import { DEFAULT_ZONE_RADIUS, ZoneConditionEditor, ZoneTriggerEditor } from './ZoneEditor';

const ops: CompareOp[] = ['<', '<=', '>', '>='];

/** Équipements dont une mesure peut servir de seuil ou de condition. */
export function measuringDevices(devices: Device[]): Device[] {
  return devices.filter((d) => !['shutter', 'garage_door', 'gate', 'climate'].includes(d.kind));
}

export function climateDevices(devices: Device[]): Device[] {
  return devices.filter((d) => d.kind === 'climate');
}

export function commandableDevices(devices: Device[]): Device[] {
  return devices.filter((d) => scenarioCommands[d.kind]);
}

function cameraOptions(cameras: CameraView[], event: CameraEvent | Detection) {
  return cameras.map((c) => (
    <option key={c.id} value={c.id}>
      {c.name}
      {cameraDetects(c, event) ? '' : event === 'person' ? ' (détection ONVIF désactivée)' : ' (détection désactivée)'}
    </option>
  ));
}

/** Déclencheur par défaut d'un type. */
export function defaultTrigger(type: Trigger['type'], devices: Device[], cameras: CameraView[], trackers: LocationTracker[] = []): Trigger {
  const detecting = cameras.filter((c) => cameraDetects(c, 'motion'));
  switch (type) {
    case 'zone':
      return { type, tracker_id: trackers[0]?.id ?? null, event: 'enter', center: null, radius_meters: DEFAULT_ZONE_RADIUS };
    case 'measurement':
      return { type, device_id: measuringDevices(devices)[0]?.id ?? '', kind: 'temperature', op: '<', value: 17 };
    case 'schedule':
      return { type, at: '07:00', days: [] };
    case 'interval':
      return { type, minutes: 60 };
    case 'sun':
      return { type, event: 'sunset', offset_minutes: 0, days: [] };
    case 'camera':
      return detecting[0] ? { type, camera_id: detecting[0].id, event: 'motion' } : { type, camera_id: cameras[0]?.id ?? null, event: 'offline' };
    case 'house_mode':
      return { type, mode: 'away' };
    case 'alert':
      return { type, kind: null };
  }
}

export function TriggerEditor({
  trigger,
  devices,
  cameras,
  trackers = [],
  onChange,
}: {
  trigger: Trigger;
  devices: Device[];
  cameras: CameraView[];
  /** Téléphones suivis (déclencheur de zone). */
  trackers?: LocationTracker[];
  /** `typeChanged` : nouveau type choisi (réglages par défaut appliqués). */
  onChange: (trigger: Trigger, typeChanged: boolean) => void;
}) {
  const sensors = measuringDevices(devices);
  const detecting = cameras.filter((c) => cameraDetects(c, 'motion'));
  const set = (t: Trigger) => onChange(t, false);
  return (
    <div className="flex flex-col gap-3">
      <Select aria-label="Type de déclencheur" value={trigger.type} onChange={(e) => onChange(defaultTrigger(e.target.value as Trigger['type'], devices, cameras, trackers), true)}>
        <option value="measurement">Mesure franchissant un seuil</option>
        <option value="schedule">Horaire</option>
        <option value="interval">Intervalle régulier</option>
        <option value="sun">Lever ou coucher du soleil</option>
        <option value="alert">Nouvelle alerte</option>
        <option value="camera" disabled={cameras.length === 0}>
          Événement caméra (mouvement, personne, connexion)
        </option>
        <option value="house_mode">Changement de mode de la maison</option>
        <option value="zone">Arrivée ou départ d’un téléphone (position GPS)</option>
      </Select>
      {trigger.type === 'zone' && <ZoneTriggerEditor value={trigger} trackers={trackers} onChange={set} />}
      {trigger.type === 'house_mode' && (
        <div className="flex flex-col gap-2">
          <Select aria-label="Nouveau mode" value={trigger.mode ?? ''} onChange={(e) => set({ type: 'house_mode', mode: (e.target.value || null) as HouseMode | null })}>
            <option value="">Vers n'importe quel mode</option>
            {houseModeOrder.map((m) => (
              <option key={m} value={m}>
                Passage en mode « {houseModes[m].label} »
              </option>
            ))}
          </Select>
          <p className="text-xs text-ink-2">Déclenché par un changement fait depuis l'interface ; un changement fait par un scénario ne déclenche pas d'autre scénario.</p>
        </div>
      )}
      {trigger.type === 'camera' && (
        <div className="flex flex-col gap-2">
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            <Select aria-label="Événement" value={trigger.event} onChange={(e) => set({ ...trigger, event: e.target.value as CameraEvent })}>
              {(Object.keys(cameraEventLabels) as CameraEvent[]).map((ev) => (
                <option key={ev} value={ev}>
                  {cameraEventLabels[ev]}
                </option>
              ))}
            </Select>
            <Select aria-label="Caméra" value={trigger.camera_id ?? ''} onChange={(e) => set({ ...trigger, camera_id: e.target.value || null })}>
              <option value="">Toutes les caméras</option>
              {cameraOptions(cameras, trigger.event)}
            </Select>
          </div>
          {needsDetection(trigger.event) && (
            <p className="text-xs text-ink-2">
              Détection réglée dans l'application de la caméra (zones, sensibilité) et transmise par ONVIF, ou, pour le mouvement, analyse de l'image par le serveur. Déclenché au début de chaque détection ; l'intervalle minimal évite les rafales.
              {trigger.event === 'person'
                ? !cameras.some((c) => c.onvif_enabled) && ' Aucune caméra n’a encore la détection ONVIF activée (Configuration › Caméras).'
                : detecting.length === 0 && ' Aucune caméra ne détecte encore les mouvements : activez ONVIF ou l’analyse de l’image (Configuration › Caméras).'}
            </p>
          )}
        </div>
      )}
      {trigger.type === 'measurement' && <MeasurementEditor value={trigger} devices={sensors} onChange={(v) => set({ ...v, type: 'measurement' })} />}
      {trigger.type === 'schedule' && (
        <Field label="Heure (HH:MM, fuseau configuré)">{(p) => <Input {...p} type="time" value={trigger.at} onChange={(e) => set({ type: 'schedule', at: e.target.value, days: [] })} />}</Field>
      )}
      {trigger.type === 'interval' && (
        <Field label="Toutes les (minutes)">
          {(p) => <Input {...p} type="number" min={1} value={trigger.minutes} onChange={(e) => set({ type: 'interval', minutes: Number(e.target.value) })} />}
        </Field>
      )}
      {trigger.type === 'sun' && <SunTriggerEditor value={trigger} onChange={set} />}
      {trigger.type === 'alert' && (
        <Select aria-label="Type d'alerte" value={trigger.kind ?? ''} onChange={(e) => set({ type: 'alert', kind: (e.target.value || null) as AlertKind | null })}>
          <option value="">N'importe quelle alerte</option>
          {alertKindOrder.map((k) => (
            <option key={k} value={k}>
              {alertKindLabels[k]}
            </option>
          ))}
        </Select>
      )}
    </div>
  );
}

/** Conditions, toutes requises (filtre du scénario ou d'un « Si / Sinon »). */
export function ConditionsEditor({
  conditions,
  devices,
  cameras,
  trackers = [],
  onChange,
}: {
  conditions: Condition[];
  devices: Device[];
  cameras: CameraView[];
  /** Téléphones suivis (condition de zone). */
  trackers?: LocationTracker[];
  onChange: (conditions: Condition[]) => void;
}) {
  const sensors = measuringDevices(devices);
  const detecting = cameras.filter((c) => cameraDetects(c, 'motion'));
  const replace = (i: number, c: Condition) => onChange(conditions.map((x, j) => (j === i ? c : x)));
  const add = (c: Condition) => onChange([...conditions, c]);
  return (
    <div className="flex flex-col gap-3">
      {conditions.length === 0 && <p className="text-sm text-ink-2">Aucune condition pour l'instant.</p>}
      {conditions.map((c, i) => (
        <div key={i} className="flex items-start gap-2">
          <div className="min-w-0 flex-1">
            {c.type === 'time_between' ? (
              <div className="grid grid-cols-2 gap-2">
                <Input aria-label="Début" type="time" value={c.start} onChange={(e) => replace(i, { ...c, start: e.target.value })} />
                <Input aria-label="Fin" type="time" value={c.end} onChange={(e) => replace(i, { ...c, end: e.target.value })} />
              </div>
            ) : c.type === 'daylight' ? (
              <Select aria-label="Jour ou nuit" value={c.daylight ? 'day' : 'night'} onChange={(e) => replace(i, { ...c, daylight: e.target.value === 'day' })}>
                <option value="day">Il fait jour (entre le lever et le coucher du soleil)</option>
                <option value="night">Il fait nuit (entre le coucher et le lever du soleil)</option>
              </Select>
            ) : c.type === 'measurement' ? (
              <MeasurementEditor value={c} devices={sensors} onChange={(v) => replace(i, { ...v, type: 'measurement' })} />
            ) : c.type === 'weather' ? (
              <div className="grid grid-cols-2 gap-2">
                <Select aria-label="Donnée météo" className="col-span-2" value={c.field} onChange={(e) => replace(i, { ...c, field: e.target.value })}>
                  <option value="temperature">Température</option>
                  <option value="apparent_temperature">Ressenti</option>
                  <option value="wind_speed">Vent</option>
                  <option value="wind_gusts">Rafales</option>
                  <option value="precipitation">Précipitations</option>
                  <option value="humidity">Humidité</option>
                  <optgroup label="Pollens (grains/m³)">
                    {taxa.map((t) => (
                      <option key={t.id} value={`${t.id}_pollen`}>
                        Pollens : {t.label.toLowerCase()}
                      </option>
                    ))}
                  </optgroup>
                </Select>
                <Select aria-label="Opérateur" value={c.op} onChange={(e) => replace(i, { ...c, op: e.target.value as CompareOp })}>
                  {ops.map((o) => (
                    <option key={o}>{o}</option>
                  ))}
                </Select>
                <Input aria-label="Valeur" type="number" value={c.value} onChange={(e) => replace(i, { ...c, value: Number(e.target.value) })} />
              </div>
            ) : c.type === 'zone' ? (
              <ZoneConditionEditor value={c} trackers={trackers} onChange={(v) => replace(i, v)} />
            ) : c.type === 'camera_activity' ? (
              <CameraActivityEditor value={c} options={cameraOptions(cameras, c.detection)} onChange={(v) => replace(i, v)} />
            ) : c.type === 'house_mode' ? (
              <fieldset className="flex flex-wrap items-center gap-x-4 gap-y-2">
                <legend className="sr-only">Modes de la maison acceptés</legend>
                <span className="text-sm text-ink-2">Mode de la maison :</span>
                {houseModeOrder.map((m) => (
                  <label key={m} className="inline-flex items-center gap-1.5 text-sm text-ink">
                    <input
                      type="checkbox"
                      className="size-4 accent-accent"
                      checked={c.modes.includes(m)}
                      onChange={(e) => replace(i, { ...c, modes: e.target.checked ? houseModeOrder.filter((o) => o === m || c.modes.includes(o)) : c.modes.filter((o) => o !== m) })}
                    />
                    {houseModes[m].label}
                  </label>
                ))}
              </fieldset>
            ) : (
              <p className="text-sm text-ink-2">Capteur à jour</p>
            )}
          </div>
          <Button size="icon" variant="ghost" aria-label="Retirer la condition" onClick={() => onChange(conditions.filter((_, j) => j !== i))}>
            <Trash2 className="size-4" />
          </Button>
        </div>
      ))}
      <div className="flex flex-wrap gap-2">
        <Button size="sm" onClick={() => add({ type: 'time_between', start: '22:00', end: '07:00' })}>
          + Plage horaire
        </Button>
        <Button size="sm" onClick={() => add({ type: 'daylight', daylight: false })}>
          + Jour ou nuit
        </Button>
        {sensors[0] && (
          <Button size="sm" onClick={() => add({ type: 'measurement', device_id: sensors[0]!.id, kind: 'temperature', op: '>', value: 25 })}>
            + Mesure
          </Button>
        )}
        <Button size="sm" onClick={() => add({ type: 'weather', field: 'temperature', op: '>', value: 30 })}>
          + Météo
        </Button>
        {cameras[0] && (
          <Button size="sm" onClick={() => add({ type: 'camera_activity', camera_id: (detecting[0] ?? cameras[0])!.id, detection: 'motion', within_minutes: 30, detected: false })}>
            + Activité caméra
          </Button>
        )}
        <Button size="sm" onClick={() => add({ type: 'house_mode', modes: ['away', 'vacation'] })}>
          + Mode de la maison
        </Button>
        <Button size="sm" onClick={() => add({ type: 'zone', tracker_id: null, center: null, radius_meters: DEFAULT_ZONE_RADIUS, inside: true })}>
          + Position d’un téléphone
        </Button>
      </div>
    </div>
  );
}

/** Nouvelle action d'un type, réglée sur le premier équipement ou la première caméra disponible. */
export function newAction(type: Action['type'], devices: Device[], cameras: CameraView[]): Action | null {
  const commandable = commandableDevices(devices)[0];
  switch (type) {
    case 'notify':
      return { type, severity: 'warning', message: '' };
    case 'log_event':
      return { type, message: '' };
    case 'delay':
      return { type, seconds: 60 };
    case 'device_command':
      return commandable ? { type, device_id: commandable.id, command: commandable.kind === 'switch' ? 'off' : 'close' } : null;
    case 'climate_control': {
      const ac = climateDevices(devices)[0];
      return ac ? { type, device_id: ac.id, settings: { power: false } } : null;
    }
    case 'record_camera':
      return cameras[0] ? { type, camera_id: cameras[0].id, seconds: null } : null;
    case 'set_house_mode':
      return { type, mode: 'away' };
    case 'if':
      return { type, conditions: [], then: [], else: [] };
  }
}

/** Réglages d'une action (hors « Si / Sinon », dont les conditions ont leur propre éditeur). */
export function ActionEditor({
  action,
  trigger,
  devices,
  cameras,
  onChange,
}: {
  action: Exclude<Action, { type: 'if' }>;
  trigger: Trigger;
  devices: Device[];
  cameras: CameraView[];
  onChange: (action: Action) => void;
}) {
  const a = action;
  const update = (patch: Partial<Action>) => onChange({ ...a, ...patch } as Action);
  const commandables = commandableDevices(devices);
  return (
    <div className="flex flex-col gap-2">
      {a.type === 'log_event' && <Input aria-label="Message" value={a.message} placeholder="Message" onChange={(e) => update({ message: e.target.value })} />}
      {a.type === 'notify' && (
        <>
          <Input
            aria-label="Message"
            value={a.message}
            placeholder={trigger.type === 'camera' ? 'Message — {camera} : nom de la caméra' : trigger.type === 'zone' ? 'Message — {phone} : nom du téléphone' : 'Message'}
            onChange={(e) => update({ message: e.target.value })}
          />
          {cameras.length > 0 && (
            <Select aria-label="Photo jointe" value={photoValue(a.photo)} onChange={(e) => update({ photo: parsePhoto(e.target.value) })}>
              <option value="">Sans photo</option>
              {trigger.type === 'camera' && <option value="trigger">Photo de la caméra du déclencheur</option>}
              {cameras.map((c) => (
                <option key={c.id} value={c.id} disabled={!cameraHasPhoto(c)}>
                  Photo de « {c.name} »{cameraHasPhoto(c) ? '' : ' (détection désactivée)'}
                </option>
              ))}
            </Select>
          )}
        </>
      )}
      {a.type === 'delay' && <Input aria-label="Délai (s)" type="number" min={1} max={3600} value={a.seconds} onChange={(e) => update({ seconds: Number(e.target.value) })} />}
      {a.type === 'device_command' && (
        <div className="grid grid-cols-2 gap-2">
          <Select
            aria-label="Équipement"
            value={a.device_id}
            onChange={(e) => {
              const allowed = scenarioCommandsFor(devices.find((d) => d.id === e.target.value));
              const command = allowed.includes(a.command) ? a.command : (allowed[1] ?? allowed[0]);
              update({ device_id: e.target.value, command, value: command === 'set_position' ? a.value : null });
            }}
          >
            {commandables.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
              </option>
            ))}
          </Select>
          <Select
            aria-label="Commande"
            value={a.command}
            onChange={(e) => {
              const command = e.target.value as DeviceCommand;
              update({ command, value: command === 'set_position' ? (a.value ?? 50) : null });
            }}
          >
            {scenarioCommandsFor(devices.find((d) => d.id === a.device_id)).map((c) => (
              <option key={c} value={c}>
                {commandLabels[c]}
              </option>
            ))}
          </Select>
          {a.command === 'set_position' && (
            <Input
              className="col-span-2"
              aria-label="Position (%, 0 = fermé, 100 = ouvert)"
              type="number"
              min={0}
              max={100}
              placeholder="Position en % (100 = ouvert)"
              value={a.value ?? ''}
              onChange={(e) => update({ value: e.target.value === '' ? null : Number(e.target.value) })}
            />
          )}
        </div>
      )}
      {a.type === 'climate_control' && <ClimateActionEditor action={a} devices={devices} onChange={onChange} />}
      {a.type === 'record_camera' && (
        <div className="grid grid-cols-2 gap-2">
          <Select aria-label="Caméra" value={a.camera_id} onChange={(e) => update({ camera_id: e.target.value })}>
            {cameras.map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </Select>
          <Input
            aria-label="Durée (s, vide = par défaut)"
            type="number"
            min={10}
            max={1800}
            placeholder="Durée par défaut"
            value={a.seconds ?? ''}
            onChange={(e) => update({ seconds: e.target.value === '' ? null : Number(e.target.value) })}
          />
        </div>
      )}
      {a.type === 'set_house_mode' && (
        <Select aria-label="Mode à appliquer" value={a.mode} onChange={(e) => update({ mode: e.target.value as HouseMode })}>
          {houseModeOrder.map((m) => (
            <option key={m} value={m}>
              {houseModes[m].label}
            </option>
          ))}
        </Select>
      )}
    </div>
  );
}

function MeasurementEditor({
  value,
  devices,
  onChange,
}: {
  value: { device_id: string; kind: string; op: CompareOp; value: number };
  devices: Device[];
  onChange: (v: { device_id: string; kind: string; op: CompareOp; value: number }) => void;
}) {
  return (
    <div className="grid grid-cols-2 gap-2">
      <Select aria-label="Capteur" value={value.device_id} onChange={(e) => onChange({ ...value, device_id: e.target.value })}>
        {devices.map((d) => (
          <option key={d.id} value={d.id}>
            {d.name}
          </option>
        ))}
      </Select>
      <Select aria-label="Mesure" value={value.kind} onChange={(e) => onChange({ ...value, kind: e.target.value })}>
        <option value="temperature">Température</option>
        <option value="humidity">Humidité</option>
        <option value="battery">Batterie</option>
        <option value="smoke">Fumée (1 = détectée)</option>
      </Select>
      <Select aria-label="Opérateur" value={value.op} onChange={(e) => onChange({ ...value, op: e.target.value as CompareOp })}>
        {ops.map((o) => (
          <option key={o}>{o}</option>
        ))}
      </Select>
      <Input aria-label="Seuil" type="number" step="0.1" value={value.value} onChange={(e) => onChange({ ...value, value: Number(e.target.value) })} />
    </div>
  );
}

type SunTrigger = Extract<Trigger, { type: 'sun' }>;

function SunTriggerEditor({ value, onChange }: { value: SunTrigger; onChange: (v: SunTrigger) => void }) {
  const weather = useQuery({ queryKey: keys.weather, queryFn: api.weather });
  // Sens conservé à part : « avant » reste choisi tant que le décalage vaut 0.
  const [before, setBefore] = useState(value.offset_minutes < 0);
  const minutes = Math.abs(value.offset_minutes);
  const setOffset = (m: number, isBefore: boolean) => onChange({ ...value, offset_minutes: isBefore ? -m : m });
  const today = weather.data?.snapshot?.data.daily.find((d) => d.date === isoDay(new Date()));
  const sunTime = (value.event === 'sunrise' ? today?.sunrise : today?.sunset)?.slice(11, 16);
  const shifted = sunTime ? shiftTime(sunTime, value.offset_minutes) : null;
  return (
    <div className="flex flex-col gap-2">
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        <Input aria-label="Décalage (minutes)" type="number" min={0} max={180} value={minutes} onChange={(e) => setOffset(Number(e.target.value), before)} />
        <Select
          aria-label="Avant ou après"
          value={before ? 'before' : 'after'}
          onChange={(e) => {
            setBefore(e.target.value === 'before');
            setOffset(minutes, e.target.value === 'before');
          }}
        >
          <option value="after">après le</option>
          <option value="before">avant le</option>
        </Select>
        <Select aria-label="Moment" value={value.event} onChange={(e) => onChange({ ...value, event: e.target.value as SunEvent })}>
          <option value="sunrise">lever du soleil</option>
          <option value="sunset">coucher du soleil</option>
        </Select>
      </div>
      <p className="text-xs text-ink-2">
        {weather.data && !weather.data.configured
          ? 'Renseignez d’abord la position de la maison (Configuration › Météo) : les heures du soleil en dépendent.'
          : 'Heures recalculées chaque jour pour la position de la maison, sans service externe. Décalage de 3 h au plus.'}
        {shifted &&
          ` Aujourd’hui : ${sunEventLabels[value.event]} à ${sunTime}, déclenchement vers ${shifted.time}${shifted.dayShift > 0 ? ' (le lendemain)' : shifted.dayShift < 0 ? ' (la veille)' : ''}.`}
      </p>
    </div>
  );
}

type CameraActivityCondition = Extract<Condition, { type: 'camera_activity' }>;

function CameraActivityEditor({ value, options, onChange }: { value: CameraActivityCondition; options: ReactNode; onChange: (v: CameraActivityCondition) => void }) {
  return (
    <div className="grid grid-cols-2 gap-2">
      <Select aria-label="Caméra de la condition" value={value.camera_id} onChange={(e) => onChange({ ...value, camera_id: e.target.value })}>
        {options}
      </Select>
      <Select aria-label="Présence" value={value.detected ? 'yes' : 'no'} onChange={(e) => onChange({ ...value, detected: e.target.value === 'yes' })}>
        <option value="yes">Détecté</option>
        <option value="no">Aucun(e)</option>
      </Select>
      <Select aria-label="Détection" value={value.detection} onChange={(e) => onChange({ ...value, detection: e.target.value as Detection })}>
        {(Object.keys(detectionLabels) as Detection[]).map((d) => (
          <option key={d} value={d}>
            {detectionLabels[d].toLowerCase()}
          </option>
        ))}
      </Select>
      <Input
        aria-label="Depuis (minutes)"
        title="Fenêtre d'observation en minutes"
        type="number"
        min={1}
        max={1440}
        value={value.within_minutes}
        onChange={(e) => onChange({ ...value, within_minutes: Number(e.target.value) })}
      />
    </div>
  );
}

/** Réglages d'un climatiseur : seuls les champs choisis sont envoyés, les autres restent inchangés. */
function ClimateActionEditor({
  action,
  devices,
  onChange,
}: {
  action: Extract<Action, { type: 'climate_control' }>;
  devices: Device[];
  onChange: (action: Action) => void;
}) {
  const s = action.settings;
  const set = <K extends keyof ClimateSettings>(key: K, value: ClimateSettings[K] | undefined) => {
    const settings: ClimateSettings = { ...s };
    if (value === undefined) delete settings[key];
    else settings[key] = value;
    onChange({ ...action, settings });
  };
  return (
    <div className="grid grid-cols-2 gap-2">
      <Select className="col-span-2" aria-label="Climatiseur" value={action.device_id} onChange={(e) => onChange({ ...action, device_id: e.target.value })}>
        {climateDevices(devices).map((d) => (
          <option key={d.id} value={d.id}>
            {d.name}
          </option>
        ))}
      </Select>
      <Select
        aria-label="Marche / arrêt"
        value={s.power === undefined ? '' : s.power ? 'on' : 'off'}
        onChange={(e) => set('power', e.target.value === '' ? undefined : e.target.value === 'on')}
      >
        <option value="">Marche : inchangée</option>
        <option value="on">Allumer</option>
        <option value="off">Éteindre</option>
      </Select>
      <Select aria-label="Mode" value={s.mode ?? ''} onChange={(e) => set('mode', (e.target.value || undefined) as ClimateMode | undefined)}>
        <option value="">Mode : inchangé</option>
        {climateModes.map((m) => (
          <option key={m} value={m}>
            {climateModeLabels[m]}
          </option>
        ))}
      </Select>
      <Input
        aria-label="Consigne (°C)"
        type="number"
        min={5}
        max={40}
        step={0.5}
        placeholder="Consigne : inchangée"
        value={s.target_temperature ?? ''}
        onChange={(e) => set('target_temperature', e.target.value === '' ? undefined : Number(e.target.value))}
      />
      <Select aria-label="Ventilation" value={s.fan ?? ''} onChange={(e) => set('fan', (e.target.value || undefined) as FanSpeed | undefined)}>
        <option value="">Ventilation : inchangée</option>
        {fanSpeeds.map((f) => (
          <option key={f} value={f}>
            Ventilation {fanSpeedLabels[f].toLowerCase()}
          </option>
        ))}
      </Select>
    </div>
  );
}
