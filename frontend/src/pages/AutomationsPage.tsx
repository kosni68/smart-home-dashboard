import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Octagon, Pencil, Plus, Trash2, Workflow } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminOnly } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Switch } from '@/components/ui/switch';
import { FlowPreview } from '@/features/automations/FlowCanvas';
import { ScenarioEditor, runLabels } from '@/features/automations/ScenarioEditor';
import { countActions } from '@/features/automations/flow';
import { describeTrigger } from '@/features/automations/scenario';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import type { AutomationRule } from '@/types/api';

export function AutomationsPage() {
  const qc = useQueryClient();
  const { isAdmin, user } = useAuth();
  const { push } = useToast();
  const rules = useQuery({ queryKey: keys.automations, queryFn: api.automations });
  const runs = useQuery({ queryKey: keys.automationRuns, queryFn: () => api.automationRuns() });
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras });
  // Positions réservées aux comptes connectés : jamais demandées par l'invité du kiosque.
  const trackers = useQuery({ queryKey: keys.locationTrackers, queryFn: api.locationTrackers, enabled: !!user });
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
                {describeTrigger(rule.definition.trigger, devices.data ?? [], cameras.data ?? [], trackers.data ?? [])}
              </p>
              <div className="overflow-hidden rounded-lg border border-line bg-surface-2 p-2">
                <FlowPreview def={rule.definition} devices={devices.data ?? []} cameras={cameras.data ?? []} trackers={trackers.data ?? []} />
              </div>
              <p className="text-ink-2">
                {rule.definition.conditions.length > 0 && `${rule.definition.conditions.length} condition(s) · `}
                {countActions(rule.definition.actions)} étape(s){rule.definition.actions.some((a) => a.type === 'if') && ' avec branches'} · intervalle minimal {rule.min_interval_seconds} s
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

      {editing && (
        <ScenarioEditor rule={editing === 'new' ? null : editing} devices={devices.data ?? []} cameras={cameras.data ?? []} trackers={trackers.data ?? []} onClose={() => setEditing(null)} />
      )}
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

