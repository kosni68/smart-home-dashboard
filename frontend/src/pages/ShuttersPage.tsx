import { useQuery } from '@tanstack/react-query';
import { Info } from 'lucide-react';
import { useId } from 'react';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { Card } from '@/components/ui/card';
import { ShutterGroupControls, ShutterPanel, groupShuttersByRoom, type ShutterGroup } from '@/features/devices/ShutterControls';
import { useAuth } from '@/hooks/useAuth';

export function ShuttersPage() {
  const shutters = useQuery({ queryKey: keys.shutters, queryFn: api.shutters, refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 30_000 });
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const { isAdmin } = useAuth();
  const commandsEnabled = settings.data?.security?.device_commands_enabled ?? false;
  const all = shutters.data ?? [];
  const groups = groupShuttersByRoom(all, rooms.data ?? []);

  return (
    <>
      <PageHeader
        title="Volets roulants"
        description="État rapporté par les équipements et commandes confirmées par retour d'état"
        actions={
          isAdmin && all.length > 1 ? (
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-sm text-ink-2">Tous les volets</span>
              <ShutterGroupControls shutters={all} scope="tous les volets" commandsEnabled={commandsEnabled} />
            </div>
          ) : undefined
        }
      />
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
      {all.length > 0 && (!isAdmin || !commandsEnabled) && (
        <p className="mb-4 flex items-start gap-2 rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink-2">
          <Info className="mt-0.5 size-4 shrink-0" aria-hidden />
          {!isAdmin ? (
            <span>
              <strong className="font-medium text-ink">Réservé aux administrateurs</strong> : les volets restent consultables, les commandes ne sont pas disponibles.
            </span>
          ) : (
            <span>L'envoi de commandes est désactivé (Configuration › Sécurité). Les états restent consultables.</span>
          )}
        </p>
      )}
      <div className="grid grid-cols-1 items-start gap-4 lg:grid-cols-2 2xl:grid-cols-3 3xl:grid-cols-4 4xl:grid-cols-5">
        {groups.map((g) => (
          <RoomShutters key={g.key} group={g} titled={groups.length > 1} commandsEnabled={commandsEnabled} />
        ))}
      </div>
    </>
  );
}

/** Volets d'une pièce, avec les commandes de la pièce dès qu'elle en compte plusieurs. */
function RoomShutters({ group, titled, commandsEnabled }: { group: ShutterGroup; titled: boolean; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const titleId = useId();
  const count = group.shutters.length;
  return (
    <Card>
      <section aria-labelledby={titled ? titleId : undefined}>
        {titled && (
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-4 py-3">
            <div className="min-w-0">
              <h2 id={titleId} className="truncate text-base font-semibold text-ink">
                {group.name}
              </h2>
              <p className="text-xs text-muted">
                {count} volet{count > 1 ? 's' : ''}
              </p>
            </div>
            {isAdmin && count > 1 && <ShutterGroupControls shutters={group.shutters} scope={`les volets « ${group.name} »`} commandsEnabled={commandsEnabled} compact />}
          </div>
        )}
        <ul className="divide-y divide-line">
          {group.shutters.map((s) => (
            <li key={s.id} className="p-4">
              <ShutterPanel shutter={s} commandsEnabled={commandsEnabled} showName history generalNotice={false} />
            </li>
          ))}
        </ul>
      </section>
    </Card>
  );
}
