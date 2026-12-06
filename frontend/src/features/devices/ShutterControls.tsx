import { useMutation, useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowDownToLine, ArrowUp, ArrowUpToLine, History, Info, Loader2, Pause, Square, WifiOff, type LucideIcon } from 'lucide-react';
import { useId, useState, type ButtonHTMLAttributes, type CSSProperties, type ReactNode } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { TimeAgo, commandStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useAuth } from '@/hooks/useAuth';
import { useToast, type ToastTone } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import type { PhysicalState, Room, ShutterCommand, ShutterGroupResult, ShutterView } from '@/types/api';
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

const stateIcons: Record<PhysicalState, LucideIcon> = {
  open: ArrowUpToLine,
  closed: ArrowDownToLine,
  opening: ArrowUp,
  closing: ArrowDown,
  stopped: Pause,
};

const isMoving = (s: ShutterView) => s.state?.state === 'opening' || s.state?.state === 'closing';

/** État rapporté, position comprise si le volet la gère. */
export function shutterStateText(s: ShutterView): string {
  const state = s.state;
  if (!state) return 'État inconnu';
  const label = state.state ? shutterStateLabels[state.state] : 'État inconnu';
  return s.capabilities.position && state.position !== null ? `${label} · ${Math.round(state.position)} %` : label;
}

/** Part fermée du volet (0 : ouvert, 1 : fermé), `null` si l'état rapporté ne permet pas de la connaître. */
export function closedFraction(s: ShutterView): number | null {
  const state = s.state;
  if (!state) return null;
  if (state.position !== null) return 1 - Math.min(100, Math.max(0, state.position)) / 100;
  if (state.state === 'open') return 0;
  if (state.state === 'closed') return 1;
  return null;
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

/** Volet illustré : le tablier descend selon la position rapportée (décoratif, l'état est aussi écrit). */
export function ShutterVisual({ shutter, size = 'md' }: { shutter: ShutterView; size?: 'sm' | 'md' }) {
  const closed = closedFraction(shutter);
  const md = size === 'md';
  const state = shutter.state?.state;
  // En mouvement : les lames défilent dans le sens de la course.
  const travel = state === 'opening' ? 'shutter-opening' : state === 'closing' ? 'shutter-closing' : null;
  return (
    <div
      aria-hidden
      className={cn(
        'relative shrink-0 overflow-hidden rounded-md border-line-strong',
        md ? 'h-24 w-16 border-2' : 'h-8 w-7 border',
        closed === null ? 'border-dashed bg-surface-2' : 'shutter-window',
      )}
    >
      {md && <span className="absolute inset-y-0 left-1/2 w-0.5 -translate-x-1/2 bg-line-strong/60" />}
      {closed !== null && (
        <span className={cn('shutter-apron absolute inset-x-0 top-0 transition-[height] duration-700 ease-out motion-reduce:transition-none', travel)} style={{ height: `${closed * 100}%` }}>
          <span className={cn('absolute inset-x-0 bottom-0 bg-ink-2', md ? 'h-1' : 'h-0.5', isMoving(shutter) && 'animate-pulse-dot')} />
        </span>
      )}
      {md && <span className="absolute inset-x-0 top-0 h-1.5 bg-line-strong" />}
      {closed === null && (
        <span className={cn('absolute inset-0 grid place-items-center font-semibold text-muted', md ? 'text-lg' : 'text-xs', travel && 'travel-bob text-accent')}>
          {state === 'opening' ? '↑' : state === 'closing' ? '↓' : '?'}
        </span>
      )}
    </div>
  );
}

/** Boutons accolés (contrôle segmenté). */
function Segmented({ label, vertical = false, children }: { label: string; vertical?: boolean; children: ReactNode }) {
  return (
    <div role="group" aria-label={label} className={cn('inline-flex shrink-0 overflow-hidden rounded-lg border border-line bg-surface', vertical ? 'flex-col divide-y divide-line' : 'divide-x divide-line')}>
      {children}
    </div>
  );
}

function Segment({ className, ...props }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type="button"
      className={cn(
        'inline-flex h-8 items-center justify-center gap-1.5 px-2.5 text-sm font-medium whitespace-nowrap text-ink transition-colors hover:bg-surface-2 focus-visible:-outline-offset-2 disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent',
        className,
      )}
      {...props}
    />
  );
}

/** Ouvrir, arrêter, fermer : `pending` (commande en cours d'envoi) affiche un indicateur sur son bouton. */
function MoveButtons({
  label,
  supported,
  disabled,
  title,
  pending,
  onMove,
  ariaLabel,
  vertical = false,
  showLabels = false,
}: {
  label: string;
  supported: (cmd: Move) => boolean;
  disabled: boolean;
  title: (cmd: Move, supported: boolean) => string | undefined;
  pending: ShutterCommand | null;
  onMove: (cmd: Move) => void;
  ariaLabel: (cmd: Move) => string;
  vertical?: boolean;
  showLabels?: boolean;
}) {
  return (
    <Segmented label={label} vertical={vertical}>
      {moves.map(({ cmd, icon: Icon }) => {
        const ok = supported(cmd);
        const Shown = pending === cmd ? Loader2 : Icon;
        return (
          <Segment key={cmd} className={cn(vertical && 'h-9 w-11')} disabled={!ok || disabled} title={title(cmd, ok)} aria-label={ariaLabel(cmd)} onClick={() => onMove(cmd)}>
            <Shown className={cn('size-4', pending === cmd && 'animate-spin')} aria-hidden />
            {showLabels && commandLabels[cmd]}
          </Segment>
        );
      })}
    </Segmented>
  );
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

/** Commandes de mouvement d'un volet (`compact` : en ligne, sinon empilées comme un interrupteur mural). */
function ShutterMoves({ shutter, reason, send, compact = false }: { shutter: ShutterView; reason: string | null; send: ReturnType<typeof useShutterCommand>; compact?: boolean }) {
  return (
    <MoveButtons
      label={`Commandes de « ${shutter.name} »`}
      vertical={!compact}
      supported={(cmd) => shutter.capabilities[cmd]}
      disabled={reason !== null || send.isPending}
      title={(cmd, ok) => (!ok ? 'Capacité non déclarée' : (reason ?? commandLabels[cmd]))}
      pending={send.isPending ? (send.variables?.command ?? null) : null}
      ariaLabel={(cmd) => `${commandLabels[cmd]} « ${shutter.name} »`}
      onMove={(cmd) => send.mutate({ command: cmd })}
    />
  );
}

function PositionControl({ shutter, disabled, onSend }: { shutter: ShutterView; disabled: boolean; onSend: (value: number) => void }) {
  const id = useId();
  const current = shutter.state?.position;
  const [target, setTarget] = useState(() => (current !== null && current !== undefined ? Math.round(current / 5) * 5 : 50));
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center justify-between gap-2 text-xs">
        <label htmlFor={id} className="font-medium text-ink-2">
          Position cible
        </label>
        <span className="text-ink-2">
          <span className="font-semibold text-ink tabular">{target} %</span> ouvert
        </span>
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
        className="range"
        style={{ '--fill': `${target}%` } as CSSProperties}
        onChange={(e) => setTarget(Number(e.target.value))}
      />
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Segmented label="Positions prédéfinies">
          {presets.map((p) => (
            <Segment
              key={p}
              className="tabular"
              disabled={disabled}
              aria-label={`Positionner « ${shutter.name} » à ${p} %`}
              onClick={() => {
                setTarget(p);
                onSend(p);
              }}
            >
              {p} %
            </Segment>
          ))}
        </Segmented>
        <Button size="sm" disabled={disabled} aria-label={`Positionner « ${shutter.name} » à ${target} %`} onClick={() => onSend(target)}>
          Positionner
        </Button>
      </div>
    </div>
  );
}

/** Grande valeur (position, à défaut état) et ligne d'état rapporté. */
function ShutterReading({ shutter }: { shutter: ShutterView }) {
  const state = shutter.state;
  if (!state) {
    return (
      <>
        <p className="text-base font-semibold text-muted">État inconnu</p>
        <p className="mt-0.5 text-xs text-muted">
          {shutter.transport === 'shelly_http'
            ? 'Aucun relevé du module pour le moment'
            : shutter.has_feedback
              ? 'Aucun retour d’état reçu pour le moment'
              : 'Aucun topic de retour d’état configuré'}
        </p>
      </>
    );
  }
  const label = state.state ? shutterStateLabels[state.state] : 'État inconnu';
  const Icon = state.state ? stateIcons[state.state] : Info;
  const position = shutter.capabilities.position ? state.position : null;
  return (
    <>
      {position !== null ? (
        <p className="flex items-baseline gap-1.5">
          <span className="text-3xl font-semibold tracking-tight text-ink tabular">{Math.round(position)} %</span>
          <span className="text-sm text-ink-2">ouvert</span>
        </p>
      ) : (
        <p className="text-xl font-semibold tracking-tight text-ink">{label}</p>
      )}
      {position !== null && (
        <p className={cn('mt-0.5 flex items-center gap-1 text-xs text-ink-2', isMoving(shutter) && 'font-medium text-accent-ink')}>
          <Icon className={cn('size-3.5', isMoving(shutter) && 'animate-pulse-dot')} aria-hidden />
          {label}
        </p>
      )}
      <p className="mt-0.5 text-xs text-muted">
        Rapporté <TimeAgo iso={state.reported_at} />
      </p>
    </>
  );
}

const toneText = { good: 'text-good', critical: 'text-critical', warning: 'text-warning', serious: 'text-serious', accent: 'text-accent', neutral: 'text-muted' } as const;

/** Dernière commande et accès à l'historique. */
function LastCommand({ shutter }: { shutter: ShutterView }) {
  const [historyOpen, setHistoryOpen] = useState(false);
  const last = shutter.last_command;
  const status = last ? commandStatus(last.status) : null;
  const StatusIcon = status?.icon;
  return (
    <div className="flex items-center justify-between gap-2 border-t border-line pt-2 text-xs text-ink-2">
      {last && status && StatusIcon ? (
        <span className="inline-flex min-w-0 items-center gap-1.5" title={status.label}>
          <StatusIcon className={cn('size-3.5 shrink-0', toneText[status.tone])} aria-hidden />
          <span className="truncate">
            {commandText(last)} · {status.label.toLowerCase()}
          </span>
        </span>
      ) : (
        <span className="text-muted">Aucune commande envoyée</span>
      )}
      <Button size="sm" variant="ghost" className="-mr-2 shrink-0" aria-label={`Historique des commandes de « ${shutter.name} »`} title="Historique des commandes" onClick={() => setHistoryOpen(true)}>
        <History className="size-4" aria-hidden />
      </Button>
      {historyOpen && <CommandHistory device={shutter} onClose={() => setHistoryOpen(false)} />}
    </div>
  );
}

/** Volet piloté en HTTP dont le module ne répond plus (ou répond mal). */
function ConnectionNotice({ shutter }: { shutter: ShutterView }) {
  const connection = shutter.connection;
  if (!shutter.enabled || !connection || connection.reachable !== false) return null;
  return (
    <p className="flex items-start gap-1.5 text-xs text-critical" role="status">
      <WifiOff className="mt-px size-3.5 shrink-0" aria-hidden />
      <span>
        Module injoignable{connection.error ? ` : ${connection.error}` : ''}
        {connection.last_seen && (
          <>
            {' '}
            (vu <TimeAgo iso={connection.last_seen} />)
          </>
        )}
      </span>
    </p>
  );
}

/**
 * État et commandes d'un volet (page des volets, fenêtre du plan).
 * `generalNotice` : affiche aussi les raisons communes à tous les volets
 * (lecteur, commandes désactivées), que la page signale une seule fois.
 */
export function ShutterPanel({
  shutter,
  commandsEnabled,
  showName = false,
  history = false,
  generalNotice = true,
}: {
  shutter: ShutterView;
  commandsEnabled: boolean;
  showName?: boolean;
  history?: boolean;
  generalNotice?: boolean;
}) {
  const { isAdmin } = useAuth();
  const send = useShutterCommand(shutter);
  const reason = shutterDisabledReason(shutter, isAdmin, commandsEnabled);
  const notice = generalNotice || (isAdmin && commandsEnabled) ? reason : null;
  const disabled = reason !== null || send.isPending;
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-4">
        <ShutterVisual shutter={shutter} />
        <div className="min-w-0 flex-1">
          {showName && (
            <div className="mb-1 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
              <h3 className="truncate text-sm font-semibold text-ink">{shutter.name}</h3>
              {!shutter.configured && <Badge tone="warning">À configurer</Badge>}
              {!shutter.enabled && <Badge>Désactivé</Badge>}
              {shutter.enabled && shutter.connection?.reachable === false && <Badge tone="critical">Injoignable</Badge>}
            </div>
          )}
          <ShutterReading shutter={shutter} />
          {shutter.pending_command && (
            <p className="mt-1 inline-flex items-center gap-1 text-xs text-accent-ink">
              <Loader2 className="size-3 animate-spin" aria-hidden /> En attente de confirmation
            </p>
          )}
        </div>
        <ShutterMoves shutter={shutter} reason={reason} send={send} />
      </div>
      {shutter.capabilities.position && <PositionControl shutter={shutter} disabled={disabled} onSend={(value) => send.mutate({ command: 'set_position', value })} />}
      <ConnectionNotice shutter={shutter} />
      {notice && (
        <p className="flex items-start gap-1.5 text-xs text-muted">
          <Info className="mt-px size-3.5 shrink-0" aria-hidden />
          {notice}
        </p>
      )}
      {history && <LastCommand shutter={shutter} />}
    </div>
  );
}

/** Ligne compacte (vue d'ensemble). */
export function ShutterRow({ shutter, commandsEnabled }: { shutter: ShutterView; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const send = useShutterCommand(shutter);
  const reason = shutterDisabledReason(shutter, isAdmin, commandsEnabled);
  return (
    <li className="flex items-center gap-3 py-2">
      <ShutterVisual shutter={shutter} size="sm" />
      <div className="flex min-w-0 flex-col">
        <span className="truncate text-sm text-ink">{shutter.name}</span>
        <span className={cn('text-xs', isMoving(shutter) ? 'text-accent-ink' : 'text-muted')}>{shutterStateText(shutter)}</span>
      </div>
      <div className="ml-auto">{isAdmin ? <ShutterMoves shutter={shutter} reason={reason} send={send} compact /> : null}</div>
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
    <MoveButtons
      label={`Commandes groupées : ${scope}`}
      showLabels={!compact}
      supported={(cmd) => targets.some((s) => s.capabilities[cmd])}
      disabled={reason !== null || send.isPending}
      title={(cmd, ok) => reason ?? (ok ? `${commandLabels[cmd]} ${scope}` : 'Aucun volet ne déclare cette capacité')}
      pending={send.isPending ? (send.variables ?? null) : null}
      ariaLabel={(cmd) => `${commandLabels[cmd]} ${scope}`}
      onMove={(cmd) => send.mutate(cmd)}
    />
  );
}
