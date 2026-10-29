import { useQuery } from '@tanstack/react-query';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { ShutterCard, ShutterGroupControls, groupShuttersByRoom } from '@/features/devices/ShutterControls';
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
        actions={isAdmin && all.length > 1 ? <ShutterGroupControls shutters={all} scope="tous les volets" commandsEnabled={commandsEnabled} /> : undefined}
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
      {all.length > 0 && !commandsEnabled && (
        <p className="mb-4 rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink-2">
          L'envoi de commandes est désactivé (Configuration › Sécurité). Les états restent consultables.
        </p>
      )}
      <div className="flex flex-col gap-6">
        {groups.map((g) => (
          <section key={g.key} aria-label={groups.length > 1 ? g.name : undefined}>
            {groups.length > 1 && (
              <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                <h2 className="text-base font-semibold text-ink">{g.name}</h2>
                {isAdmin && g.shutters.length > 1 && <ShutterGroupControls shutters={g.shutters} scope={`les volets « ${g.name} »`} commandsEnabled={commandsEnabled} compact />}
              </div>
            )}
            <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
              {g.shutters.map((s) => (
                <ShutterCard key={s.id} shutter={s} roomName={rooms.data?.find((r) => r.id === s.room_id)?.name} commandsEnabled={commandsEnabled} />
              ))}
            </div>
          </section>
        ))}
      </div>
    </>
  );
}
