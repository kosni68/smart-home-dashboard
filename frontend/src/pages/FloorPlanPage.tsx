import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ImageUp, Map as MapIcon, Pencil, Plus, Trash2 } from 'lucide-react';
import { useRef, useState } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminOnly } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Button } from '@/components/ui/button';
import { Card, CardBody } from '@/components/ui/card';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, FormError, Input, Select } from '@/components/ui/form';
import { PlanCanvas, usePlanData, type PlanData } from '@/features/plan/FloorPlan';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import type { FloorPlan, PlanItem } from '@/types/api';

/** Taille maximale d'une image de plan (vérifiée aussi par le serveur). */
export const MAX_PLAN_IMAGE_BYTES = 5 * 1024 * 1024;

export function FloorPlanPage() {
  const plans = useQuery({ queryKey: keys.floorPlans, queryFn: api.floorPlans });
  const data = usePlanData();
  const { isAdmin } = useAuth();
  const [activeId, setActiveId] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [creating, setCreating] = useState(false);
  const active = plans.data?.find((p) => p.id === activeId) ?? plans.data?.[0] ?? null;

  return (
    <>
      <PageHeader
        title="Plan de la maison"
        description="Températures, volets, prises et caméras à leur emplacement, en direct"
        actions={
          <AdminOnly>
            {active && !editing && (
              <Button size="sm" onClick={() => setEditing(true)}>
                <Pencil className="size-4" aria-hidden /> Modifier le plan
              </Button>
            )}
            {!editing && (
              <Button size="sm" variant="primary" onClick={() => setCreating(true)}>
                <Plus className="size-4" aria-hidden /> Nouveau plan
              </Button>
            )}
          </AdminOnly>
        }
      />
      {plans.isLoading && <LoadingState rows={2} />}
      {plans.isError && <ErrorState error={plans.error} onRetry={() => void plans.refetch()} />}
      {plans.data && plans.data.length === 0 && (
        <EmptyState
          icon={<MapIcon className="size-6" />}
          title="Aucun plan"
          description="Ajoutez le plan de chaque niveau (image PNG, JPEG ou WebP : export d'un logiciel de plan, photo ou dessin), puis placez-y capteurs, volets, prises et caméras."
          action={
            isAdmin ? (
              <Button variant="primary" onClick={() => setCreating(true)}>
                <Plus className="size-4" aria-hidden /> Créer un plan
              </Button>
            ) : undefined
          }
        />
      )}
      {plans.data && plans.data.length > 1 && (
        <div role="tablist" aria-label="Niveaux" className="mb-4 flex flex-wrap gap-1">
          {plans.data.map((p) => (
            <button
              key={p.id}
              type="button"
              role="tab"
              aria-selected={p.id === active?.id}
              disabled={editing}
              onClick={() => setActiveId(p.id)}
              className={cn(
                'rounded-lg px-3 py-1.5 text-sm font-medium disabled:opacity-50',
                p.id === active?.id ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:bg-surface-2 hover:text-ink',
              )}
            >
              {p.name}
            </button>
          ))}
        </div>
      )}
      {active &&
        (editing ? (
          <PlanEditor key={active.id} plan={active} data={data} onDone={() => setEditing(false)} />
        ) : (
          <PlanCanvas plan={active} items={active.items} data={data} />
        ))}
      {active && !editing && <Legend />}
      {creating && (
        <CreatePlanDialog
          onClose={() => setCreating(false)}
          onCreated={(plan) => {
            setCreating(false);
            setActiveId(plan.id);
            setEditing(true);
          }}
        />
      )}
    </>
  );
}

function Legend() {
  const swatch = (cls: string, label: string) => (
    <span className="inline-flex items-center gap-1.5">
      <span className={cn('inline-block size-3 rounded-full border-2', cls)} /> {label}
    </span>
  );
  return (
    <p className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-ink-2">
      {swatch('border-accent bg-accent-soft', 'sous la plage de confort')}
      {swatch('border-good bg-good-soft', 'dans la plage')}
      {swatch('border-serious bg-serious-soft', 'au-dessus · activité caméra')}
      {swatch('border-accent bg-accent', 'prise allumée')}
      <span>Élément estompé : mesure ancienne ou état inconnu. Touchez une caméra pour son direct, une prise pour la basculer.</span>
    </p>
  );
}

function CreatePlanDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (plan: FloorPlan) => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState('');
  const create = useMutation({
    mutationFn: () => api.createFloorPlan(name.trim()),
    onSuccess: (plan) => {
      void qc.invalidateQueries({ queryKey: keys.floorPlans });
      onCreated(plan);
    },
  });
  const error = create.error instanceof ApiError ? create.error : null;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Nouveau plan"
      footer={
        <>
          <Button onClick={onClose}>Annuler</Button>
          <Button variant="primary" loading={create.isPending} disabled={!name.trim()} onClick={() => create.mutate()}>
            Créer
          </Button>
        </>
      }
    >
      <form onSubmit={(e) => (e.preventDefault(), name.trim() && create.mutate())}>
        <Field label="Nom du niveau" hint="Ex. : Rez-de-chaussée, Étage, Jardin" error={error?.fieldMessage('name')}>
          {(p) => <Input {...p} value={name} onChange={(e) => setName(e.target.value)} autoFocus />}
        </Field>
        {error && error.fields.length === 0 && <FormError message={error.message} />}
      </form>
    </Dialog>
  );
}

/** Édition d'un plan : nom, image, éléments placés. */
function PlanEditor({ plan, data, onDone }: { plan: FloorPlan; data: PlanData; onDone: () => void }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const fileRef = useRef<HTMLInputElement>(null);
  const [name, setName] = useState(plan.name);
  const [items, setItems] = useState<PlanItem[]>(plan.items);
  const [deleting, setDeleting] = useState(false);
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.floorPlans });

  const save = useMutation({
    mutationFn: () => api.updateFloorPlan(plan.id, { name: name.trim(), items }),
    onSuccess: () => {
      refresh();
      push({ title: 'Plan enregistré', tone: 'success' });
      onDone();
    },
  });
  const upload = useMutation({
    mutationFn: (file: File) => api.uploadFloorPlanImage(plan.id, file),
    onSuccess: refresh,
    onError: (e) => push({ title: 'Image refusée', message: errorMessage(e), tone: 'error' }),
  });
  const remove = useMutation({
    mutationFn: () => api.deleteFloorPlan(plan.id),
    onSuccess: () => {
      refresh();
      onDone();
    },
  });

  const placed = new Set(items.map((i) => `${i.kind}:${i.id}`));
  const candidates = [
    ...data.devices.filter((d) => !placed.has(`device:${d.id}`)).map((d) => ({ value: `device:${d.id}`, label: d.name, group: 'Équipements' })),
    ...data.cameras.filter((c) => !placed.has(`camera:${c.id}`)).map((c) => ({ value: `camera:${c.id}`, label: c.name, group: 'Caméras' })),
  ];
  const add = (value: string) => {
    const [kind, id] = value.split(':') as ['device' | 'camera', string];
    if (id) setItems([...items, { kind, id, x: 0.5, y: 0.5 }]);
  };
  const onFile = (file: File | undefined) => {
    if (!file) return;
    if (file.size > MAX_PLAN_IMAGE_BYTES) {
      push({ title: 'Image trop volumineuse', message: '5 Mo maximum : réduisez sa résolution ou exportez-la en JPEG.', tone: 'error' });
      return;
    }
    upload.mutate(file);
  };
  const error = save.error instanceof ApiError ? save.error : null;

  return (
    <div className="flex flex-col gap-3">
      <Card>
        <CardBody className="flex flex-col gap-3">
          <div className="grid grid-cols-1 gap-3 md:grid-cols-[1fr_1fr_auto] md:items-end">
            <Field label="Nom du niveau" error={error?.fieldMessage('name')}>
              {(p) => <Input {...p} value={name} onChange={(e) => setName(e.target.value)} />}
            </Field>
            <Field label="Ajouter un élément" hint="Placé au centre, puis à déplacer">
              {(p) => (
                <Select {...p} value="" onChange={(e) => add(e.target.value)} disabled={candidates.length === 0}>
                  <option value="">{candidates.length ? 'Choisir…' : 'Tout est déjà placé'}</option>
                  {['Équipements', 'Caméras'].map((group) => (
                    <optgroup key={group} label={group}>
                      {candidates
                        .filter((c) => c.group === group)
                        .map((c) => (
                          <option key={c.value} value={c.value}>
                            {c.label}
                          </option>
                        ))}
                    </optgroup>
                  ))}
                </Select>
              )}
            </Field>
            <div>
              <input ref={fileRef} type="file" accept="image/png,image/jpeg,image/webp" className="sr-only" aria-label="Fichier image du plan" onChange={(e) => onFile(e.target.files?.[0])} />
              <Button onClick={() => fileRef.current?.click()} loading={upload.isPending}>
                <ImageUp className="size-4" aria-hidden /> Image du plan
              </Button>
            </div>
          </div>
          <p className="text-xs text-ink-2">Glissez les éléments à leur place (au clavier : Tabulation puis flèches, Maj pour aller plus vite). La croix retire un élément du plan.</p>
          {error && <FormError message={error.fields.length ? error.fields.map((f) => `${f.field} : ${f.message}`).join(' ; ') : error.message} />}
          <div className="flex flex-wrap justify-between gap-2">
            <Button variant="ghost" onClick={() => setDeleting(true)}>
              <Trash2 className="size-4" aria-hidden /> Supprimer ce plan
            </Button>
            <div className="flex gap-2">
              <Button onClick={onDone}>Annuler</Button>
              <Button variant="primary" loading={save.isPending} disabled={!name.trim()} onClick={() => save.mutate()}>
                Enregistrer
              </Button>
            </div>
          </div>
        </CardBody>
      </Card>
      <PlanCanvas plan={plan} items={items} data={data} editing onChange={setItems} />
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title={`Supprimer le plan « ${plan.name} » ?`}
        description="L'image et les emplacements seront supprimés ; les équipements ne sont pas modifiés."
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => remove.mutate()}
      />
    </div>
  );
}
