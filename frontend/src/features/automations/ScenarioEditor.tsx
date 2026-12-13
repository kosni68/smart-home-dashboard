import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ArrowLeft, ArrowRight, CheckCircle2, Funnel, Trash2 } from 'lucide-react';
import { useMemo, useState, type ReactNode } from 'react';
import { ApiError } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { Field, Input } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { cn } from '@/lib/cn';
import type { Action, AutomationInput, AutomationRule, AutomationRun, CameraView, Device, FieldError, LocationTracker } from '@/types/api';
import { ActionEditor, ConditionsEditor, TriggerEditor, climateDevices, commandableDevices, newAction } from './editors';
import { FlowCanvas, actionMeta, nodeMeta, toneClasses } from './FlowCanvas';
import {
  branchDepth,
  branchLabels,
  countActions,
  editorDims,
  errorNode,
  insertAction,
  layoutFlow,
  listAt,
  moveAction,
  nodeId,
  removeAction,
  traceRun,
  updateAction,
  type ActionPath,
  type FlowNode,
  type InsertPoint,
} from './flow';
import { actionLabels } from './scenario';

/** Plafonds alignés sur la validation du serveur. */
const MAX_LIST = 10;
const MAX_TOTAL = 40;
const MAX_DEPTH = 3;

export const runLabels: Record<AutomationRun['status'], { label: string; tone: 'good' | 'warning' | 'critical' | 'neutral' }> = {
  success: { label: 'Succès', tone: 'good' },
  partial: { label: 'Partiel', tone: 'warning' },
  skipped: { label: 'Conditions non remplies', tone: 'neutral' },
  failed: { label: 'Échec', tone: 'critical' },
  blocked: { label: 'Bloqué', tone: 'warning' },
};

const fieldLabels: Record<string, string> = {
  name: 'Nom',
  description: 'Description',
  min_interval_seconds: 'Intervalle minimal',
  'definition.actions': 'Étapes',
  'definition.conditions': 'Conditions',
};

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

type Selection = { node: string } | { insert: InsertPoint } | null;

/** Éditeur visuel : graphe du scénario à gauche, réglages de l'étape choisie à droite. */
export function ScenarioEditor({
  rule,
  devices,
  cameras,
  trackers = [],
  onClose,
}: {
  rule: AutomationRule | null;
  devices: Device[];
  cameras: CameraView[];
  /** Téléphones suivis (déclencheur et condition de zone). */
  trackers?: LocationTracker[];
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const [form, setFormState] = useState<AutomationInput>(() =>
    rule
      ? { name: rule.name, description: rule.description, enabled: rule.enabled, min_interval_seconds: rule.min_interval_seconds, definition: rule.definition }
      : defaultRule(devices),
  );
  const [selection, setSelection] = useState<Selection>({ node: 'trigger' });
  // Nœud des conditions affiché même vide, le temps d'en ajouter une.
  const [filter, setFilter] = useState(false);
  const [checked, setChecked] = useState<{ valid: boolean; errors: FieldError[] } | null>(null);
  const [showRun, setShowRun] = useState(true);

  const save = useMutation({
    mutationFn: () => (rule ? api.updateAutomation(rule.id, form) : api.createAutomation(form)),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.automations });
      onClose();
    },
  });
  const validate = useMutation({ mutationFn: () => api.validateAutomation(form), onSuccess: setChecked });
  const runs = useQuery({ queryKey: [...keys.automationRuns, rule?.id], queryFn: () => api.automationRuns(rule!.id), enabled: !!rule });
  const lastRun = runs.data?.[0];

  // Toute modification rend caduc le dernier contrôle.
  const setForm = (next: AutomationInput) => {
    setFormState(next);
    setChecked(null);
    save.reset();
  };
  const def = form.definition;
  const setDef = (patch: Partial<typeof def>) => setForm({ ...form, definition: { ...def, ...patch } });

  const layout = useMemo(() => layoutFlow(def, editorDims, filter), [def, filter]);
  const trace = useMemo(() => (showRun ? traceRun(def, lastRun) : null), [showRun, def, lastRun]);
  const saveError = save.error instanceof ApiError ? save.error : null;
  const errors = saveError?.fields ?? checked?.errors ?? [];
  const errorNodes = new Set(errors.map((e) => errorNode(e.field)).filter((id): id is string => id !== null));
  const generalErrors = errors.filter((e) => errorNode(e.field) === null);

  const select = (next: Selection) => {
    if (def.conditions.length === 0 && !(next && 'node' in next && next.node === 'conditions')) setFilter(false);
    setSelection(next);
  };
  const selectedNode = selection && 'node' in selection ? layout.nodes.find((n) => n.id === selection.node) : undefined;

  const insert = (at: InsertPoint, type: Action['type']) => {
    const action = newAction(type, devices, cameras);
    if (!action) return;
    setDef({ actions: insertAction(def.actions, at, action) });
    select({ node: nodeId([...at.list, at.index]) });
  };
  const remove = (id: string) => {
    const node = layout.nodes.find((n) => n.id === id);
    if (node?.kind === 'conditions') {
      setDef({ conditions: [] });
      setFilter(false);
    } else if (node?.kind === 'action') {
      setDef({ actions: removeAction(def.actions, node.path) });
    }
    select(null);
  };
  const move = (path: ActionPath, delta: -1 | 1) => {
    setDef({ actions: moveAction(def.actions, path, delta) });
    select({ node: nodeId([...path.slice(0, -1), (path.at(-1) as number) + delta]) });
  };

  return (
    <Dialog
      open
      full
      onOpenChange={(o) => !o && onClose()}
      title={rule ? `Modifier « ${rule.name} »` : 'Nouveau scénario'}
      description="Cliquez sur une étape pour la régler, sur + pour en ajouter."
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
      <div className="grid grid-cols-2 gap-3 border-b border-line px-5 py-3 md:grid-cols-[minmax(0,1fr)_minmax(0,2fr)]">
        <Field label="Nom" error={saveError?.fieldMessage('name')}>
          {(p) => <Input {...p} value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} autoFocus />}
        </Field>
        <Field label="Description">{(p) => <Input {...p} value={form.description ?? ''} onChange={(e) => setForm({ ...form, description: e.target.value || null })} />}</Field>
      </div>
      <div className="flex min-h-0 flex-1 flex-col lg:flex-row">
        <div className="relative min-h-64 flex-1">
          <FlowCanvas
            className="absolute inset-0"
            def={def}
            layout={layout}
            devices={devices}
            cameras={cameras}
            trackers={trackers}
            selected={selectedNode?.id ?? null}
            insertAt={selection && 'insert' in selection ? selection.insert : null}
            errors={errorNodes}
            trace={trace}
            onSelect={(id) => select({ node: id })}
            onInsert={(at) => select({ insert: at })}
            onDelete={remove}
          />
          {lastRun && (
            <div className="absolute top-3 right-3 flex max-w-[calc(100%-1.5rem)] items-center gap-2 rounded-lg border border-line bg-surface px-3 py-1.5 text-xs text-ink-2 shadow-sm">
              <span>
                <span className="hidden sm:inline">Dernière exécution </span>
                <TimeAgo iso={lastRun.started_at} />
              </span>
              <Badge tone={runLabels[lastRun.status].tone}>{runLabels[lastRun.status].label}</Badge>
              <Switch checked={showRun} onCheckedChange={setShowRun} label="Parcours" />
            </div>
          )}
        </div>
        <aside className="flex max-h-[50%] min-h-0 flex-col overflow-y-auto border-t border-line lg:max-h-none lg:w-[28rem] lg:border-t-0 lg:border-l" aria-label="Réglages de l'étape">
          <div className="flex flex-col gap-4 p-4">
            {checked?.valid && <p className="rounded-lg bg-good-soft p-2 text-sm text-ink">Scénario valide.</p>}
            {errors.length > 0 && (
              <div className="rounded-lg bg-critical-soft p-2 text-sm text-ink" role="alert">
                <p className="font-medium">
                  {errors.length} point{errors.length > 1 ? 's' : ''} à corriger{errorNodes.size > 0 ? ' (étapes en rouge)' : ''}.
                </p>
                {generalErrors.map((e) => (
                  <p key={e.field}>
                    {fieldLabels[e.field] ?? e.field} : {e.message}
                  </p>
                ))}
              </div>
            )}
            {saveError && saveError.fields.length === 0 && <p className="rounded-lg bg-critical-soft p-2 text-sm text-ink">{saveError.message}</p>}
            {selection && 'insert' in selection ? (
              <Palette
                at={selection.insert}
                actions={def.actions}
                devices={devices}
                cameras={cameras}
                canFilter={selection.insert.list.length === 0 && selection.insert.index === 0 && !layout.nodes.some((n) => n.kind === 'conditions')}
                onFilter={() => {
                  setFilter(true);
                  setSelection({ node: 'conditions' });
                }}
                onPick={(type) => insert(selection.insert, type)}
              />
            ) : selectedNode ? (
              <NodePanel
                node={selectedNode}
                form={form}
                setForm={setForm}
                isNew={!rule}
                devices={devices}
                cameras={cameras}
                trackers={trackers}
                errors={errors.filter((e) => errorNode(e.field) === selectedNode.id).map((e) => e.message)}
                onRemove={() => remove(selectedNode.id)}
                onMove={move}
              />
            ) : (
              <div className="flex flex-col gap-2 text-sm text-ink-2">
                <p className="font-medium text-ink">Aucune étape choisie</p>
                <p>Cliquez sur une étape du graphe pour la régler, ou sur un bouton + pour en insérer une.</p>
                <p>Glissez le fond pour déplacer le graphe ; molette, pincement ou boutons pour zoomer.</p>
                <p>Un scénario n'est activé qu'après validation complète ; les commandes physiques sont bloquées pendant un arrêt d'urgence.</p>
              </div>
            )}
          </div>
        </aside>
      </div>
    </Dialog>
  );
}

function PanelHeader({ node, meta, children }: { node: FlowNode; meta: ReturnType<typeof nodeMeta>; children?: ReactNode }) {
  const Icon = meta.icon;
  return (
    <div className="flex items-start gap-3">
      <span className={cn('grid size-10 shrink-0 place-items-center rounded-lg', toneClasses[meta.tone])}>
        <Icon className="size-5" aria-hidden />
      </span>
      <div className="min-w-0 flex-1">
        <h3 className="font-medium text-ink">{node.kind === 'trigger' ? 'Déclencheur' : meta.title}</h3>
        {node.kind === 'action' && node.path.length > 1 && (
          <p className="text-xs text-ink-2">
            Branche « {branchLabels[node.path.at(-2) as 'then' | 'else']} » de l’étape {(node.path.at(-3) as number) + 1}
          </p>
        )}
      </div>
      {children}
    </div>
  );
}

function NodePanel({
  node,
  form,
  setForm,
  isNew,
  devices,
  cameras,
  trackers,
  errors,
  onRemove,
  onMove,
}: {
  node: FlowNode;
  form: AutomationInput;
  setForm: (f: AutomationInput) => void;
  isNew: boolean;
  devices: Device[];
  cameras: CameraView[];
  trackers: LocationTracker[];
  errors: string[];
  onRemove: () => void;
  onMove: (path: ActionPath, delta: -1 | 1) => void;
}) {
  const def = form.definition;
  const setDef = (patch: Partial<typeof def>) => setForm({ ...form, definition: { ...def, ...patch } });
  const meta = nodeMeta(node, def, devices, cameras, trackers);
  const issues = errors.length > 0 && (
    <ul className="rounded-lg border border-critical/40 bg-critical-soft p-2 text-sm text-ink">
      {errors.map((m, i) => (
        <li key={i}>{m}</li>
      ))}
    </ul>
  );

  if (node.kind === 'trigger') {
    return (
      <>
        <PanelHeader node={node} meta={meta} />
        {issues}
        <TriggerEditor
          trigger={def.trigger}
          devices={devices}
          cameras={cameras}
          trackers={trackers}
          onChange={(trigger, typeChanged) =>
            // Mouvement, arrivée ou départ : relance possible au bout de 5 minutes par défaut.
            setForm({
              ...form,
              min_interval_seconds: typeChanged && (trigger.type === 'camera' || trigger.type === 'zone') && isNew ? 300 : form.min_interval_seconds,
              definition: { ...def, trigger },
            })
          }
        />
        <Field label="Intervalle minimal entre deux exécutions (s)" hint="Le scénario ne se relance pas avant ce délai, même si le déclencheur se reproduit.">
          {(p) => <Input {...p} type="number" min={10} value={form.min_interval_seconds} onChange={(e) => setForm({ ...form, min_interval_seconds: Number(e.target.value) })} />}
        </Field>
      </>
    );
  }

  if (node.kind === 'conditions') {
    return (
      <>
        <PanelHeader node={node} meta={meta}>
          <Button size="sm" variant="ghost" onClick={onRemove}>
            <Trash2 className="size-4" aria-hidden /> Retirer
          </Button>
        </PanelHeader>
        <p className="text-sm text-ink-2">Le scénario ne continue que si toutes ces conditions sont remplies au moment du déclenchement ; sinon l'exécution est notée « conditions non remplies ».</p>
        {issues}
        <ConditionsEditor conditions={def.conditions} devices={devices} cameras={cameras} trackers={trackers} onChange={(conditions) => setDef({ conditions })} />
      </>
    );
  }

  if (node.kind !== 'action') return null;
  const { path, action } = node;
  const index = path.at(-1) as number;
  const siblings = listAt(def.actions, path.slice(0, -1)).length;
  const update = (next: Action) => setDef({ actions: updateAction(def.actions, path, next) });
  return (
    <>
      <PanelHeader node={node} meta={meta}>
        <div className="flex shrink-0 gap-1">
          <Button size="icon" variant="ghost" className="size-8" aria-label="Déplacer avant" disabled={index === 0} onClick={() => onMove(path, -1)}>
            <ArrowLeft className="size-4" />
          </Button>
          <Button size="icon" variant="ghost" className="size-8" aria-label="Déplacer après" disabled={index >= siblings - 1} onClick={() => onMove(path, 1)}>
            <ArrowRight className="size-4" />
          </Button>
          <Button size="icon" variant="ghost" className="size-8" aria-label="Supprimer l’étape" onClick={onRemove}>
            <Trash2 className="size-4" />
          </Button>
        </div>
      </PanelHeader>
      {issues}
      {action.type === 'if' ? (
        <>
          <p className="text-sm text-ink-2">
            Conditions évaluées quand cette étape est atteinte (après les délais qui la précèdent) : toutes remplies, la branche « oui » est suivie ; sinon la branche « non ». Le scénario reprend ensuite à l’étape suivante.
            {countActions([action]) > 1 && ' Supprimer cette étape retire aussi ses branches.'}
          </p>
          <ConditionsEditor conditions={action.conditions} devices={devices} cameras={cameras} trackers={trackers} onChange={(conditions) => update({ ...action, conditions })} />
        </>
      ) : (
        <ActionEditor action={action} trigger={def.trigger} devices={devices} cameras={cameras} onChange={update} />
      )}
    </>
  );
}

const paletteDescriptions: Record<Action['type'], string> = {
  if: 'Deux branches selon des conditions évaluées à ce moment',
  delay: 'Attendre avant l’étape suivante',
  notify: 'Message push, avec photo éventuelle',
  log_event: 'Écrire dans le journal des événements',
  device_command: 'Volet, prise, porte de garage ou portail',
  climate_control: 'Marche, mode, consigne ou ventilation d’un climatiseur',
  record_camera: 'Lancer un enregistrement vidéo',
  set_house_mode: 'Présent, absent ou vacances',
};

const paletteGroups: { title: string; types: Action['type'][] }[] = [
  { title: 'Logique', types: ['if', 'delay'] },
  { title: 'Actions', types: ['notify', 'device_command', 'climate_control', 'set_house_mode', 'record_camera', 'log_event'] },
];

/** Choix de l'étape à insérer. */
function Palette({
  at,
  actions,
  devices,
  cameras,
  canFilter,
  onFilter,
  onPick,
}: {
  at: InsertPoint;
  actions: Action[];
  devices: Device[];
  cameras: CameraView[];
  canFilter: boolean;
  onFilter: () => void;
  onPick: (type: Action['type']) => void;
}) {
  const full = listAt(actions, at.list).length >= MAX_LIST;
  const tooMany = countActions(actions) >= MAX_TOTAL;
  const unavailable = (type: Action['type']): string | null => {
    if (type === 'device_command' && commandableDevices(devices).length === 0) return 'aucun équipement commandable';
    if (type === 'climate_control' && climateDevices(devices).length === 0) return 'aucun climatiseur';
    if (type === 'record_camera' && cameras.length === 0) return 'aucune caméra';
    if (type === 'if' && branchDepth(at.list) >= MAX_DEPTH) return `${MAX_DEPTH} niveaux au plus`;
    return null;
  };
  const choice = (key: string, Icon: ReturnType<typeof nodeMeta>['icon'], tone: keyof typeof toneClasses, label: string, description: string, onClick: () => void, disabled: string | null) => (
    <button
      key={key}
      type="button"
      disabled={disabled !== null}
      onClick={onClick}
      className="flex items-center gap-3 rounded-lg border border-line bg-surface p-2 text-left transition-colors hover:border-accent hover:bg-surface-2 disabled:cursor-not-allowed disabled:opacity-50"
    >
      <span className={cn('grid size-9 shrink-0 place-items-center rounded-lg', toneClasses[tone])}>
        <Icon className="size-4" aria-hidden />
      </span>
      <span className="min-w-0">
        <span className="block text-sm font-medium text-ink">{label}</span>
        <span className="block text-xs text-ink-2">{disabled ? `Indisponible : ${disabled}` : description}</span>
      </span>
    </button>
  );
  return (
    <div className="flex flex-col gap-3">
      <div>
        <h3 className="font-medium text-ink">Ajouter une étape</h3>
        <p className="text-xs text-ink-2">
          {at.list.length === 0 ? `Position ${at.index + 1} du scénario` : `Branche « ${branchLabels[at.list.at(-1) as 'then' | 'else']} » de l’étape ${(at.list.at(-2) as number) + 1}, position ${at.index + 1}`}
        </p>
      </div>
      {(full || tooMany) && (
        <p className="rounded-lg bg-warning-soft p-2 text-sm text-ink">
          {tooMany ? `${MAX_TOTAL} étapes au plus par scénario, branches comprises.` : `${MAX_LIST} étapes au plus dans une même suite.`}
        </p>
      )}
      {canFilter && (
        <section className="flex flex-col gap-2">
          <h4 className="text-xs font-semibold tracking-wide text-muted uppercase">Filtre</h4>
          {choice('filter', Funnel, 'logic', 'Conditions', 'Ne continuer que si toutes les conditions sont remplies', onFilter, null)}
        </section>
      )}
      {paletteGroups.map((group) => (
        <section key={group.title} className="flex flex-col gap-2">
          <h4 className="text-xs font-semibold tracking-wide text-muted uppercase">{group.title}</h4>
          {group.types.map((type) =>
            choice(type, actionMeta[type].icon, actionMeta[type].tone, actionLabels[type], paletteDescriptions[type], () => onPick(type), full || tooMany ? 'plafond atteint' : unavailable(type)),
          )}
        </section>
      ))}
    </div>
  );
}
