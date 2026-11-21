import { useMutation, useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, Fence, Footprints, History, Power, Square, Warehouse, type LucideIcon } from 'lucide-react';
import { useState, type CSSProperties } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { StatusBadge, TimeAgo, commandStatus } from '@/components/status';
import { Badge, type Tone } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import type { GateCommand, GateKind, GateView, PhysicalState } from '@/types/api';
import { CommandHistory } from './CommandHistory';
import { commandLabels, commandText } from './commands';

export const gateKindLabels: Record<GateKind, string> = { garage_door: 'Porte de garage', gate: 'Portail' };
export const gateKindIcons: Record<GateKind, LucideIcon> = { garage_door: Warehouse, gate: Fence };

/** État accordé au type : « porte » est féminin, « portail » masculin. */
const stateLabels: Record<GateKind, Record<PhysicalState, string>> = {
  garage_door: { open: 'Ouverte', closed: 'Fermée', opening: 'En ouverture', closing: 'En fermeture', stopped: 'Arrêtée' },
  gate: { open: 'Ouvert', closed: 'Fermé', opening: 'En ouverture', closing: 'En fermeture', stopped: 'Arrêté' },
};

const stateTones: Record<PhysicalState, Tone> = { open: 'warning', closed: 'good', opening: 'accent', closing: 'accent', stopped: 'warning' };

const commandIcons: Record<GateCommand, LucideIcon> = { open: ArrowUp, close: ArrowDown, stop: Square, pulse: Power, pedestrian: Footprints };

export function gateStateLabel(g: Pick<GateView, 'kind' | 'state'>): string {
  const s = g.state?.state;
  return s ? stateLabels[g.kind][s] : 'État inconnu';
}

export function gateStateTone(g: Pick<GateView, 'state'>): Tone {
  const s = g.state?.state;
  return s ? stateTones[s] : 'neutral';
}

/**
 * Commandes proposées. En mode impulsion, « Ouvrir » et « Fermer » n'existent
 * que lorsque l'état rapporté rend le sens certain, hors course en attente de
 * confirmation (le serveur le vérifie aussi) ; « Actionner » reste toujours
 * disponible, y compris pour arrêter.
 */
export function gateCommands(g: GateView): GateCommand[] {
  const s = g.pending_command ? null : g.state?.state;
  const out: GateCommand[] = [];
  if (g.control === 'separate') {
    out.push('open');
    if (g.can_stop) out.push('stop');
    out.push('close');
  } else {
    if (s === 'closed') out.push('open');
    if (s === 'open') out.push('close');
    out.push('pulse');
  }
  if (g.pedestrian) out.push('pedestrian');
  return out;
}

/**
 * Une commande qui peut ouvrir demande confirmation (toucher involontaire,
 * téléphone dans la poche). L'impulsion n'en demande pas quand l'ouvrant est
 * ouvert ou en mouvement : elle sert alors à fermer ou à arrêter, sans délai.
 */
export function needsConfirmation(cmd: GateCommand, state: PhysicalState | null | undefined): boolean {
  if (cmd === 'open' || cmd === 'pedestrian') return true;
  return cmd === 'pulse' && state !== 'open' && state !== 'opening' && state !== 'closing';
}

/**
 * Ouverture illustrée (0 : fermé, 1 : ouvert) ; en mouvement ou arrêté en cours de
 * course, la position réelle est inconnue : l'illustration se place à mi-course.
 */
export function gateOpenFraction(state: PhysicalState | null | undefined): number | null {
  if (state === 'closed') return 0;
  if (state === 'open') return 1;
  if (state === 'opening' || state === 'closing' || state === 'stopped') return 0.5;
  return null;
}

/**
 * Porte de garage (tablier à panneaux qui remonte) ou portail (deux vantaux qui
 * pivotent), animés selon l'état rapporté ; en mouvement, les panneaux défilent ou
 * les vantaux oscillent dans le sens de la course. Décoratif : l'état est aussi écrit.
 */
export function GateVisual({ gate }: { gate: Pick<GateView, 'kind' | 'state'> }) {
  const s = gate.state?.state;
  const open = gateOpenFraction(s);
  const travel = s === 'opening' ? 'gate-opening' : s === 'closing' ? 'gate-closing' : null;
  if (gate.kind === 'garage_door') {
    return (
      <div aria-hidden data-open={open ?? 'inconnu'} className={cn('gate-visual garage-visual relative h-14 w-16 shrink-0', open === null && 'opacity-60')}>
        <span className="absolute inset-x-0 top-0 h-3 [clip-path:polygon(50%_0,100%_100%,0_100%)] bg-line-strong" />
        <span className="absolute inset-x-1 top-3 bottom-0 overflow-hidden rounded-t-sm border-2 border-b-0 border-line-strong bg-surface">
          <span
            className={cn('garage-door absolute inset-x-0 top-0', travel)}
            style={{ height: open === null ? '100%' : `${Math.max(8, (1 - open) * 100)}%` }}
          />
          {open === null && <span className="absolute inset-0 grid place-items-center text-sm font-semibold text-muted">?</span>}
        </span>
      </div>
    );
  }
  const angle = open === null ? 0 : open * 68;
  return (
    <div aria-hidden data-open={open ?? 'inconnu'} className={cn('gate-visual relative flex h-14 w-20 shrink-0 items-end [perspective:140px]', open === null && 'opacity-60')}>
      <span className="absolute bottom-0 left-0 h-12 w-1.5 rounded-sm bg-line-strong" />
      <span className="absolute right-0 bottom-0 h-12 w-1.5 rounded-sm bg-line-strong" />
      <span className="absolute inset-x-1.5 bottom-1 flex h-9">
        <span className={cn('gate-leaf gate-leaf-left h-full w-1/2', travel)} style={{ '--leaf': `${angle}deg` } as CSSProperties} />
        <span className={cn('gate-leaf gate-leaf-right h-full w-1/2', travel)} style={{ '--leaf': `${-angle}deg` } as CSSProperties} />
      </span>
    </div>
  );
}

/** Raison pour laquelle les commandes sont indisponibles (ou `null`). */
export function gateDisabledReason(g: GateView, isAdmin: boolean, commandsEnabled: boolean): string | null {
  if (!isAdmin) return 'Réservé aux administrateurs';
  if (!commandsEnabled) return 'Commandes désactivées (Configuration › Sécurité)';
  if (!g.enabled) return 'Équipement désactivé';
  if (!g.configured) return `Configuration incomplète : ${g.missing.join(', ')}`;
  return null;
}

function useGateCommand(g: GateView) {
  const qc = useQueryClient();
  const { push } = useToast();
  return useMutation({
    mutationFn: (command: GateCommand) => api.sendCommand(g.id, command),
    onSuccess: (record) => {
      if (record.status === 'failed') push({ title: `${g.name} : ${commandLabels[record.command].toLowerCase()}`, message: commandStatus(record.status).label, tone: 'error' });
      void qc.invalidateQueries({ queryKey: keys.gates });
    },
    onError: (e) => push({ title: 'Commande refusée', message: errorMessage(e), tone: 'error' }),
  });
}

function GateButtons({ gate, reason, compact = false }: { gate: GateView; reason: string | null; compact?: boolean }) {
  const send = useGateCommand(gate);
  const [confirming, setConfirming] = useState<GateCommand | null>(null);
  const disabled = reason !== null || send.isPending;
  const commands = gateCommands(gate);
  const run = (cmd: GateCommand) => (needsConfirmation(cmd, gate.state?.state) ? setConfirming(cmd) : send.mutate(cmd));
  return (
    <>
      <div className={cn('flex flex-wrap gap-2', !compact && 'w-full')}>
        {commands.map((cmd) => {
          const Icon = commandIcons[cmd];
          return (
            <Button
              key={cmd}
              variant={cmd === 'pulse' || cmd === 'pedestrian' ? 'secondary' : 'primary'}
              size={compact ? 'sm' : 'md'}
              className={cn(!compact && 'flex-1 justify-center')}
              disabled={disabled}
              title={reason ?? undefined}
              aria-label={`${commandLabels[cmd]} « ${gate.name} »`}
              onClick={() => run(cmd)}
            >
              <Icon className="size-4" aria-hidden />
              {commandLabels[cmd]}
            </Button>
          );
        })}
      </div>
      <ConfirmDialog
        open={confirming !== null}
        onOpenChange={(o) => !o && setConfirming(null)}
        title={confirming ? `${commandLabels[confirming]} « ${gate.name} » ?` : ''}
        description={
          confirming === 'pulse'
            ? 'L’impulsion ouvre, arrête ou ferme selon l’état de la motorisation. Vérifiez que rien ne gêne le passage.'
            : 'La commande est envoyée immédiatement à la motorisation.'
        }
        confirmLabel={confirming ? commandLabels[confirming] : 'Confirmer'}
        danger={false}
        loading={send.isPending}
        onConfirm={() => {
          if (confirming) send.mutate(confirming, { onSettled: () => setConfirming(null) });
        }}
      />
    </>
  );
}

/** État, commandes et dernière commande (carte de la page, fenêtre du plan). */
export function GatePanel({ gate, commandsEnabled }: { gate: GateView; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const [historyOpen, setHistoryOpen] = useState(false);
  const reason = gateDisabledReason(gate, isAdmin, commandsEnabled);
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-3 rounded-lg bg-surface-2 p-3 text-sm">
        <GateVisual gate={gate} />
        <div className="flex flex-col">
          <span className="font-medium text-ink">{gateStateLabel(gate)}</span>
          <span className="text-xs text-muted">
            {gate.state ? (
              <>
                Rapporté <TimeAgo iso={gate.state.reported_at} />
              </>
            ) : gate.has_feedback ? (
              'Aucun retour d’état reçu pour le moment'
            ) : (
              'Aucun topic de retour d’état configuré'
            )}
          </span>
        </div>
      </div>
      <GateButtons gate={gate} reason={reason} />
      {reason && <p className="text-xs text-muted">{reason}</p>}
      <div className="flex items-center justify-between gap-2 border-t border-line pt-3 text-xs text-ink-2">
        {gate.last_command ? (
          <span className="flex flex-wrap items-center gap-1.5">
            Dernière commande : {commandText(gate.last_command)} <StatusBadge def={commandStatus(gate.last_command.status)} />
          </span>
        ) : (
          <span>Aucune commande envoyée</span>
        )}
        <Button size="sm" variant="ghost" onClick={() => setHistoryOpen(true)}>
          <History className="size-4" aria-hidden /> Historique
        </Button>
      </div>
      {historyOpen && <CommandHistory device={gate} onClose={() => setHistoryOpen(false)} />}
    </div>
  );
}

export function GateCard({ gate, roomName, commandsEnabled }: { gate: GateView; roomName?: string; commandsEnabled: boolean }) {
  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-ink">{gate.name}</h3>
          <p className="text-xs text-muted">
            {gateKindLabels[gate.kind]} · {roomName ?? 'Sans pièce'}
          </p>
        </div>
        {gate.configured ? <Badge tone={gateStateTone(gate)}>{gateStateLabel(gate)}</Badge> : <Badge tone="warning">À configurer</Badge>}
      </div>
      <GatePanel gate={gate} commandsEnabled={commandsEnabled} />
    </Card>
  );
}

/** Ligne compacte (vue d'ensemble). */
export function GateRow({ gate, commandsEnabled }: { gate: GateView; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const reason = gateDisabledReason(gate, isAdmin, commandsEnabled);
  const Icon = gateKindIcons[gate.kind];
  return (
    <li className="flex flex-wrap items-center gap-3 py-2">
      <Icon className={cn('size-4 shrink-0', gate.state?.state === 'open' ? 'text-warning' : 'text-muted')} aria-hidden />
      <div className="flex min-w-0 flex-col">
        <span className="truncate text-sm text-ink">{gate.name}</span>
        <span className="text-xs text-muted">{gateStateLabel(gate)}</span>
      </div>
      <div className="ml-auto">{isAdmin ? <GateButtons gate={gate} reason={reason} compact /> : null}</div>
    </li>
  );
}
