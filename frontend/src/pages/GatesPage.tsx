import { useQuery } from '@tanstack/react-query';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { GateCard } from '@/features/devices/GateControls';

export function GatesPage() {
  const gates = useQuery({ queryKey: keys.gates, queryFn: api.gates, refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 30_000 });
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const commandsEnabled = settings.data?.security?.device_commands_enabled ?? false;

  return (
    <>
      <PageHeader title="Garage et portail" description="État rapporté par le contact d'ouverture ou la motorisation, commandes confirmées par retour d'état" />
      {gates.isLoading && <LoadingState />}
      {gates.isError && <ErrorState error={gates.error} onRetry={() => void gates.refetch()} />}
      {gates.data && gates.data.length === 0 && (
        <NotConfigured
          description="Aucune porte de garage ni aucun portail n'est encore configuré."
          steps={[
            'Ajoutez un équipement de type « Porte de garage » ou « Portail » dans Pièces et équipements.',
            'Choisissez le mode de commande : impulsion sur le contact sec de la motorisation (bouton « pas à pas ») ou commandes séparées.',
            'Appliquez un préréglage (Shelly, Zigbee2MQTT) ou renseignez les topics et payloads de vos modules, contact d’ouverture compris.',
            'Autorisez l’envoi de commandes dans Configuration › Sécurité.',
          ]}
          link={{ to: '/rooms', label: 'Pièces et équipements' }}
        />
      )}
      {gates.data && gates.data.length > 0 && !commandsEnabled && (
        <p className="mb-4 rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink-2">
          L'envoi de commandes est désactivé (Configuration › Sécurité). Les états restent consultables.
        </p>
      )}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3 3xl:grid-cols-4 4xl:grid-cols-6">
        {gates.data?.map((g) => (
          <GateCard key={g.id} gate={g} roomName={rooms.data?.find((r) => r.id === g.room_id)?.name} commandsEnabled={commandsEnabled} />
        ))}
      </div>
    </>
  );
}
