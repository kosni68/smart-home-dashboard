import { useQuery } from '@tanstack/react-query';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { SwitchCard } from '@/features/devices/SwitchControls';

export function SwitchesPage() {
  const switches = useQuery({ queryKey: keys.switches, queryFn: api.switches, refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 30_000 });
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors });
  const commandsEnabled = settings.data?.security?.device_commands_enabled ?? false;
  const powerOf = (id: string) => sensors.data?.find((s) => s.device_id === id)?.readings.find((r) => r.kind === 'power')?.value;

  return (
    <>
      <PageHeader title="Prises et interrupteurs" description="État rapporté par les modules et commandes confirmées par retour d'état" />
      {switches.isLoading && <LoadingState />}
      {switches.isError && <ErrorState error={switches.error} onRetry={() => void switches.refetch()} />}
      {switches.data && switches.data.length === 0 && (
        <NotConfigured
          description="Aucune prise ni aucun interrupteur n'est encore configuré."
          steps={[
            'Ajoutez un équipement de type « Prise / interrupteur » dans Pièces et équipements.',
            'Choisissez un préréglage (Shelly, Tasmota, Zigbee2MQTT) ou renseignez les topics et payloads de votre module.',
            'Facultatif : associez une liaison MQTT de puissance (W) au même équipement pour afficher la consommation.',
            'Autorisez l’envoi de commandes dans Configuration › Sécurité.',
          ]}
          link={{ to: '/rooms', label: 'Pièces et équipements' }}
        />
      )}
      {switches.data && switches.data.length > 0 && !commandsEnabled && (
        <p className="mb-4 rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink-2">
          L'envoi de commandes est désactivé (Configuration › Sécurité). Les états restent consultables.
        </p>
      )}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3 3xl:grid-cols-4 4xl:grid-cols-6">
        {switches.data?.map((sw) => (
          <SwitchCard key={sw.id} sw={sw} roomName={rooms.data?.find((r) => r.id === sw.room_id)?.name} commandsEnabled={commandsEnabled} power={powerOf(sw.id)} />
        ))}
      </div>
    </>
  );
}
