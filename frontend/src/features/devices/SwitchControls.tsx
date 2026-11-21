import { useMutation, useQueryClient } from '@tanstack/react-query';
import { History, Power, Zap } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { StatusBadge, TimeAgo, commandStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import { useValueChange } from '@/lib/motion';
import type { SwitchCommand, SwitchView } from '@/types/api';
import { CommandHistory } from './CommandHistory';
import { commandLabels } from './commands';

export function switchStateLabel(sw: SwitchView): string {
  const on = sw.state?.on;
  return on === true ? 'Allumé' : on === false ? 'Éteint' : 'État inconnu';
}

/** Raison pour laquelle les commandes sont indisponibles (ou `null`). */
function disabledReason(sw: SwitchView, isAdmin: boolean, commandsEnabled: boolean): string | null {
  if (!isAdmin) return 'Réservé aux administrateurs';
  if (!commandsEnabled) return 'Commandes désactivées (Configuration › Sécurité)';
  if (!sw.enabled) return 'Équipement désactivé';
  if (!sw.configured) return `Configuration incomplète : ${sw.missing.join(', ')}`;
  return null;
}

function useSwitchCommand(sw: SwitchView) {
  const qc = useQueryClient();
  const { push } = useToast();
  return useMutation({
    mutationFn: (command: SwitchCommand) => api.sendCommand(sw.id, command),
    onSuccess: (record) => {
      if (record.status === 'failed') push({ title: `${sw.name} : ${commandLabels[record.command].toLowerCase()}`, message: commandStatus(record.status).label, tone: 'error' });
      void qc.invalidateQueries({ queryKey: keys.switches });
    },
    onError: (e) => push({ title: 'Commande refusée', message: errorMessage(e), tone: 'error' }),
  });
}

/** Commande principale : bascule si l'état est connu, sinon les deux boutons. */
function SwitchButtons({ sw, reason, compact = false }: { sw: SwitchView; reason: string | null; compact?: boolean }) {
  const send = useSwitchCommand(sw);
  const on = sw.state?.on;
  const disabled = reason !== null || send.isPending;
  if (on === true || on === false) {
    return (
      <Button
        variant={on ? 'primary' : 'secondary'}
        size={compact ? 'sm' : 'md'}
        className={cn(!compact && 'w-full justify-center')}
        disabled={disabled}
        loading={send.isPending}
        title={reason ?? undefined}
        aria-label={`${on ? 'Éteindre' : 'Allumer'} « ${sw.name} »`}
        onClick={() => send.mutate(on ? 'off' : 'on')}
      >
        <Power className="size-4" aria-hidden />
        {on ? 'Éteindre' : 'Allumer'}
      </Button>
    );
  }
  return (
    <div className={cn('flex gap-2', !compact && 'w-full')}>
      {(['on', 'off'] as const).map((cmd) => (
        <Button
          key={cmd}
          size={compact ? 'sm' : 'md'}
          className={cn(!compact && 'flex-1 justify-center')}
          disabled={disabled}
          title={reason ?? undefined}
          aria-label={`${commandLabels[cmd]} « ${sw.name} »`}
          onClick={() => send.mutate(cmd)}
        >
          {commandLabels[cmd]}
        </Button>
      ))}
    </div>
  );
}

/**
 * Icône de la prise : halo lumineux qui respire quand elle est allumée, petit rebond
 * à chaque changement d'état rapporté.
 */
export function SwitchGlyph({ on, size = 'md' }: { on: boolean | null | undefined; size?: 'sm' | 'md' }) {
  const { key } = useValueChange(on === true ? 1 : on === false ? 0 : null);
  return (
    <span
      key={key}
      aria-hidden
      data-on={on === true}
      className={cn(
        'device-glyph grid shrink-0 place-items-center rounded-full',
        size === 'md' ? 'size-11' : 'size-6',
        on ? 'device-on text-accent' : 'text-muted',
        key > 0 && 'device-pop',
      )}
    >
      <Power className={size === 'md' ? 'size-7' : 'size-4'} />
    </span>
  );
}

export function SwitchCard({ sw, roomName, commandsEnabled, power }: { sw: SwitchView; roomName?: string; commandsEnabled: boolean; power?: number | null }) {
  const { isAdmin } = useAuth();
  const [historyOpen, setHistoryOpen] = useState(false);
  const reason = disabledReason(sw, isAdmin, commandsEnabled);
  const on = sw.state?.on;
  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-ink">{sw.name}</h3>
          <p className="text-xs text-muted">{roomName ?? 'Sans pièce'}</p>
        </div>
        {sw.configured ? <Badge tone={on ? 'accent' : 'neutral'}>{switchStateLabel(sw)}</Badge> : <Badge tone="warning">À configurer</Badge>}
      </div>
      <div className="flex items-center gap-3 rounded-lg bg-surface-2 p-3 text-sm">
        <SwitchGlyph on={on} />
        <div className="flex flex-col">
          <span className="font-medium text-ink">{switchStateLabel(sw)}</span>
          <span className="text-xs text-muted">
            {sw.state ? (
              <>
                Rapporté <TimeAgo iso={sw.state.reported_at} />
              </>
            ) : sw.has_feedback ? (
              'Aucun retour d’état reçu pour le moment'
            ) : (
              'Aucun topic de retour d’état configuré'
            )}
          </span>
        </div>
        {power !== undefined && power !== null && (
          <span className="ml-auto inline-flex items-center gap-1 text-base font-medium text-ink tabular" title="Puissance mesurée">
            <Zap className="size-4 text-warning" aria-hidden />
            {formatNumber(power, power < 10 ? 1 : 0)} W
          </span>
        )}
      </div>
      <SwitchButtons sw={sw} reason={reason} />
      {reason && <p className="text-xs text-muted">{reason}</p>}
      <div className="flex items-center justify-between gap-2 border-t border-line pt-3 text-xs text-ink-2">
        {sw.last_command ? (
          <span className="flex flex-wrap items-center gap-1.5">
            Dernière commande : {commandLabels[sw.last_command.command]} <StatusBadge def={commandStatus(sw.last_command.status)} />
          </span>
        ) : (
          <span>Aucune commande envoyée</span>
        )}
        <Button size="sm" variant="ghost" onClick={() => setHistoryOpen(true)}>
          <History className="size-4" aria-hidden /> Historique
        </Button>
      </div>
      {historyOpen && <CommandHistory device={sw} onClose={() => setHistoryOpen(false)} />}
    </Card>
  );
}

/** Ligne compacte (vue d'ensemble). */
export function SwitchRow({ sw, commandsEnabled }: { sw: SwitchView; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const reason = disabledReason(sw, isAdmin, commandsEnabled);
  return (
    <li className="flex items-center gap-3 py-2">
      <SwitchGlyph on={sw.state?.on} size="sm" />
      <div className="flex min-w-0 flex-col">
        <span className="truncate text-sm text-ink">{sw.name}</span>
        <span className="text-xs text-muted">{switchStateLabel(sw)}</span>
      </div>
      <div className="ml-auto">{isAdmin ? <SwitchButtons sw={sw} reason={reason} compact /> : null}</div>
    </li>
  );
}
