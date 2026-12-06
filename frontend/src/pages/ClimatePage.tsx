import { useQuery } from '@tanstack/react-query';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { ClimateCard } from '@/features/climate/ClimateControls';

export function ClimatePage() {
  const climates = useQuery({ queryKey: keys.climates, queryFn: api.climates, refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 30_000 });
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const commandsEnabled = settings.data?.security?.device_commands_enabled ?? false;

  return (
    <>
      <PageHeader title="Climatisation" description="Climatiseurs Daikin pilotés en MQTT par un module Faikin : état rapporté, réglages confirmés par retour d’état" />
      {climates.isLoading && <LoadingState />}
      {climates.isError && <ErrorState error={climates.error} onRetry={() => void climates.refetch()} />}
      {climates.data && climates.data.length === 0 && (
        <NotConfigured
          description="Aucun climatiseur n'est encore configuré."
          steps={[
            'Branchez un module Faikin (ESP32-Faikin) sur l’unité intérieure et indiquez-lui le broker MQTT du tableau de bord (page Wi-Fi du module).',
            'Ajoutez un équipement de type « Climatiseur (Faikin) » dans Pièces et équipements, puis saisissez le nom du module et cliquez sur « Remplir les topics ».',
            'Autorisez l’envoi de commandes dans Configuration › Sécurité.',
          ]}
          link={{ to: '/rooms', label: 'Pièces et équipements' }}
        />
      )}
      {climates.data && climates.data.length > 0 && !commandsEnabled && (
        <p className="mb-4 rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink-2">
          L'envoi de commandes est désactivé (Configuration › Sécurité). Les états restent consultables.
        </p>
      )}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3 3xl:grid-cols-4">
        {climates.data?.map((ac) => (
          <ClimateCard key={ac.id} ac={ac} roomName={rooms.data?.find((r) => r.id === ac.room_id)?.name} commandsEnabled={commandsEnabled} />
        ))}
      </div>
    </>
  );
}
