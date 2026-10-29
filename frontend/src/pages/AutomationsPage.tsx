import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { CheckCircle2, Octagon, Pencil, Plus, Trash2, Workflow } from 'lucide-react';
import { useState, type ReactNode } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminOnly } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, FormError, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { alertKindLabels, alertKindOrder } from '@/features/alerts/kinds';
import { describeTrigger, parsePhoto, photoValue, shiftTime, sunEventLabels } from '@/features/automations/scenario';
import { commandLabels, scenarioCommands, scenarioCommandsFor } from '@/features/devices/commands';
import { cameraDetects, cameraEventLabels, cameraHasPhoto, detectionLabels, needsDetection } from '@/features/cameras/Detection';
import { houseModeOrder, houseModes } from '@/features/house/HouseMode';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { isoDay, taxa } from '@/lib/pollen';
import type { Action, AlertKind, AutomationInput, AutomationRule, AutomationRun, CameraEvent, CompareOp, Condition, Detection, Device, DeviceCommand, HouseMode, SunEvent, Trigger } from '@/types/api';

const runLabels: Record<AutomationRun['status'], { label: string; tone: 'good' | 'warning' | 'critical' | 'neutral' }> = {
  success: { label: 'Succès', tone: 'good' },
  partial: { label: 'Partiel', tone: 'warning' },
  skipped: { label: 'Conditions non remplies', tone: 'neutral' },
  failed: { label: 'Échec', tone: 'critical' },
  blocked: { label: 'Bloqué', tone: 'warning' },
};

export function AutomationsPage() {
  const qc = useQueryClient();
  const { isAdmin } = useAuth();
  const { push } = useToast();
  const rules = useQuery({ queryKey: keys.automations, queryFn: api.automations });
  const runs = useQuery({ queryKey: keys.automationRuns, queryFn: () => api.automationRuns() });
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras });
  const emergency = useQuery({ queryKey: keys.emergency, queryFn: api.emergencyStop });
  const [editing, setEditing] = useState<AutomationRule | 'new' | null>(null);
  const [deleting, setDeleting] = useState<AutomationRule | null>(null);
  const [confirmStop, setConfirmStop] = useState(false);

  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.setAutomationEnabled(id, enabled),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.automations }),
    onError: (e) => push({ title: 'Activation refusée', message: errorMessage(e), tone: 'error' }),
  });
  const setStop = useMutation({
    mutationFn: (active: boolean) => api.setEmergencyStop(active),
    onSuccess: () => {
      setConfirmStop(false);
      void qc.invalidateQueries({ queryKey: keys.emergency });
      void qc.invalidateQueries({ queryKey: keys.settings });
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteAutomation(id),
    onSuccess: () => {
      setDeleting(null);
      void qc.invalidateQueries({ queryKey: keys.automations });
    },
  });
  const stopActive = emergency.data?.active ?? false;

  return (
    <>
      <PageHeader
        title="Scénarios"
        description="Déclencheurs, conditions et actions — validés avant activation, fréquence limitée"
        actions={
          <AdminOnly>
            <Button variant="primary" size="sm" onClick={() => setEditing('new')}>
              <Plus className="size-4" aria-hidden /> Nouveau scénario
            </Button>
          </AdminOnly>
        }
      />

      <Card className={stopActive ? 'mb-5 border-critical/50' : 'mb-5'}>
        <CardBody className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div className="flex items-start gap-3">
            <Octagon className={stopActive ? 'size-6 text-critical' : 'size-6 text-muted'} aria-hidden />
            <div>
              <p className="font-medium text-ink">Arrêt d'urgence {stopActive ? 'ACTIF' : 'inactif'}</p>
              <p className="text-sm text-ink-2">
                {stopActive
                  ? 'Aucune commande physique ne peut être déclenchée par un scénario. Les notifications restent actives.'
                  : 'Coupe immédiatement toutes les commandes automatisées vers les équipements.'}
              </p>
            </div>
          </div>
          {isAdmin && (
            <Button variant={stopActive ? 'secondary' : 'danger'} onClick={() => (stopActive ? setStop.mutate(false) : setConfirmStop(true))} loading={setStop.isPending}>
              {stopActive ? 'Lever l’arrêt d’urgence' : 'Activer l’arrêt d’urgence'}
            </Button>
          )}
        </CardBody>
      </Card>

      {rules.isLoading && <LoadingState />}
      {rules.isError && <ErrorState error={rules.error} onRetry={() => void rules.refetch()} />}
      {rules.data && rules.data.length === 0 && (
        <EmptyState
          icon={<Workflow className="size-6" />}
          title="Aucun scénario"
          description="Exemples : alerter si la chambre des jumeaux passe sous 17 °C, recevoir une photo quand la caméra détecte un mouvement la nuit, signaler une caméra hors ligne, fermer les volets en cas de forte chaleur."
        />
      )}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        {rules.data?.map((rule) => (
          <Card key={rule.id}>
            <CardHeader
              title={rule.name}
              description={rule.description ?? undefined}
              actions={
                <AdminOnly fallback={<Badge tone={rule.enabled ? 'good' : 'neutral'}>{rule.enabled ? 'Actif' : 'Inactif'}</Badge>}>
                  <Switch checked={rule.enabled} onCheckedChange={(enabled) => toggle.mutate({ id: rule.id, enabled })} label={rule.enabled ? 'Actif' : 'Inactif'} />
                </AdminOnly>
              }
            />
            <CardBody className="flex flex-col gap-2 text-sm">
              <p className="text-ink">
                <span className="text-ink-2">Quand : </span>
                {describeTrigger(rule.definition.trigger, devices.data ?? [], cameras.data ?? [])}
              </p>
              {rule.definition.conditions.length > 0 && (
                <p className="text-ink-2">{rule.definition.conditions.length} condition(s) supplémentaire(s)</p>
              )}
              <p className="text-ink-2">
                Actions : {rule.definition.actions.map((a) => actionLabels[a.type]).join(', ')} · intervalle minimal {rule.min_interval_seconds} s
              </p>
              <p className="text-xs text-muted">Dernière exécution : {rule.last_run_at ? <TimeAgo iso={rule.last_run_at} /> : 'jamais'}</p>
              <AdminOnly>
                <div className="flex gap-2">
                  <Button size="sm" onClick={() => setEditing(rule)}>
                    <Pencil className="size-4" aria-hidden /> Modifier
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setDeleting(rule)}>
                    <Trash2 className="size-4" aria-hidden /> Supprimer
                  </Button>
                </div>
              </AdminOnly>
            </CardBody>
          </Card>
        ))}
      </div>

      <Card className="mt-5">
        <CardHeader title="Journal d'exécution" />
        <CardBody>
          {runs.data && runs.data.length === 0 ? (
            <EmptyState title="Aucune exécution" />
          ) : (
            <ul className="flex flex-col divide-y divide-line">
              {runs.data?.map((run) => (
                <li key={run.id} className="flex flex-wrap items-center gap-2 py-2 text-sm">
                  <span className="w-28 text-xs text-muted">
                    <TimeAgo iso={run.started_at} />
                  </span>
                  <span className="text-ink">{rules.data?.find((r) => r.id === run.rule_id)?.name ?? 'Scénario supprimé'}</span>
                  <Badge tone={runLabels[run.status].tone}>{runLabels[run.status].label}</Badge>
                  {run.error && <span className="text-xs text-ink-2">{run.error}</span>}
                </li>
              ))}
            </ul>
          )}
        </CardBody>
      </Card>

      {editing && <RuleDialog rule={editing === 'new' ? null : editing} devices={devices.data ?? []} onClose={() => setEditing(null)} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={`Supprimer « ${deleting?.name} » ?`}
        description="Le scénario et son journal d'exécution seront supprimés."
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting.id)}
      />
      <ConfirmDialog
        open={confirmStop}
        onOpenChange={setConfirmStop}
        title="Activer l'arrêt d'urgence ?"
        description="Toutes les commandes physiques déclenchées par les scénarios seront bloquées jusqu'à la levée de l'arrêt."
        confirmLabel="Activer l'arrêt"
        loading={setStop.isPending}
        onConfirm={() => setStop.mutate(true)}
      />
    </>
  );
}

const actionLabels: Record<Action['type'], string> = {
  notify: 'notification',
  log_event: 'journal',
  device_command: 'commande d’équipement',
  delay: 'délai',
  record_camera: 'enregistrement vidéo',
  set_house_mode: 'mode de la maison',
};

const ops: CompareOp[] = ['<', '<=', '>', '>='];

function defaultRule(devices: Device[]): AutomationInput {
  const sensor = devices.find((d) => d.kind === 'sensor');
  return {
    name: '',
    description: null,
    enabled: false,
    min_interval_seconds: 1800,
    definition: {
      trigger: sensor ? { type: 'measurement', device_id: sensor.id, kind: 'temperature', op: '<', value: 17 } : { type: 'interval', minutes: 60 },
      conditions: [],
      actions: [{ type: 'notify', severity: 'warning', message: '' }],
    },
  };
}

function RuleDialog({ rule, devices, onClose }: { rule: AutomationRule | null; devices: Device[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [form, setForm] = useState<AutomationInput>(() =>
    rule
      ? { name: rule.name, description: rule.description, enabled: rule.enabled, min_interval_seconds: rule.min_interval_seconds, definition: rule.definition }
      : defaultRule(devices),
  );
  const [validation, setValidation] = useState<string | null>(null);
  const save = useMutation({
    mutationFn: () => (rule ? api.updateAutomation(rule.id, form) : api.createAutomation(form)),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.automations });
      onClose();
    },
  });
  const validate = useMutation({
    mutationFn: () => api.validateAutomation(form),
    onSuccess: (r) => setValidation(r.valid ? 'Scénario valide.' : r.errors.map((e) => `${e.field} : ${e.message}`).join(' ; ')),
  });
  const def = form.definition;
  const setDef = (patch: Partial<typeof def>) => setForm({ ...form, definition: { ...def, ...patch } });
  const sensors = devices.filter((d) => !['shutter', 'garage_door', 'gate'].includes(d.kind));
  const commandables = devices.filter((d) => scenarioCommands[d.kind]);
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras }).data ?? [];
  const error = save.error instanceof ApiError ? save.error : null;

  const detecting = cameras.filter((c) => cameraDetects(c, 'motion'));
  const setTriggerType = (type: Trigger['type']) => {
    const first = sensors[0]?.id ?? '';
    const t: Trigger =
      type === 'measurement'
        ? { type, device_id: first, kind: 'temperature', op: '<', value: 17 }
        : type === 'schedule'
          ? { type, at: '07:00', days: [] }
          : type === 'interval'
            ? { type, minutes: 60 }
            : type === 'sun'
              ? { type, event: 'sunset', offset_minutes: 0, days: [] }
              : type === 'camera'
              ? detecting[0]
                ? { type, camera_id: detecting[0].id, event: 'motion' }
                : { type, camera_id: cameras[0]?.id ?? null, event: 'offline' }
              : type === 'house_mode'
                ? { type, mode: 'away' }
                : { type, kind: null };
    // Mouvement : notifications espacées de 5 minutes par défaut.
    const interval = type === 'camera' && !rule ? 300 : form.min_interval_seconds;
    setForm({ ...form, min_interval_seconds: interval, definition: { ...def, trigger: t } });
  };
  const cameraOptions = (event: CameraEvent | Detection) =>
    cameras.map((c) => (
      <option key={c.id} value={c.id}>
        {c.name}
        {cameraDetects(c, event) ? '' : event === 'person' ? ' (détection ONVIF désactivée)' : ' (détection désactivée)'}
      </option>
    ));

  return (
    <Dialog
      open
      wide
      onOpenChange={(o) => !o && onClose()}
      title={rule ? `Modifier « ${rule.name} »` : 'Nouveau scénario'}
      description="Un scénario n'est activé qu'après validation complète. Les commandes physiques (volets, prises) sont bloquées pendant un arrêt d'urgence."
      footer={
        <>
          <Button onClick={() => validate.mutate()} loading={validate.isPending}>
            <CheckCircle2 className="size-4" aria-hidden /> Valider
          </Button>
          <Button onClick={onClose}>Annuler</Button>
          <Button variant="primary" loading={save.isPending} disabled={!form.name.trim()} onClick={() => save.mutate()}>
            Enregistrer
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <Field label="Nom" error={error?.fieldMessage('name')}>
            {(p) => <Input {...p} value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} autoFocus />}
          </Field>
          <Field label="Intervalle minimal entre deux exécutions (s)" error={error?.fieldMessage('min_interval_seconds')}>
            {(p) => <Input {...p} type="number" min={10} value={form.min_interval_seconds} onChange={(e) => setForm({ ...form, min_interval_seconds: Number(e.target.value) })} />}
          </Field>
        </div>
        <Field label="Description">
          {(p) => <Input {...p} value={form.description ?? ''} onChange={(e) => setForm({ ...form, description: e.target.value || null })} />}
        </Field>

        <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
          <legend className="px-1 text-sm font-medium text-ink">Déclencheur</legend>
          <Select aria-label="Type de déclencheur" value={def.trigger.type} onChange={(e) => setTriggerType(e.target.value as Trigger['type'])}>
            <option value="measurement">Mesure franchissant un seuil</option>
            <option value="schedule">Horaire</option>
            <option value="interval">Intervalle régulier</option>
            <option value="sun">Lever ou coucher du soleil</option>
            <option value="alert">Nouvelle alerte</option>
            <option value="camera" disabled={cameras.length === 0}>
              Événement caméra (mouvement, personne, connexion)
            </option>
            <option value="house_mode">Changement de mode de la maison</option>
          </Select>
          {def.trigger.type === 'house_mode' && (
            <div className="flex flex-col gap-2">
              <Select
                aria-label="Nouveau mode"
                value={def.trigger.mode ?? ''}
                onChange={(e) => setDef({ trigger: { type: 'house_mode', mode: (e.target.value || null) as HouseMode | null } })}
              >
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
          {def.trigger.type === 'camera' && (
            <div className="flex flex-col gap-2">
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <Select
                  aria-label="Événement"
                  value={def.trigger.event}
                  onChange={(e) => def.trigger.type === 'camera' && setDef({ trigger: { ...def.trigger, event: e.target.value as CameraEvent } })}
                >
                  {(Object.keys(cameraEventLabels) as CameraEvent[]).map((ev) => (
                    <option key={ev} value={ev}>
                      {cameraEventLabels[ev]}
                    </option>
                  ))}
                </Select>
                <Select
                  aria-label="Caméra"
                  value={def.trigger.camera_id ?? ''}
                  onChange={(e) => def.trigger.type === 'camera' && setDef({ trigger: { ...def.trigger, camera_id: e.target.value || null } })}
                >
                  <option value="">Toutes les caméras</option>
                  {cameraOptions(def.trigger.event)}
                </Select>
              </div>
              {needsDetection(def.trigger.event) && (
                <p className="text-xs text-ink-2">
                  Détection réglée dans l'application de la caméra (zones, sensibilité) et transmise par ONVIF, ou, pour le mouvement, analyse de l'image par le serveur. Déclenché au début de chaque détection ; l'intervalle minimal évite les rafales.
                  {def.trigger.event === 'person'
                    ? !cameras.some((c) => c.onvif_enabled) && ' Aucune caméra n’a encore la détection ONVIF activée (Configuration › Caméras).'
                    : detecting.length === 0 && ' Aucune caméra ne détecte encore les mouvements : activez ONVIF ou l’analyse de l’image (Configuration › Caméras).'}
                </p>
              )}
            </div>
          )}
          {def.trigger.type === 'measurement' && (
            <MeasurementEditor
              value={def.trigger}
              devices={sensors}
              onChange={(v) => setDef({ trigger: { ...v, type: 'measurement' } })}
            />
          )}
          {def.trigger.type === 'schedule' && (
            <Field label="Heure (HH:MM, fuseau configuré)">
              {(p) => <Input {...p} type="time" value={def.trigger.type === 'schedule' ? def.trigger.at : ''} onChange={(e) => setDef({ trigger: { type: 'schedule', at: e.target.value, days: [] } })} />}
            </Field>
          )}
          {def.trigger.type === 'interval' && (
            <Field label="Toutes les (minutes)">
              {(p) => <Input {...p} type="number" min={1} value={def.trigger.type === 'interval' ? def.trigger.minutes : 60} onChange={(e) => setDef({ trigger: { type: 'interval', minutes: Number(e.target.value) } })} />}
            </Field>
          )}
          {def.trigger.type === 'sun' && <SunTriggerEditor value={def.trigger} onChange={(trigger) => setDef({ trigger })} />}
          {def.trigger.type === 'alert' && (
            <Select aria-label="Type d'alerte" value={def.trigger.kind ?? ''} onChange={(e) => setDef({ trigger: { type: 'alert', kind: (e.target.value || null) as AlertKind | null } })}>
              <option value="">N'importe quelle alerte</option>
              {alertKindOrder.map((k) => (
                <option key={k} value={k}>
                  {alertKindLabels[k]}
                </option>
              ))}
            </Select>
          )}
        </fieldset>

        <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
          <legend className="px-1 text-sm font-medium text-ink">Conditions (toutes requises)</legend>
          {def.conditions.map((c, i) => (
            <div key={i} className="flex items-start gap-2">
              <div className="flex-1">
                {c.type === 'time_between' ? (
                  <div className="grid grid-cols-2 gap-2">
                    <Input aria-label="Début" type="time" value={c.start} onChange={(e) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? { ...c, start: e.target.value } : x)) })} />
                    <Input aria-label="Fin" type="time" value={c.end} onChange={(e) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? { ...c, end: e.target.value } : x)) })} />
                  </div>
                ) : c.type === 'daylight' ? (
                  <Select aria-label="Jour ou nuit" value={c.daylight ? 'day' : 'night'} onChange={(e) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? { ...c, daylight: e.target.value === 'day' } : x)) })}>
                    <option value="day">Il fait jour (entre le lever et le coucher du soleil)</option>
                    <option value="night">Il fait nuit (entre le coucher et le lever du soleil)</option>
                  </Select>
                ) : c.type === 'measurement' ? (
                  <MeasurementEditor value={c} devices={sensors} onChange={(v) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? { ...v, type: 'measurement' } : x)) })} />
                ) : c.type === 'weather' ? (
                  <div className="grid grid-cols-3 gap-2">
                    <Select aria-label="Donnée météo" value={c.field} onChange={(e) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? { ...c, field: e.target.value } : x)) })}>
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
                    <Select aria-label="Opérateur" value={c.op} onChange={(e) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? { ...c, op: e.target.value as CompareOp } : x)) })}>
                      {ops.map((o) => (
                        <option key={o}>{o}</option>
                      ))}
                    </Select>
                    <Input aria-label="Valeur" type="number" value={c.value} onChange={(e) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? { ...c, value: Number(e.target.value) } : x)) })} />
                  </div>
                ) : c.type === 'camera_activity' ? (
                  <CameraActivityEditor
                    value={c}
                    options={cameraOptions(c.detection)}
                    onChange={(v) => setDef({ conditions: def.conditions.map((x, j) => (j === i ? v : x)) })}
                  />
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
                          onChange={(e) =>
                            setDef({
                              conditions: def.conditions.map((x, j) =>
                                j === i ? { ...c, modes: e.target.checked ? houseModeOrder.filter((o) => o === m || c.modes.includes(o)) : c.modes.filter((o) => o !== m) } : x,
                              ),
                            })
                          }
                        />
                        {houseModes[m].label}
                      </label>
                    ))}
                  </fieldset>
                ) : (
                  <p className="text-sm text-ink-2">Capteur à jour</p>
                )}
              </div>
              <Button size="icon" variant="ghost" aria-label="Retirer la condition" onClick={() => setDef({ conditions: def.conditions.filter((_, j) => j !== i) })}>
                <Trash2 className="size-4" />
              </Button>
            </div>
          ))}
          <div className="flex flex-wrap gap-2">
            <Button size="sm" onClick={() => setDef({ conditions: [...def.conditions, { type: 'time_between', start: '22:00', end: '07:00' } as Condition] })}>
              + Plage horaire
            </Button>
            <Button size="sm" onClick={() => setDef({ conditions: [...def.conditions, { type: 'daylight', daylight: false }] })}>
              + Jour ou nuit
            </Button>
            {sensors[0] && (
              <Button size="sm" onClick={() => setDef({ conditions: [...def.conditions, { type: 'measurement', device_id: sensors[0]!.id, kind: 'temperature', op: '>', value: 25 }] })}>
                + Mesure
              </Button>
            )}
            <Button size="sm" onClick={() => setDef({ conditions: [...def.conditions, { type: 'weather', field: 'temperature', op: '>', value: 30 }] })}>+ Météo</Button>
            {cameras[0] && (
              <Button
                size="sm"
                onClick={() =>
                  setDef({
                    conditions: [...def.conditions, { type: 'camera_activity', camera_id: (detecting[0] ?? cameras[0])!.id, detection: 'motion', within_minutes: 30, detected: false }],
                  })
                }
              >
                + Activité caméra
              </Button>
            )}
            <Button size="sm" onClick={() => setDef({ conditions: [...def.conditions, { type: 'house_mode', modes: ['away', 'vacation'] }] })}>+ Mode de la maison</Button>
          </div>
        </fieldset>

        <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
          <legend className="px-1 text-sm font-medium text-ink">Actions (dans l'ordre)</legend>
          {def.actions.map((a, i) => {
            const update = (patch: Partial<Action>) => setDef({ actions: def.actions.map((x, j) => (j === i ? ({ ...x, ...patch } as Action) : x)) });
            return (
              <div key={i} className="flex items-start gap-2">
                <div className="grid flex-1 grid-cols-1 gap-2 sm:grid-cols-[10rem_1fr]">
                  <Badge className="self-center justify-self-start">{actionLabels[a.type]}</Badge>
                  {a.type === 'log_event' && <Input aria-label="Message" value={a.message} placeholder="Message" onChange={(e) => update({ message: e.target.value })} />}
                  {a.type === 'notify' && (
                    <div className="flex flex-col gap-2">
                      <Input
                        aria-label="Message"
                        value={a.message}
                        placeholder={def.trigger.type === 'camera' ? 'Message — {camera} : nom de la caméra' : 'Message'}
                        onChange={(e) => update({ message: e.target.value })}
                      />
                      {cameras.length > 0 && (
                        <Select aria-label="Photo jointe" value={photoValue(a.photo)} onChange={(e) => update({ photo: parsePhoto(e.target.value) })}>
                          <option value="">Sans photo</option>
                          {def.trigger.type === 'camera' && <option value="trigger">Photo de la caméra du déclencheur</option>}
                          {cameras.map((c) => (
                            <option key={c.id} value={c.id} disabled={!cameraHasPhoto(c)}>
                              Photo de « {c.name} »{cameraHasPhoto(c) ? '' : ' (détection désactivée)'}
                            </option>
                          ))}
                        </Select>
                      )}
                    </div>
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
                <Button size="icon" variant="ghost" aria-label="Retirer l'action" onClick={() => setDef({ actions: def.actions.filter((_, j) => j !== i) })}>
                  <Trash2 className="size-4" />
                </Button>
              </div>
            );
          })}
          <div className="flex flex-wrap gap-2">
            <Button size="sm" onClick={() => setDef({ actions: [...def.actions, { type: 'notify', severity: 'warning', message: '' }] })}>+ Notification</Button>
            <Button size="sm" onClick={() => setDef({ actions: [...def.actions, { type: 'log_event', message: '' }] })}>+ Journal</Button>
            <Button size="sm" onClick={() => setDef({ actions: [...def.actions, { type: 'delay', seconds: 60 }] })}>+ Délai</Button>
            {commandables[0] && (
              <Button
                size="sm"
                onClick={() =>
                  setDef({ actions: [...def.actions, { type: 'device_command', device_id: commandables[0]!.id, command: commandables[0]!.kind === 'switch' ? 'off' : 'close' }] })
                }
              >
                + Commande d’équipement
              </Button>
            )}
            {cameras[0] && (
              <Button size="sm" onClick={() => setDef({ actions: [...def.actions, { type: 'record_camera', camera_id: cameras[0]!.id, seconds: null }] })}>
                + Enregistrer la caméra
              </Button>
            )}
            <Button size="sm" onClick={() => setDef({ actions: [...def.actions, { type: 'set_house_mode', mode: 'away' }] })}>+ Changer de mode</Button>
          </div>
        </fieldset>
        {validation && <p className="rounded-lg bg-surface-2 p-2 text-sm text-ink">{validation}</p>}
        {error && <FormError message={error.fields.length ? error.fields.map((f) => `${f.field} : ${f.message}`).join(' ; ') : error.message} />}
      </div>
    </Dialog>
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
    <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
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

function CameraActivityEditor({
  value,
  options,
  onChange,
}: {
  value: CameraActivityCondition;
  options: ReactNode;
  onChange: (v: CameraActivityCondition) => void;
}) {
  return (
    <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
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
