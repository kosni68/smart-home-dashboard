import { useMutation, useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, Blinds, History, Square, type LucideIcon } from 'lucide-react';
import { useId, useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { StatusBadge, TimeAgo, commandStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { useAuth } from '@/hooks/useAuth';
import { useToast, type ToastTone } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import type { Room, ShutterCommand, ShutterGroupResult, ShutterView } from '@/types/api';
import { CommandHistory } from './CommandHistory';
import { commandLabels, commandText } from './commands';
import { shutterStateLabels } from './ShutterConfigForm';

type Move = Exclude<ShutterCommand, 'set_position'>;

/** Commandes de mouvement, dans l'ordre d'affichage. */
const moves: { cmd: Move; icon: LucideIcon }[] = [
  { cmd: 'open', icon: ArrowUp },
  { cmd: 'stop', icon: Square },
  { cmd: 'close', icon: ArrowDown },
];

/** Positions proposées en un geste (100 % = ouvert). */
const presets = [25, 50, 75];

/** État rapporté, position comprise si le volet la gère. */
export function shutterStateText(s: ShutterView): string {
  const state = s.state;
  if (!state) return 'État inconnu';
  const label = state.state ? shutterStateLabels[state.state] : 'État inconnu';
  return s.capabilities.position && state.position !== null ? `${label} · ${Math.round(state.position)} %` : label;
}

export interface ShutterGroup {
  key: string;
  name: string;
  shutters: ShutterView[];
}

/** Volets regroupés par pièce (ordre des pièces), ceux sans pièce connue à la fin. */
export function groupShuttersByRoom(shutters: ShutterView[], rooms: Room[]): ShutterGroup[] {
  const groups: ShutterGroup[] = rooms.map((r) => ({ key: r.id, name: r.name, shutters: shutters.filter((s) => s.room_id === r.id) }));
  const others = shutters.filter((s) => !rooms.some((r) => r.id === s.room_id));
  return [...groups, { key: 'none', name: 'Sans pièce', shutters: others }].filter((g) => g.shutters.length > 0);
}

/** Raison pour laquelle les commandes sont indisponibles (ou `null`). */
export function shutterDisabledReason(s: ShutterView, isAdmin: boolean, commandsEnabled: boolean): string | null {
  if (!isAdmin) return 'Réservé aux administrateurs';
  if (!commandsEnabled) return 'Commandes désactivées';
  if (!s.enabled) return 'Équipement désactivé';
  const missing = s.missing.filter((m) => !m.startsWith('topic de retour'));
  if (missing.length > 0) return `Configuration incomplète : ${missing.join(', ')}`;
  return null;
}

function useShutterCommand(s: ShutterView) {
  const qc = useQueryClient();
  const { push } = useToast();
  return useMutation({
    mutationFn: ({ command, value }: { command: ShutterCommand; value?: number }) => api.sendCommand(s.id, command, value),
    onSuccess: (record) => {
      push({
        title: `Commande « ${commandText(record).toLowerCase()} »`,
        message: `${s.name} · ${commandStatus(record.status).label}`,
        tone: record.status === 'failed' ? 'error' : 'info',
      });
      void qc.invalidateQueries({ queryKey: keys.shutters });
    },
    onError: (e) => push({ title: 'Commande refusée', message: errorMessage(e), tone: 'error' }),
  });
}

/** Ouvrir, arrêter, fermer et, si le volet le gère, positionnement précis (pas en version compacte). */
export function ShutterControls({ shutter, reason, compact = false }: { shutter: ShutterView; reason: string | null; compact?: boolean }) {
  const send = useShutterCommand(shutter);
  const disabled = reason !== null || send.isPending;
  return (
    <div className="flex flex-col gap-3">
      <div className={cn('flex', compact ? 'gap-1' : 'gap-2')}>
        {moves.map(({ cmd, icon: Icon }) => {
          const supported = shutter.capabilities[cmd];
          return (
            <Button
              key={cmd}
              size={compact ? 'sm' : 'md'}
              className={cn(compact ? 'px-2' : 'flex-1 justify-center')}
              disabled={!supported || disabled}
              title={!supported ? 'Capacité non déclarée' : (reason ?? (compact ? commandLabels[cmd] : undefined))}
              aria-label={`${commandLabels[cmd]} « ${shutter.name} »`}
              onClick={() => send.mutate({ command: cmd })}
            >
              <Icon className="size-4" aria-hidden />
              {!compact && commandLabels[cmd]}
            </Button>
          );
        })}
      </div>
      {!compact && shutter.capabilities.position && (
        <PositionControl shutter={shutter} disabled={disabled} onSend={(value) => send.mutate({ command: 'set_position', value })} />
      )}
    </div>
  );
}

function PositionControl({ shutter, disabled, onSend }: { shutter: ShutterView; disabled: boolean; onSend: (value: number) => void }) {
  const id = useId();
  const current = shutter.state?.position;
  const [target, setTarget] = useState(() => (current !== null && current !== undefined ? Math.round(current / 5) * 5 : 50));
  return (
    <div className="flex flex-col gap-2 rounded-lg border border-line p-3">
      <div className="flex items-center justify-between gap-2 text-xs">
        <label htmlFor={id} className="text-ink-2">
          Position cible (100 % = ouvert)
        </label>
        <span className="font-medium text-ink tabular">{target} %</span>
      </div>
      <input
        id={id}
        type="range"
        min={0}
        max={100}
        step={5}
        value={target}
        disabled={disabled}
        aria-valuetext={`${target} % ouvert`}
        className="w-full accent-accent disabled:cursor-not-allowed disabled:opacity-50"
        onChange={(e) => setTarget(Number(e.target.value))}
      />
      <div className="flex flex-wrap items-center gap-1.5">
        {presets.map((p) => (
          <Button
            key={p}
            size="sm"
            variant="ghost"
            className="tabular"
            disabled={disabled}
            aria-label={`Positionner « ${shutter.name} » à ${p} %`}
            onClick={() => {
              setTarget(p);
              onSend(p);
            }}
          >
            {p} %
          </Button>
        ))}
        <Button size="sm" className="ml-auto" disabled={disabled} aria-label={`Positionner « ${shutter.name} » à ${target} %`} onClick={() => onSend(target)}>
          Positionner
        </Button>
      </div>
    </div>
  );
}

/** État rapporté par l'équipement (jamais la dernière commande envoyée). */
function ShutterState({ shutter }: { shutter: ShutterView }) {
  const state = shutter.state;
  return (
    <div className="rounded-lg bg-surface-2 p-3 text-sm">
      <p className="text-xs text-ink-2">État rapporté par l'équipement</p>
      {state ? (
        <>
          <p className="mt-1 font-medium text-ink">{shutterStateText(shutter)}</p>
          {shutter.capabilities.position && state.position !== null && (
            <div className="mt-2 h-2 overflow-hidden rounded-full bg-line" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={state.position} aria-label="Position (100 % = ouvert)">
              <div className="h-full rounded-full bg-accent" style={{ width: `${state.position}%` }} />
            </div>
          )}
          <p className="mt-1 text-xs text-muted">
            Rapporté <TimeAgo iso={state.reported_at} />
          </p>
        </>
      ) : (
        <p className="mt-1 text-ink-2">{shutter.has_feedback ? 'Aucun retour d’état reçu pour le moment' : 'Aucun topic de retour d’état configuré'}</p>
      )}
    </div>
  );
}

/** État et commandes d'un volet (carte, fenêtre du plan). */
export function ShutterPanel({ shutter, commandsEnabled }: { shutter: ShutterView; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const reason = shutterDisabledReason(shutter, isAdmin, commandsEnabled);
  return (
    <div className="flex flex-col gap-3">
      <ShutterState shutter={shutter} />
      <ShutterControls shutter={shutter} reason={reason} />
      {reason && <p className="text-xs text-muted">{reason}</p>}
    </div>
  );
}

export function ShutterCard({ shutter, roomName, commandsEnabled }: { shutter: ShutterView; roomName?: string; commandsEnabled: boolean }) {
  const [historyOpen, setHistoryOpen] = useState(false);
  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h3 className="text-sm font-semibold text-ink">{shutter.name}</h3>
          <p className="text-xs text-muted">{roomName ?? 'Sans pièce'}</p>
        </div>
        {shutter.configured ? <Badge tone="good">Configuré</Badge> : <Badge tone="warning">À configurer</Badge>}
      </div>
      <ShutterPanel shutter={shutter} commandsEnabled={commandsEnabled} />
      <div className="flex items-center justify-between gap-2 border-t border-line pt-3 text-xs text-ink-2">
        {shutter.last_command ? (
          <span className="flex flex-wrap items-center gap-1.5">
            Dernière commande : {commandText(shutter.last_command)} <StatusBadge def={commandStatus(shutter.last_command.status)} />
          </span>
        ) : (
          <span>Aucune commande envoyée</span>
        )}
        <Button size="sm" variant="ghost" onClick={() => setHistoryOpen(true)}>
          <History className="size-4" aria-hidden /> Historique
        </Button>
      </div>
      {historyOpen && <CommandHistory device={shutter} onClose={() => setHistoryOpen(false)} />}
    </Card>
  );
}

/** Ligne compacte (vue d'ensemble). */
export function ShutterRow({ shutter, commandsEnabled }: { shutter: ShutterView; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const reason = shutterDisabledReason(shutter, isAdmin, commandsEnabled);
  return (
    <li className="flex items-center gap-3 py-2">
      <Blinds className="size-4 shrink-0 text-muted" aria-hidden />
      <div className="flex min-w-0 flex-col">
        <span className="truncate text-sm text-ink">{shutter.name}</span>
        <span className="text-xs text-muted">{shutterStateText(shutter)}</span>
      </div>
      <div className="ml-auto">{isAdmin ? <ShutterControls shutter={shutter} reason={reason} compact /> : null}</div>
    </li>
  );
}

/** Notification résumant une commande groupée : volets atteints et raisons des refus. */
export function groupCommandToast(command: ShutterCommand, scope: string, results: ShutterGroupResult[]): { title: string; message: string; tone: ToastTone } {
  const sent = results.filter((r) => r.record !== null).length;
  const refusals = results.filter((r) => r.record === null).map((r) => `${r.name} : ${r.error ?? 'commande refusée'}`);
  const summary = `Envoyée à ${sent} volet${sent > 1 ? 's' : ''} sur ${results.length}.`;
  return {
    title: `${commandLabels[command]} ${scope}`,
    message: [summary, ...refusals].join(' '),
    tone: sent === 0 ? 'error' : refusals.length > 0 ? 'warning' : 'info',
  };
}

/**
 * Commandes groupées d'un ensemble de volets (tous, ou ceux d'une pièce).
 * Seuls les volets activés sont visés ; chacun garde ses propres protections.
 * `scope` complète les libellés : « tous les volets », « les volets « Salon » ».
 */
export function ShutterGroupControls({ shutters, scope, commandsEnabled, compact = false }: { shutters: ShutterView[]; scope: string; commandsEnabled: boolean; compact?: boolean }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const targets = shutters.filter((s) => s.enabled);
  const send = useMutation({
    mutationFn: (command: ShutterCommand) =>
      api.sendShutterGroupCommand(
        command,
        targets.map((s) => s.id),
      ),
    onSuccess: ({ results }, command) => {
      push(groupCommandToast(command, scope, results));
      void qc.invalidateQueries({ queryKey: keys.shutters });
    },
    onError: (e) => push({ title: 'Commande refusée', message: errorMessage(e), tone: 'error' }),
  });
  const reason = !commandsEnabled ? 'Commandes désactivées' : targets.length === 0 ? 'Aucun volet activé' : null;
  return (
    <div className={cn('flex', compact ? 'gap-1' : 'gap-2')} role="group" aria-label={`Commandes groupées : ${scope}`}>
      {moves.map(({ cmd, icon: Icon }) => {
        const supported = targets.some((s) => s.capabilities[cmd]);
        return (
          <Button
            key={cmd}
            size="sm"
            className={cn(compact && 'px-2')}
            disabled={!supported || reason !== null || send.isPending}
            title={reason ?? (supported ? `${commandLabels[cmd]} ${scope}` : 'Aucun volet ne déclare cette capacité')}
            aria-label={`${commandLabels[cmd]} ${scope}`}
            onClick={() => send.mutate(cmd)}
          >
            <Icon className="size-4" aria-hidden />
            {!compact && commandLabels[cmd]}
          </Button>
        );
      })}
    </div>
  );
}
