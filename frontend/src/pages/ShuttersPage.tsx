import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, History, Square } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { StatusBadge, TimeAgo, commandStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Dialog } from '@/components/ui/dialog';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import type { PhysicalState, ShutterCommand, ShutterView } from '@/types/api';

const stateLabel: Record<PhysicalState, string> = {
  open: 'Ouvert',
  closed: 'Fermé',
  opening: 'En ouverture',
  closing: 'En fermeture',
  stopped: 'Arrêté',
};

const commandLabel: Record<ShutterCommand, string> = { open: 'Ouvrir', close: 'Fermer', stop: 'Arrêter', set_position: 'Positionner' };

export function ShuttersPage() {
  const shutters = useQuery({ queryKey: keys.shutters, queryFn: api.shutters, refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 30_000 });
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const commandsEnabled = settings.data?.security?.device_commands_enabled ?? false;

  return (
    <>
      <PageHeader title="Volets roulants" description="État rapporté par les équipements et commandes confirmées par retour d'état" />
      {shutters.isLoading && <LoadingState />}
      {shutters.isError && <ErrorState error={shutters.error} onRetry={() => void shutters.refetch()} />}
      {shutters.data && shutters.data.length === 0 && (
        <NotConfigured
          description="Aucun volet roulant n'est encore configuré. Le matériel et ses topics de commande ne sont pas connus : rien n'est présumé."
          steps={[
            'Ajoutez un équipement de type « Volet roulant » dans Pièces et équipements.',
            'Déclarez ses capacités réelles (ouverture, fermeture, arrêt, position).',
            'Renseignez le topic de commande, les payloads et le topic de retour d’état fournis par le fabricant.',
            'Autorisez l’envoi de commandes dans Configuration › Sécurité.',
          ]}
          link={{ to: '/rooms', label: 'Pièces et équipements' }}
        />
      )}
      {shutters.data && shutters.data.length > 0 && !commandsEnabled && (
        <p className="mb-4 rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink-2">
          L'envoi de commandes est désactivé (Configuration › Sécurité). Les états restent consultables.
        </p>
      )}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
        {shutters.data?.map((s) => (
          <ShutterCard key={s.id} shutter={s} roomName={rooms.data?.find((r) => r.id === s.room_id)?.name} commandsEnabled={commandsEnabled} />
        ))}
      </div>
    </>
  );
}

function ShutterCard({ shutter, roomName, commandsEnabled }: { shutter: ShutterView; roomName?: string; commandsEnabled: boolean }) {
  const qc = useQueryClient();
  const { isAdmin } = useAuth();
  const { push } = useToast();
  const [historyOpen, setHistoryOpen] = useState(false);
  const send = useMutation({
    mutationFn: (command: ShutterCommand) => api.sendCommand(shutter.id, command),
    onSuccess: (record) => {
      push({ title: `Commande « ${commandLabel[record.command].toLowerCase()} »`, message: commandStatus(record.status).label, tone: record.status === 'failed' ? 'error' : 'info' });
      void qc.invalidateQueries({ queryKey: keys.shutters });
    },
    onError: (e) => push({ title: 'Commande refusée', message: errorMessage(e), tone: 'error' }),
  });

  const disabledReason = !isAdmin
    ? 'Réservé aux administrateurs'
    : !commandsEnabled
      ? 'Commandes désactivées'
      : !shutter.enabled
        ? 'Équipement désactivé'
        : shutter.missing.filter((m) => !m.startsWith('topic de retour')).length > 0
          ? `Configuration incomplète : ${shutter.missing.join(', ')}`
          : null;
  const buttons: { cmd: ShutterCommand; icon: typeof ArrowUp; supported: boolean }[] = [
    { cmd: 'open', icon: ArrowUp, supported: shutter.capabilities.open },
    { cmd: 'stop', icon: Square, supported: shutter.capabilities.stop },
    { cmd: 'close', icon: ArrowDown, supported: shutter.capabilities.close },
  ];

  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-ink">{shutter.name}</h3>
          <p className="text-xs text-muted">{roomName ?? 'Sans pièce'}</p>
        </div>
        {shutter.configured ? <Badge tone="good">Configuré</Badge> : <Badge tone="warning">À configurer</Badge>}
      </div>

      <div className="rounded-lg bg-surface-2 p-3 text-sm">
        <p className="text-xs text-ink-2">État rapporté par l'équipement</p>
        {shutter.state ? (
          <>
            <p className="mt-1 font-medium text-ink">
              {shutter.state.state ? stateLabel[shutter.state.state] : 'État inconnu'}
              {shutter.capabilities.position && shutter.state.position !== null && ` · ${Math.round(shutter.state.position)} %`}
            </p>
            {shutter.capabilities.position && shutter.state.position !== null && (
              <div className="mt-2 h-2 overflow-hidden rounded-full bg-line" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={shutter.state.position} aria-label="Position (100 % = ouvert)">
                <div className="h-full rounded-full bg-accent" style={{ width: `${shutter.state.position}%` }} />
              </div>
            )}
            <p className="mt-1 text-xs text-muted">
              Rapporté <TimeAgo iso={shutter.state.reported_at} />
            </p>
          </>
        ) : (
          <p className="mt-1 text-ink-2">{shutter.has_feedback ? 'Aucun retour d’état reçu pour le moment' : 'Aucun topic de retour d’état configuré'}</p>
        )}
      </div>

      <div className="flex gap-2">
        {buttons.map(({ cmd, icon: Icon, supported }) => (
          <Button
            key={cmd}
            className="flex-1 justify-center"
            disabled={!supported || disabledReason !== null || send.isPending}
            title={!supported ? 'Capacité non déclarée' : (disabledReason ?? undefined)}
            onClick={() => send.mutate(cmd)}
          >
            <Icon className="size-4" aria-hidden />
            {commandLabel[cmd]}
          </Button>
        ))}
      </div>
      {disabledReason && <p className="text-xs text-muted">{disabledReason}</p>}

      <div className="flex items-center justify-between gap-2 border-t border-line pt-3 text-xs text-ink-2">
        {shutter.last_command ? (
          <span className="flex flex-wrap items-center gap-1.5">
            Dernière commande : {commandLabel[shutter.last_command.command]} <StatusBadge def={commandStatus(shutter.last_command.status)} />
          </span>
        ) : (
          <span>Aucune commande envoyée</span>
        )}
        <Button size="sm" variant="ghost" onClick={() => setHistoryOpen(true)}>
          <History className="size-4" aria-hidden /> Historique
        </Button>
      </div>
      {historyOpen && <CommandHistory shutter={shutter} onClose={() => setHistoryOpen(false)} />}
    </Card>
  );
}

function CommandHistory({ shutter, onClose }: { shutter: ShutterView; onClose: () => void }) {
  const history = useQuery({ queryKey: keys.commands(shutter.id), queryFn: () => api.commands(shutter.id) });
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`Commandes — ${shutter.name}`} wide>
      {history.isLoading && <LoadingState rows={2} />}
      {history.isError && <ErrorState error={history.error} />}
      {history.data && history.data.length === 0 && <p className="text-sm text-ink-2">Aucune commande.</p>}
      <ul className="flex flex-col divide-y divide-line">
        {history.data?.map((c) => (
          <li key={c.id} className="flex flex-col gap-1 py-2 text-sm">
            <div className="flex flex-wrap items-center gap-2">
              <strong className="text-ink">{commandLabel[c.command]}</strong>
              <StatusBadge def={commandStatus(c.status)} />
              <span className="ml-auto text-xs text-muted">
                <TimeAgo iso={c.requested_at} />
              </span>
            </div>
            <p className="text-xs text-ink-2">
              Origine : {c.source}
              {c.confirmed_at && <> · confirmée <TimeAgo iso={c.confirmed_at} /></>}
              {c.error && ` · ${c.error}`}
            </p>
          </li>
        ))}
      </ul>
    </Dialog>
  );
}
