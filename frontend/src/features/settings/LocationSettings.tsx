import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Copy, KeyRound, Plus, Smartphone, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, FormError, Input } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { svgDataUri } from '@/features/account/TwoFactorCard';
import { useToast } from '@/hooks/useToast';
import type { LocationSetup, LocationTracker } from '@/types/api';

function fieldError(error: unknown, field: string): string | undefined {
  return error instanceof ApiError ? error.fieldMessage(field) : undefined;
}

/** Adresse du tableau de bord telle que ce navigateur l'utilise : le téléphone s'y connectera. */
function serverUrl(): string {
  return window.location.origin;
}

/**
 * Téléphones suivis : ajout (jeton et QR code de configuration affichés une
 * seule fois), renommage, pause du suivi, nouveau jeton et suppression.
 */
export function LocationSettings() {
  const qc = useQueryClient();
  const trackers = useQuery({ queryKey: keys.locationTrackers, queryFn: api.locationTrackers });
  const [name, setName] = useState('');
  const [setup, setSetup] = useState<{ name: string; setup: LocationSetup } | null>(null);

  const create = useMutation({
    mutationFn: () => api.createLocationTracker(name.trim(), serverUrl()),
    onSuccess: (created) => {
      setName('');
      setSetup({ name: created.tracker.name, setup: created.setup });
      void qc.invalidateQueries({ queryKey: keys.locationTrackers });
    },
  });

  return (
    <div className="flex flex-col gap-4">
      <Card>
        <CardHeader
          icon={<Smartphone className="size-5" aria-hidden />}
          title="Téléphones suivis"
          description="Chaque téléphone envoie sa position avec son propre jeton, depuis l'application Android « Localisation Maison ». Les positions sont visibles par tous les comptes connectés, jamais par l'invité du mode kiosque, et effacées après la durée de conservation (onglet Rétention)."
        />
        <CardBody className="flex flex-col gap-4">
          <form
            className="flex flex-wrap items-end gap-3"
            onSubmit={(e) => {
              e.preventDefault();
              if (name.trim()) create.mutate();
            }}
          >
            <Field label="Nom du téléphone" error={fieldError(create.error, 'name')} className="min-w-56 flex-1">
              {(p) => <Input {...p} value={name} maxLength={80} placeholder="Téléphone de Léa" onChange={(e) => setName(e.target.value)} />}
            </Field>
            <Button type="submit" variant="primary" loading={create.isPending} disabled={!name.trim()}>
              <Plus className="size-4" aria-hidden />
              Ajouter
            </Button>
          </form>
          {create.isError && !fieldError(create.error, 'name') && <FormError message={errorMessage(create.error)} />}

          {trackers.isLoading ? (
            <LoadingState rows={2} />
          ) : trackers.isError ? (
            <ErrorState error={trackers.error} onRetry={() => void trackers.refetch()} />
          ) : (trackers.data ?? []).length === 0 ? (
            <EmptyState title="Aucun téléphone suivi" description="Ajoutez un téléphone pour obtenir son QR code de configuration." />
          ) : (
            <ul className="flex flex-col divide-y divide-line rounded-xl border border-line">
              {trackers.data!.map((t) => (
                <TrackerRow key={t.id} tracker={t} onSetup={(s) => setSetup({ name: t.name, setup: s })} />
              ))}
            </ul>
          )}
        </CardBody>
      </Card>
      <SetupDialog value={setup} onClose={() => setSetup(null)} />
    </div>
  );
}

function TrackerRow({ tracker: t, onSetup }: { tracker: LocationTracker; onSetup: (setup: LocationSetup) => void }) {
  const qc = useQueryClient();
  const toast = useToast();
  const [draft, setDraft] = useState(t.name);
  const [confirm, setConfirm] = useState<'token' | 'delete' | null>(null);
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.locationTrackers });

  const update = useMutation({
    mutationFn: (body: { name: string; enabled: boolean }) => api.updateLocationTracker(t.id, body),
    onSuccess: (saved) => {
      setDraft(saved.name);
      refresh();
    },
    onError: (e) => toast.push({ tone: 'error', title: 'Modification impossible', message: errorMessage(e) }),
  });
  const renew = useMutation({
    mutationFn: () => api.renewLocationToken(t.id, serverUrl()),
    onSuccess: (s) => {
      setConfirm(null);
      onSetup(s);
    },
    onError: (e) => toast.push({ tone: 'error', title: 'Nouveau jeton impossible', message: errorMessage(e) }),
  });
  const remove = useMutation({
    mutationFn: () => api.deleteLocationTracker(t.id),
    onSuccess: () => {
      setConfirm(null);
      refresh();
      void qc.invalidateQueries({ queryKey: keys.locationTrackAll });
      toast.push({ tone: 'success', title: `« ${t.name} » supprimé` });
    },
    onError: (e) => toast.push({ tone: 'error', title: 'Suppression impossible', message: errorMessage(e) }),
  });
  const renamed = draft.trim() !== t.name && draft.trim().length > 0;

  return (
    <li className="flex flex-col gap-3 p-3 sm:p-4">
      <div className="flex flex-wrap items-end gap-3">
        <Field label="Nom" className="min-w-48 flex-1">
          {(p) => <Input {...p} value={draft} maxLength={80} onChange={(e) => setDraft(e.target.value)} />}
        </Field>
        {renamed && (
          <Button variant="primary" loading={update.isPending} onClick={() => update.mutate({ name: draft.trim(), enabled: t.enabled })}>
            Renommer
          </Button>
        )}
      </div>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Switch
          checked={t.enabled}
          disabled={update.isPending}
          onCheckedChange={(enabled) => update.mutate({ name: t.name, enabled })}
          label="Suivi actif"
          description={t.enabled ? undefined : "Les envois du téléphone sont refusés ; l'historique est conservé."}
        />
        <div className="flex flex-wrap items-center gap-2 text-xs text-ink-2">
          {t.last_seen_at ? <TimeAgo iso={t.last_seen_at} prefix="Dernier envoi " /> : <Badge tone="warning">Jamais connecté</Badge>}
          {t.app_version && <Badge>Application {t.app_version}</Badge>}
        </div>
      </div>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" onClick={() => setConfirm('token')}>
          <KeyRound className="size-4" aria-hidden />
          Nouveau jeton
        </Button>
        <Button size="sm" variant="ghost" className="text-critical" onClick={() => setConfirm('delete')}>
          <Trash2 className="size-4" aria-hidden />
          Supprimer
        </Button>
      </div>
      <ConfirmDialog
        open={confirm === 'token'}
        onOpenChange={(open) => !open && setConfirm(null)}
        title={`Nouveau jeton pour « ${t.name} » ?`}
        description="L'ancien jeton sera aussitôt refusé : le téléphone devra être reconfiguré avec le nouveau QR code."
        confirmLabel="Générer"
        danger={false}
        loading={renew.isPending}
        onConfirm={() => renew.mutate()}
      />
      <ConfirmDialog
        open={confirm === 'delete'}
        onOpenChange={(open) => !open && setConfirm(null)}
        title={`Supprimer « ${t.name} » ?`}
        description="Le téléphone ne pourra plus envoyer sa position et tout son historique de positions sera effacé."
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => remove.mutate()}
      />
    </li>
  );
}

function CopyButton({ value, label }: { value: string; label: string }) {
  const toast = useToast();
  return (
    <Button
      size="icon"
      variant="ghost"
      aria-label={`Copier ${label}`}
      onClick={() =>
        void navigator.clipboard
          ?.writeText(value)
          .then(() => toast.push({ tone: 'success', title: `${label[0]!.toUpperCase()}${label.slice(1)} copié` }))
          .catch(() => toast.push({ tone: 'error', title: 'Copie impossible', message: 'Sélectionnez le texte et copiez-le.' }))
      }
    >
      <Copy className="size-4" aria-hidden />
    </Button>
  );
}

/** Configuration du téléphone : QR code, lien direct, ou saisie manuelle. */
function SetupDialog({ value, onClose }: { value: { name: string; setup: LocationSetup } | null; onClose: () => void }) {
  return (
    <Dialog
      open={value !== null}
      onOpenChange={(open) => !open && onClose()}
      title={value ? `Configurer « ${value.name} »` : 'Configurer le téléphone'}
      description="Ce jeton ne sera plus affiché : en cas de perte, générez-en un nouveau."
      footer={
        <Button variant="primary" onClick={onClose}>
          Terminé
        </Button>
      }
    >
      {value && (
        <div className="flex flex-col gap-4 text-sm text-ink-2">
          <p>
            1. Dans l'application <strong className="text-ink">Localisation Maison</strong>, touchez <strong className="text-ink">Scanner le QR code</strong> :
          </p>
          <img src={svgDataUri(value.setup.qr_svg)} alt={`QR code de configuration de « ${value.name} »`} className="size-56 self-center rounded-lg bg-white p-2" />
          <p>
            Depuis le téléphone lui-même, ouvrez plutôt{' '}
            <a href={value.setup.link} className="font-medium text-accent-ink underline">
              ce lien de configuration
            </a>
            .
          </p>
          <details className="rounded-lg border border-line px-3 py-2">
            <summary className="cursor-pointer text-ink">Saisie manuelle</summary>
            <dl className="mt-2 flex flex-col gap-2">
              <div>
                <dt className="text-xs text-muted">Adresse du tableau de bord</dt>
                <dd className="flex items-center gap-1">
                  <code className="min-w-0 flex-1 font-mono break-all text-ink select-all">{value.setup.server_url}</code>
                  <CopyButton value={value.setup.server_url} label="l'adresse" />
                </dd>
              </div>
              <div>
                <dt className="text-xs text-muted">Jeton</dt>
                <dd className="flex items-center gap-1">
                  <code className="min-w-0 flex-1 font-mono break-all text-ink select-all">{value.setup.token}</code>
                  <CopyButton value={value.setup.token} label="le jeton" />
                </dd>
              </div>
            </dl>
          </details>
          <p className="text-xs">
            2. Accordez à l'application la localisation « Toujours autoriser » et retirez-la de l'optimisation de la batterie, sans quoi Android coupe le suivi écran éteint.
          </p>
        </div>
      )}
    </Dialog>
  );
}
