import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Check, Pencil, Plus, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { useSearchParams } from 'react-router';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys, type EventFilters } from '@/api/endpoints';
import { AdminOnly } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { StatusBadge, severityStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody } from '@/components/ui/card';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, FormError, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { alertKindLabels as alertKinds, alertKindOrder } from '@/features/alerts/kinds';
import { formatDateTime, kindLabel } from '@/lib/format';
import type { AlertKind, AlertRecord, AlertRule, AlertRuleInput, EventCategory, KindInfo } from '@/types/api';

const categories: Record<EventCategory, string> = {
  mqtt: 'MQTT',
  sensor: 'Capteurs',
  camera: 'Caméras',
  device: 'Équipements',
  automation: 'Scénarios',
  alert: 'Alertes',
  storage: 'Stockage',
  system: 'Système',
  security: 'Sécurité',
  weather: 'Météo',
  config: 'Configuration',
};

export function AlertsPage() {
  const [params, setParams] = useSearchParams();
  const tab = params.get('tab') ?? 'active';
  return (
    <>
      <PageHeader title="Alertes et événements" description="Alertes actives, historique, journal centralisé et règles de déclenchement" />
      <Tabs value={tab} onValueChange={(v) => setParams({ tab: v }, { replace: true })}>
        <TabsList>
          <TabsTrigger value="active">Alertes actives</TabsTrigger>
          <TabsTrigger value="history">Historique des alertes</TabsTrigger>
          <TabsTrigger value="events">Journal d'événements</TabsTrigger>
          <TabsTrigger value="rules">Règles</TabsTrigger>
        </TabsList>
        <TabsContent value="active">
          <AlertList status="active" />
        </TabsContent>
        <TabsContent value="history">
          <AlertList status="all" />
        </TabsContent>
        <TabsContent value="events">
          <EventJournal />
        </TabsContent>
        <TabsContent value="rules">
          <AlertRules />
        </TabsContent>
      </Tabs>
    </>
  );
}

function AlertList({ status }: { status: 'active' | 'all' }) {
  const qc = useQueryClient();
  const { user } = useAuth();
  const [offset, setOffset] = useState(0);
  const alerts = useQuery({ queryKey: keys.alerts(status, offset), queryFn: () => api.alerts(status, 25, offset) });
  const ack = useMutation({
    mutationFn: (id: string) => api.ackAlert(id),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.alertsAll }),
  });
  if (alerts.isLoading) return <LoadingState />;
  if (alerts.isError) return <ErrorState error={alerts.error} onRetry={() => void alerts.refetch()} />;
  const items = alerts.data?.items ?? [];
  if (items.length === 0) return <EmptyState title={status === 'active' ? 'Aucune alerte active' : 'Aucune alerte enregistrée'} />;
  return (
    <div className="flex flex-col gap-3">
      {items.map((a: AlertRecord) => (
        <Card key={a.id}>
          <CardBody className="flex flex-col gap-2 sm:flex-row sm:items-center">
            <div className="flex min-w-0 flex-1 flex-col gap-1">
              <div className="flex flex-wrap items-center gap-2">
                <StatusBadge def={severityStatus(a.severity)} />
                <Badge>{alertKinds[a.kind]}</Badge>
                {a.resolved_at ? <Badge tone="good">Résolue</Badge> : <Badge tone="critical">Active</Badge>}
                {a.acknowledged_at && <Badge tone="neutral">Acquittée par {a.acknowledged_by}</Badge>}
              </div>
              <p className="text-sm text-ink">{a.message}</p>
              <p className="text-xs text-muted">
                Origine : {a.source} · depuis {formatDateTime(a.started_at)}
                {a.resolved_at && ` · résolue ${formatDateTime(a.resolved_at)}`} · notifiée {a.notification_count} fois
              </p>
            </div>
            {!a.resolved_at && !a.acknowledged_at && user && (
              <Button size="sm" onClick={() => ack.mutate(a.id)} loading={ack.isPending && ack.variables === a.id}>
                <Check className="size-4" aria-hidden /> Acquitter
              </Button>
            )}
          </CardBody>
        </Card>
      ))}
      <Pager offset={offset} limit={25} hasMore={alerts.data?.has_more ?? false} onChange={setOffset} />
    </div>
  );
}

function Pager({ offset, limit, hasMore, onChange }: { offset: number; limit: number; hasMore: boolean; onChange: (o: number) => void }) {
  if (offset === 0 && !hasMore) return null;
  return (
    <div className="flex items-center justify-end gap-2">
      <Button size="sm" disabled={offset === 0} onClick={() => onChange(Math.max(0, offset - limit))}>
        Précédent
      </Button>
      <span className="text-sm text-ink-2">Page {Math.floor(offset / limit) + 1}</span>
      <Button size="sm" disabled={!hasMore} onClick={() => onChange(offset + limit)}>
        Suivant
      </Button>
    </div>
  );
}

function EventJournal() {
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const [filters, setFilters] = useState<EventFilters>({ limit: 50, offset: 0, min_severity: 'info' });
  const events = useQuery({ queryKey: keys.events(filters), queryFn: () => api.events(filters), placeholderData: (prev) => prev });
  const set = (patch: Partial<EventFilters>) => setFilters((f) => ({ ...f, ...patch, offset: 0 }));
  return (
    <div className="flex flex-col gap-3">
      <Card>
        <CardBody className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-6">
          <Field label="Catégorie">
            {(p) => (
              <Select {...p} value={filters.category ?? ''} onChange={(e) => set({ category: e.target.value || undefined })}>
                <option value="">Toutes</option>
                {(Object.keys(categories) as EventCategory[]).map((c) => (
                  <option key={c} value={c}>
                    {categories[c]}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Gravité minimale">
            {(p) => (
              <Select {...p} value={filters.min_severity ?? ''} onChange={(e) => set({ min_severity: e.target.value || undefined })}>
                <option value="">Toutes</option>
                <option value="info">Info</option>
                <option value="warning">Avertissement</option>
                <option value="error">Erreur</option>
                <option value="critical">Critique</option>
              </Select>
            )}
          </Field>
          <Field label="Équipement">
            {(p) => (
              <Select {...p} value={filters.device_id ?? ''} onChange={(e) => set({ device_id: e.target.value || undefined })}>
                <option value="">Tous</option>
                {devices.data?.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Du">
            {(p) => <Input {...p} type="datetime-local" onChange={(e) => set({ from: e.target.value ? new Date(e.target.value).toISOString() : undefined })} />}
          </Field>
          <Field label="Au">
            {(p) => <Input {...p} type="datetime-local" onChange={(e) => set({ to: e.target.value ? new Date(e.target.value).toISOString() : undefined })} />}
          </Field>
          <Field label="Recherche">
            {(p) => <Input {...p} type="search" placeholder="Texte du message" onChange={(e) => set({ search: e.target.value || undefined })} />}
          </Field>
        </CardBody>
      </Card>
      {events.isLoading && <LoadingState />}
      {events.isError && <ErrorState error={events.error} onRetry={() => void events.refetch()} />}
      {events.data && events.data.items.length === 0 && <EmptyState title="Aucun événement pour ces filtres" />}
      {events.data && events.data.items.length > 0 && (
        <Card>
          <ul className="flex flex-col divide-y divide-line">
            {events.data.items.map((e) => (
              <li key={e.id} className="flex flex-col gap-1 px-4 py-2.5 sm:flex-row sm:items-center sm:gap-3">
                <span className="w-40 shrink-0 text-xs text-muted tabular" title={formatDateTime(e.ts)}>
                  {formatDateTime(e.ts)}
                </span>
                <StatusBadge def={severityStatus(e.severity)} className="self-start sm:self-auto" />
                <Badge className="self-start sm:self-auto">{categories[e.category] ?? e.category}</Badge>
                <span className="min-w-0 flex-1 text-sm break-words text-ink">{e.message}</span>
                <span className="text-xs text-muted">{e.source}</span>
              </li>
            ))}
          </ul>
        </Card>
      )}
      <Pager offset={filters.offset ?? 0} limit={filters.limit ?? 50} hasMore={events.data?.has_more ?? false} onChange={(offset) => setFilters((f) => ({ ...f, offset }))} />
    </div>
  );
}

const isThresholdKind = (k: AlertKind) => k === 'temperature_low' || k === 'temperature_high' || k === 'measurement_low' || k === 'measurement_high';
const isMeasurementKind = (k: AlertKind) => k === 'measurement_low' || k === 'measurement_high';

/** Unité du seuil d'une règle (°C pour les règles de température). */
function thresholdUnit(rule: Pick<AlertRule, 'kind' | 'measurement_kind'>, kinds: KindInfo[] | undefined): string {
  if (!isMeasurementKind(rule.kind)) return '°C';
  return kinds?.find((k) => k.key === rule.measurement_kind)?.unit ?? '';
}

function AlertRules() {
  const qc = useQueryClient();
  const { push } = useToast();
  const rules = useQuery({ queryKey: keys.alertRules, queryFn: api.alertRules });
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras });
  const kinds = useQuery({ queryKey: keys.kinds, queryFn: api.kinds, staleTime: Infinity });
  const [editing, setEditing] = useState<AlertRule | 'new' | null>(null);
  const [deleting, setDeleting] = useState<AlertRule | null>(null);
  const toggle = useMutation({
    mutationFn: (r: AlertRule) => api.updateAlertRule(r.id, { ...ruleInput(r), enabled: !r.enabled }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.alertRules }),
    onError: (e) => push({ title: 'Modification impossible', message: errorMessage(e), tone: 'error' }),
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteAlertRule(id),
    onSuccess: () => {
      setDeleting(null);
      void qc.invalidateQueries({ queryKey: keys.alertRules });
    },
  });
  if (rules.isLoading) return <LoadingState />;
  if (rules.isError) return <ErrorState error={rules.error} />;
  return (
    <div className="flex flex-col gap-3">
      <AdminOnly>
        <div>
          <Button size="sm" variant="primary" onClick={() => setEditing('new')}>
            <Plus className="size-4" aria-hidden /> Nouvelle règle
          </Button>
        </div>
      </AdminOnly>
      {rules.data?.map((r) => (
        <Card key={r.id}>
          <CardBody className="flex flex-col gap-2 sm:flex-row sm:items-center">
            <div className="min-w-0 flex-1">
              <p className="text-sm font-medium text-ink">{r.name}</p>
              <p className="text-xs text-ink-2">
                {isMeasurementKind(r.kind) && r.measurement_kind ? `${kindLabel(r.measurement_kind)} ${r.kind === 'measurement_low' ? 'sous' : 'au-dessus de'} ${r.threshold} ${thresholdUnit(r, kinds.data)}` : alertKinds[r.kind]}
                {r.threshold !== null && !isMeasurementKind(r.kind) && (r.kind === 'window_open' ? ` · chute de ${r.threshold} °C en 15 min` : ` · seuil ${r.threshold} °C`)}
                {r.hysteresis ? ` · hystérésis ${r.hysteresis} ${thresholdUnit(r, kinds.data)}` : ''}
                {r.device_id && ` · ${devices.data?.find((d) => d.id === r.device_id)?.name ?? 'capteur'}`}
                {` · temporisation ${r.delay_seconds} s`}
                {r.renotify_after_seconds > 0 ? ` · rappel toutes les ${Math.round(r.renotify_after_seconds / 60)} min` : ' · notification unique'}
              </p>
            </div>
            <StatusBadge def={severityStatus(r.severity)} />
            <AdminOnly fallback={<Badge tone={r.enabled ? 'good' : 'neutral'}>{r.enabled ? 'Active' : 'Inactive'}</Badge>}>
              <Switch checked={r.enabled} onCheckedChange={() => toggle.mutate(r)} label={r.enabled ? 'Active' : 'Inactive'} />
              <Button size="sm" variant="ghost" onClick={() => setEditing(r)} aria-label={`Modifier ${r.name}`}>
                <Pencil className="size-4" />
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setDeleting(r)} aria-label={`Supprimer ${r.name}`}>
                <Trash2 className="size-4" />
              </Button>
            </AdminOnly>
          </CardBody>
        </Card>
      ))}
      {editing && (
        <RuleDialog
          rule={editing === 'new' ? null : editing}
          sensors={(devices.data ?? []).filter((d) => !['shutter', 'garage_door', 'gate', 'climate'].includes(d.kind))}
          cameras={cameras.data ?? []}
          kinds={kinds.data ?? []}
          onClose={() => setEditing(null)}
        />
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={`Supprimer la règle « ${deleting?.name} » ?`}
        description="Les alertes déjà enregistrées sont conservées dans l'historique."
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting.id)}
      />
    </div>
  );
}

function ruleInput(r: AlertRule): AlertRuleInput {
  const { id: _id, created_at: _c, updated_at: _u, ...rest } = r;
  return rest;
}

/** Seuils proposés à la sélection d'un type de mesure. */
const suggestedThresholds: Record<string, { low: number; high: number; hysteresis: number }> = {
  battery: { low: 15, high: 100, hysteresis: 5 },
  humidity: { low: 35, high: 70, hysteresis: 3 },
  co2: { low: 400, high: 1200, hysteresis: 100 },
  temperature: { low: 17, high: 26, hysteresis: 0.5 },
};

function RuleDialog({
  rule,
  sensors,
  cameras,
  kinds,
  onClose,
}: {
  rule: AlertRule | null;
  sensors: { id: string; name: string }[];
  cameras: { id: string; name: string }[];
  kinds: KindInfo[];
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const [form, setForm] = useState<AlertRuleInput>(
    rule
      ? ruleInput(rule)
      : {
          name: '',
          kind: 'temperature_low',
          enabled: true,
          device_id: null,
          camera_id: null,
          threshold: 17,
          measurement_kind: null,
          hysteresis: 0.5,
          delay_seconds: 300,
          severity: 'warning',
          renotify_after_seconds: 0,
        },
  );
  const save = useMutation({
    mutationFn: () => (rule ? api.updateAlertRule(rule.id, form) : api.createAlertRule(form)),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.alertRules });
      onClose();
    },
  });
  const error = save.error instanceof ApiError ? save.error : null;
  const needsThreshold = isThresholdKind(form.kind);
  const measurement = isMeasurementKind(form.kind);
  const sensorScoped = needsThreshold || form.kind === 'sensor_stale' || form.kind === 'smoke_alarm' || form.kind === 'window_open';
  const unit = thresholdUnit(form, kinds);
  // Les types énergétiques n'ont guère de sens pour une alerte de seuil simple ;
  // la fumée a sa propre alerte.
  const measurementKinds = kinds.filter((k) => !['temperature', 'energy', 'smoke'].includes(k.key) && !k.key.endsWith('_energy'));
  const setMeasurementKind = (key: string) => {
    const s = suggestedThresholds[key];
    setForm({
      ...form,
      measurement_kind: key,
      threshold: s ? (form.kind === 'measurement_low' ? s.low : s.high) : form.threshold,
      hysteresis: s?.hysteresis ?? form.hysteresis,
    });
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={rule ? 'Modifier la règle' : 'Nouvelle règle d’alerte'}
      footer={
        <>
          <Button onClick={onClose}>Annuler</Button>
          <Button variant="primary" loading={save.isPending} disabled={!form.name.trim()} onClick={() => save.mutate()}>
            Enregistrer
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <Field label="Nom" error={error?.fieldMessage('name')}>
          {(p) => <Input {...p} value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />}
        </Field>
        <Field label="Type">
          {(p) => (
            <Select
              {...p}
              value={form.kind}
              onChange={(e) => {
                const kind = e.target.value as AlertKind;
                if (isMeasurementKind(kind)) {
                  const key = form.measurement_kind ?? 'battery';
                  const s = suggestedThresholds[key];
                  setForm({
                    ...form,
                    kind,
                    measurement_kind: key,
                    threshold: s ? (kind === 'measurement_low' ? s.low : s.high) : form.threshold,
                    hysteresis: s?.hysteresis ?? null,
                    camera_id: null,
                  });
                  return;
                }
                if (kind === 'window_open') {
                  // Rappel au bout de 10 minutes : le temps d'une aération en saison froide.
                  setForm({ ...form, kind, threshold: 1, measurement_kind: null, hysteresis: null, camera_id: null, delay_seconds: 0, renotify_after_seconds: 600 });
                  return;
                }
                const threshold = kind === 'temperature_low' ? 17 : kind === 'temperature_high' ? 26 : null;
                setForm({
                  ...form,
                  kind,
                  threshold,
                  measurement_kind: null,
                  hysteresis: threshold === null ? null : 0.5,
                  device_id: kind === 'camera_down' ? null : form.device_id,
                  camera_id: null,
                  // Alarme de fumée : critique et sans temporisation par défaut.
                  ...(kind === 'smoke_alarm' && { severity: 'critical' as const, delay_seconds: 0 }),
                });
              }}
            >
              {alertKindOrder.map((k) => (
                <option key={k} value={k}>
                  {alertKinds[k]}
                </option>
              ))}
            </Select>
          )}
        </Field>
        {sensorScoped && (
          <Field label="Capteur concerné">
            {(p) => (
              <Select {...p} value={form.device_id ?? ''} onChange={(e) => setForm({ ...form, device_id: e.target.value || null })}>
                <option value="">Tous les capteurs</option>
                {sensors.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
        )}
        {form.kind === 'camera_down' && (
          <Field label="Caméra concernée">
            {(p) => (
              <Select {...p} value={form.camera_id ?? ''} onChange={(e) => setForm({ ...form, camera_id: e.target.value || null })}>
                <option value="">Toutes les caméras</option>
                {cameras.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
        )}
        {measurement && (
          <Field label="Type de mesure" error={error?.fieldMessage('measurement_kind')}>
            {(p) => (
              <Select {...p} value={form.measurement_kind ?? ''} onChange={(e) => setMeasurementKind(e.target.value)}>
                {measurementKinds.map((k) => (
                  <option key={k.key} value={k.key}>
                    {k.label} ({k.unit})
                  </option>
                ))}
              </Select>
            )}
          </Field>
        )}
        {form.kind === 'window_open' && (
          <Field
            label="Chute de température (°C en 15 min au plus)"
            hint="Repérée quand il fait plus frais dehors ; résolue quand la pièce se réchauffe. 1 °C convient à un capteur à quelques mètres de la fenêtre. Le rappel invite à refermer."
            error={error?.fieldMessage('threshold')}
          >
            {(p) => <Input {...p} type="number" step="0.1" min={0.3} max={5} value={form.threshold ?? ''} onChange={(e) => setForm({ ...form, threshold: e.target.value === '' ? null : Number(e.target.value) })} />}
          </Field>
        )}
        {needsThreshold && (
          <div className="grid grid-cols-2 gap-3">
            <Field label={`Seuil${unit ? ` (${unit})` : ''}`} error={error?.fieldMessage('threshold')}>
              {(p) => <Input {...p} type="number" step="any" value={form.threshold ?? ''} onChange={(e) => setForm({ ...form, threshold: e.target.value === '' ? null : Number(e.target.value) })} />}
            </Field>
            <Field
              label={`Hystérésis${unit ? ` (${unit})` : ''}`}
              hint="Marge de retour à la normale : évite les alertes répétées autour du seuil"
              error={error?.fieldMessage('hysteresis')}
            >
              {(p) => (
                <Input {...p} type="number" step="any" min={0} value={form.hysteresis ?? ''} onChange={(e) => setForm({ ...form, hysteresis: e.target.value === '' ? null : Number(e.target.value) })} />
              )}
            </Field>
          </div>
        )}
        <div className="grid grid-cols-2 gap-3">
          <Field label="Temporisation (s)" hint="Durée minimale de la condition" error={error?.fieldMessage('delay_seconds')}>
            {(p) => <Input {...p} type="number" min={0} value={form.delay_seconds} onChange={(e) => setForm({ ...form, delay_seconds: Number(e.target.value) })} />}
          </Field>
          <Field label="Gravité">
            {(p) => (
              <Select {...p} value={form.severity} onChange={(e) => setForm({ ...form, severity: e.target.value as AlertRuleInput['severity'] })}>
                <option value="info">Info</option>
                <option value="warning">Avertissement</option>
                <option value="error">Erreur</option>
                <option value="critical">Critique</option>
              </Select>
            )}
          </Field>
        </div>
        <Field label="Rappel (minutes, 0 = jamais)" hint="Évite les notifications répétitives" error={error?.fieldMessage('renotify_after_seconds')}>
          {(p) => (
            <Input
              {...p}
              type="number"
              min={0}
              value={Math.round(form.renotify_after_seconds / 60)}
              onChange={(e) => setForm({ ...form, renotify_after_seconds: Number(e.target.value) * 60 })}
            />
          )}
        </Field>
        <Switch checked={form.enabled} onCheckedChange={(enabled) => setForm({ ...form, enabled })} label="Règle active" />
        {error && error.fields.length === 0 && <FormError message={error.message} />}
      </div>
    </Dialog>
  );
}
