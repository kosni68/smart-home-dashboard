import { useQuery } from '@tanstack/react-query';
import { api, keys } from '@/api/endpoints';
import { ErrorState, LoadingState } from '@/components/states';
import { StatusBadge, TimeAgo, commandStatus } from '@/components/status';
import { Dialog } from '@/components/ui/dialog';
import { commandLabels } from './commands';

/** Historique des commandes d'un équipement (volet, prise). */
export function CommandHistory({ device, onClose }: { device: { id: string; name: string }; onClose: () => void }) {
  const history = useQuery({ queryKey: keys.commands(device.id), queryFn: () => api.commands(device.id) });
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`Commandes — ${device.name}`} wide>
      {history.isLoading && <LoadingState rows={2} />}
      {history.isError && <ErrorState error={history.error} />}
      {history.data && history.data.length === 0 && <p className="text-sm text-ink-2">Aucune commande.</p>}
      <ul className="flex flex-col divide-y divide-line">
        {history.data?.map((c) => (
          <li key={c.id} className="flex flex-col gap-1 py-2 text-sm">
            <div className="flex flex-wrap items-center gap-2">
              <strong className="text-ink">{commandLabels[c.command]}</strong>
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
