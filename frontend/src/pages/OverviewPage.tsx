import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Check, LayoutGrid, MonitorPlay, RefreshCw, RotateCcw } from 'lucide-react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState } from '@/components/states';
import { mqttStatus } from '@/components/status';
import { Button } from '@/components/ui/button';
import { useBabyphoneSettings } from '@/features/babyphone/babyphone';
import { OverviewGrid } from '@/features/overview/OverviewGrid';
import { defaultOverviewLayout, isDefaultLayout, loadOverviewLayout, saveOverviewLayout, type OverviewLayout } from '@/features/overview/layout';
import { useOverviewWidgets } from '@/features/overview/widgets';
import { formatAgo, formatDateTime } from '@/lib/format';
import type { Overview } from '@/types/api';

export function OverviewPage() {
  const overview = useQuery({ queryKey: keys.overview, queryFn: api.overview, refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const general = settings.data?.general;
  const [layout, setLayout] = useState<OverviewLayout>(loadOverviewLayout);
  const [editing, setEditing] = useState(false);
  const isDefault = isDefaultLayout(layout, defaultOverviewLayout);

  const updateLayout = (next: OverviewLayout) => {
    setLayout(next);
    saveOverviewLayout(next);
  };

  return (
    <>
      <PageHeader
        title="Vue d'ensemble"
        description={
          overview.data ? (
            <span>
              Dernière actualisation : <span title={formatDateTime(overview.data.server_time)}>{formatAgo(overview.data.server_time)}</span> · mises à jour en temps réel
            </span>
          ) : undefined
        }
        actions={
          editing ? (
            <>
              <Button size="sm" variant="ghost" onClick={() => updateLayout(defaultOverviewLayout)} disabled={isDefault}>
                <RotateCcw className="size-4" aria-hidden /> Disposition par défaut
              </Button>
              <Button size="sm" variant="primary" onClick={() => setEditing(false)}>
                <Check className="size-4" aria-hidden /> Terminer
              </Button>
            </>
          ) : (
            <>
              <Link to="/kiosk">
                <Button size="sm" variant="ghost">
                  <MonitorPlay className="size-4" aria-hidden /> Mode kiosque
                </Button>
              </Link>
              <Button size="sm" variant="ghost" onClick={() => setEditing(true)}>
                <LayoutGrid className="size-4" aria-hidden /> Personnaliser
              </Button>
              <Button size="sm" onClick={() => void overview.refetch()} loading={overview.isFetching}>
                <RefreshCw className="size-4" aria-hidden /> Actualiser
              </Button>
            </>
          )
        }
      />
      {overview.isLoading && <LoadingState rows={4} />}
      {overview.isError && <ErrorState error={overview.error} onRetry={() => void overview.refetch()} />}
      {overview.data && (
        <OverviewContent
          data={overview.data}
          unit={general?.temperature_unit ?? 'celsius'}
          showHumidity={general?.show_humidity ?? true}
          previews={general?.dashboard_camera_previews ?? 2}
          outdoorId={general?.outdoor_device_id ?? null}
          commandsEnabled={settings.data?.security?.device_commands_enabled ?? false}
          layout={layout}
          editing={editing}
          onLayoutChange={updateLayout}
        />
      )}
    </>
  );
}

function OverviewContent({
  data,
  unit,
  showHumidity,
  previews,
  outdoorId,
  commandsEnabled,
  layout,
  editing,
  onLayoutChange,
}: {
  data: Overview;
  unit: 'celsius' | 'fahrenheit';
  showHumidity: boolean;
  previews: number;
  outdoorId: string | null;
  commandsEnabled: boolean;
  layout: OverviewLayout;
  editing: boolean;
  onLayoutChange: (layout: OverviewLayout) => void;
}) {
  const widgets = useOverviewWidgets({ data, unit, showHumidity, previews, outdoorId, commandsEnabled });
  const babyphone = useBabyphoneSettings();

  return (
    <div className="flex flex-col gap-4">
      {data.mqtt.state !== 'connected' && (
        <div role="status" className="rounded-xl border border-warning/50 bg-warning-soft px-4 py-3 text-sm text-ink">
          <strong>Broker MQTT : {mqttStatus(data.mqtt.state).label.toLowerCase()}.</strong>{' '}
          {data.mqtt.detail ?? data.mqtt.last_error ?? ''} Les températures affichées sont les dernières valeurs connues.{' '}
          <Link to="/health" className="text-accent hover:underline">
            Diagnostic
          </Link>
        </div>
      )}
      <OverviewGrid layout={layout} widgets={widgets} editing={editing} onChange={onLayoutChange} exclude={babyphone.enabled ? undefined : ['babyphone']} />
    </div>
  );
}
