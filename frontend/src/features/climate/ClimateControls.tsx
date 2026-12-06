import { useMutation, useQueryClient } from '@tanstack/react-query';
import { AirVent, ChartLine, Droplets, Fan, Flame, History, Minus, Plus, Power, RefreshCw, Snowflake, TriangleAlert } from 'lucide-react';
import { useCallback, useEffect, useState, type ComponentType } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { StatusBadge, TimeAgo, commandStatus } from '@/components/status';
import { Badge, type Tone } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Select } from '@/components/ui/form';
import { CommandHistory } from '@/features/devices/CommandHistory';
import { commandText } from '@/features/devices/commands';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import type { ClimateMode, ClimateSettings, ClimateView, FanSpeed } from '@/types/api';
import { ClimateHistoryDialog } from './ClimateHistory';
import { clampTarget, climateModeLabels, climateModes, climateOptions, climateStateLabel, describeClimateSettings, fanSpeedLabels, fanSpeeds, formatTemperature, indoorTemperature } from './climate';

const modeIcons: Record<ClimateMode, ComponentType<{ className?: string }>> = {
  heat: Flame,
  cool: Snowflake,
  auto: RefreshCw,
  dry: Droplets,
  fan: Fan,
};

/** Couleur du badge d'état : chaud, froid, arrêté ou en défaut. */
function stateTone(ac: ClimateView): Tone {
  const s = ac.state;
  if (!s || s.module_online === false || s.online === false) return 'warning';
  if (s.power !== true) return 'neutral';
  return 'accent';
}

/** Raison pour laquelle les commandes sont indisponibles (ou `null`). */
export function climateDisabledReason(ac: ClimateView, isAdmin: boolean, commandsEnabled: boolean): string | null {
  if (!isAdmin) return 'Réservé aux administrateurs';
  if (!commandsEnabled) return 'Commandes désactivées (Configuration › Sécurité)';
  if (!ac.enabled) return 'Équipement désactivé';
  if (!ac.configured) return `Configuration incomplète : ${ac.missing.join(', ')}`;
  if (ac.state?.module_online === false) return 'Module Faikin hors ligne';
  return null;
}

export function useClimateCommand(ac: ClimateView) {
  const qc = useQueryClient();
  const { push } = useToast();
  return useMutation({
    mutationFn: (settings: ClimateSettings) => api.sendClimate(ac.id, settings),
    onSuccess: (record, settings) => {
      if (record.status === 'failed') push({ title: `${ac.name} : ${describeClimateSettings(settings).toLowerCase()}`, message: commandStatus(record.status).label, tone: 'error' });
      void qc.invalidateQueries({ queryKey: keys.climates });
    },
    onError: (e) => push({ title: 'Commande refusée', message: errorMessage(e), tone: 'error' }),
  });
}

const FINAL_STATUSES = new Set(['confirmed', 'failed', 'timeout', 'rejected', 'unconfirmable']);

/**
 * Consigne réglée par paliers : les appuis successifs sur − ou + s'accumulent
 * et partent en une seule commande après une courte pause. La valeur choisie
 * reste affichée jusqu'au retour d'état (ou à l'échec de la commande).
 */
function TargetControl({ ac, reason, onSend, size = 'md' }: { ac: ClimateView; reason: string | null; onSend: (t: number) => void; size?: 'sm' | 'md' }) {
  const reported = ac.state?.target_temperature;
  const status = ac.last_command?.status;
  const [draft, setDraft] = useState<number | null>(null);
  const [armed, setArmed] = useState(false);
  // Ajustement pendant le rendu (et non dans un effet) : nouvel état rapporté
  // ou commande terminée → la valeur rapportée reprend la main.
  const [seen, setSeen] = useState({ reported, status });
  if (seen.reported !== reported || seen.status !== status) {
    setSeen({ reported, status });
    if (!armed && (seen.reported !== reported || (status !== undefined && FINAL_STATUSES.has(status)))) setDraft(null);
  }
  useEffect(() => {
    if (!armed || draft === null) return;
    const timer = window.setTimeout(() => {
      setArmed(false);
      if (reported === undefined || Math.abs(reported - draft) > 0.01) onSend(draft);
      else setDraft(null);
    }, 900);
    return () => window.clearTimeout(timer);
  }, [armed, draft, reported, onSend]);

  const shown = draft ?? reported;
  const step = ac.temperature_step > 0 ? ac.temperature_step : 0.5;
  const bump = (delta: number) => {
    const base = shown ?? (ac.min_temperature + ac.max_temperature) / 2;
    setDraft(clampTarget(base + delta, ac));
    setArmed(true);
  };
  const disabled = reason !== null;
  const btn = size === 'md' ? 'size-10' : 'size-8';
  return (
    <div className="flex items-center gap-2" role="group" aria-label={`Consigne de « ${ac.name} »`}>
      <Button
        variant="secondary"
        className={cn(btn, 'justify-center p-0')}
        disabled={disabled || (shown !== undefined && shown <= ac.min_temperature)}
        title={reason ?? 'Baisser la consigne'}
        aria-label="Baisser la consigne"
        onClick={() => bump(-step)}
      >
        <Minus className="size-4" aria-hidden />
      </Button>
      <output className={cn('min-w-[5.5rem] text-center font-semibold text-ink tabular', size === 'md' ? 'text-2xl' : 'text-base', draft !== null && 'text-accent')} aria-live="polite">
        {shown !== undefined ? formatTemperature(shown) : '— °C'}
      </output>
      <Button
        variant="secondary"
        className={cn(btn, 'justify-center p-0')}
        disabled={disabled || (shown !== undefined && shown >= ac.max_temperature)}
        title={reason ?? 'Monter la consigne'}
        aria-label="Monter la consigne"
        onClick={() => bump(step)}
      >
        <Plus className="size-4" aria-hidden />
      </Button>
    </div>
  );
}

/** Icône du climatiseur : souffle animé quand il fonctionne, teinte selon le mode. */
export function ClimateGlyph({ ac, size = 'md' }: { ac: ClimateView; size?: 'sm' | 'md' }) {
  const s = ac.state;
  const on = s?.power === true;
  const heating = on && (s?.mode === 'heat' || (s?.mode === 'auto' && s.heating === true));
  const cooling = on && (s?.mode === 'cool' || (s?.mode === 'auto' && s.heating === false));
  return (
    <span
      aria-hidden
      data-on={on}
      className={cn(
        'device-glyph grid shrink-0 place-items-center rounded-full',
        size === 'md' ? 'size-11' : 'size-6',
        on ? 'device-on' : 'text-muted',
        heating ? 'text-serious' : cooling ? 'text-accent' : on ? 'text-good' : undefined,
      )}
    >
      <AirVent className={size === 'md' ? 'size-7' : 'size-4'} />
    </span>
  );
}

function Reading({ label, value, title }: { label: string; value: number | undefined; title?: string }) {
  return (
    <div className="flex flex-col" title={title}>
      <span className="text-xs text-muted">{label}</span>
      <span className="text-lg font-medium text-ink tabular">{value !== undefined ? formatTemperature(value) : '—'}</span>
    </div>
  );
}

export function ClimateCard({ ac, roomName, commandsEnabled }: { ac: ClimateView; roomName?: string; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const [historyOpen, setHistoryOpen] = useState(false);
  const [chartOpen, setChartOpen] = useState(false);
  const send = useClimateCommand(ac);
  const { mutate } = send;
  const sendTarget = useCallback((t: number) => mutate({ target_temperature: t }), [mutate]);
  const reason = climateDisabledReason(ac, isAdmin, commandsEnabled);
  const s = ac.state;
  const on = s?.power === true;
  const busy = send.isPending;
  const options = climateOptions.filter((o) => s?.[o.key] !== undefined);
  const room = indoorTemperature(s);

  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0">
          <h3 className="truncate text-sm font-semibold text-ink">{ac.name}</h3>
          <p className="text-xs text-muted">
            {roomName ?? 'Sans pièce'}
            {s?.model && ` · ${s.model}`}
          </p>
        </div>
        {ac.configured ? <Badge tone={stateTone(ac)}>{climateStateLabel(s)}</Badge> : <Badge tone="warning">À configurer</Badge>}
      </div>

      <div className="flex items-center gap-4 rounded-lg bg-surface-2 p-3">
        <ClimateGlyph ac={ac} />
        <Reading label="Pièce" value={room} title={s?.room_temperature === undefined && s?.inlet_temperature !== undefined ? 'Air aspiré par l’unité intérieure' : undefined} />
        <Reading label="Extérieur" value={s?.outside_temperature} />
        {s?.compressor_frequency !== undefined && (
          <div className="ml-auto flex flex-col text-right" title="Fréquence du compresseur">
            <span className="text-xs text-muted">Compresseur</span>
            <span className="text-sm text-ink-2 tabular">{Math.round(s.compressor_frequency)} Hz</span>
          </div>
        )}
      </div>

      {(ac.stale || s?.online === false || s?.module_online === false) && (
        <p className="flex items-start gap-1.5 rounded-lg bg-warning-soft px-3 py-2 text-xs text-ink">
          <TriangleAlert className="mt-0.5 size-3.5 shrink-0" aria-hidden />
          {s?.module_online === false
            ? 'Le module Faikin est déconnecté du broker MQTT : vérifiez son alimentation et son Wi-Fi.'
            : s?.online === false
              ? 'Le module ne communique plus avec le climatiseur (câble S21 / X50A).'
              : 'Aucune nouvelle du module depuis plusieurs minutes : l’état affiché peut être ancien.'}
        </p>
      )}

      <div className="flex flex-wrap items-center justify-between gap-3">
        <Button
          variant={on ? 'primary' : 'secondary'}
          disabled={reason !== null || busy}
          loading={busy}
          title={reason ?? undefined}
          aria-label={`${on ? 'Éteindre' : 'Allumer'} « ${ac.name} »`}
          onClick={() => send.mutate({ power: !on })}
        >
          <Power className="size-4" aria-hidden />
          {on ? 'Éteindre' : 'Allumer'}
        </Button>
        <TargetControl ac={ac} reason={reason} onSend={sendTarget} />
      </div>

      <div role="radiogroup" aria-label="Mode de fonctionnement" className="grid grid-cols-5 gap-1 rounded-lg bg-surface-2 p-1">
        {climateModes.map((m) => {
          const Icon = modeIcons[m];
          const active = s?.mode === m;
          return (
            <button
              key={m}
              type="button"
              role="radio"
              aria-checked={active}
              disabled={reason !== null || busy}
              title={reason ?? climateModeLabels[m]}
              onClick={() => send.mutate(on ? { mode: m } : { power: true, mode: m })}
              className={cn(
                'flex flex-col items-center gap-0.5 rounded-md px-1 py-1.5 text-[11px] text-ink-2 transition-colors disabled:cursor-not-allowed disabled:opacity-60',
                active ? 'bg-surface text-ink shadow-sm' : 'hover:bg-surface/60',
              )}
            >
              <Icon className={cn('size-4', active && (m === 'heat' ? 'text-serious' : m === 'cool' ? 'text-accent' : 'text-ink'))} aria-hidden />
              <span className="truncate">{m === 'dry' ? 'Déshum.' : m === 'fan' ? 'Ventil.' : climateModeLabels[m]}</span>
            </button>
          );
        })}
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <label className="flex items-center gap-2 text-sm text-ink-2">
          <Fan className="size-4" aria-hidden />
          Ventilation
          <Select
            className="w-auto"
            value={s?.fan ?? ''}
            disabled={reason !== null || busy}
            onChange={(e) => e.target.value && send.mutate({ fan: e.target.value as FanSpeed })}
          >
            {s?.fan === undefined && <option value="">—</option>}
            {fanSpeeds.map((f) => (
              <option key={f} value={f}>
                {fanSpeedLabels[f]}
              </option>
            ))}
          </Select>
        </label>
        {options.map((o) => {
          const active = s?.[o.key] === true;
          return (
            <button
              key={o.key}
              type="button"
              aria-pressed={active}
              disabled={reason !== null || busy}
              title={reason ?? o.hint}
              onClick={() => {
                const patch: ClimateSettings = {};
                patch[o.key] = !active;
                send.mutate(patch);
              }}
              className={cn(
                'rounded-full border px-2.5 py-1 text-xs transition-colors disabled:cursor-not-allowed disabled:opacity-60',
                active ? 'border-transparent bg-accent-soft text-accent-ink' : 'border-line text-ink-2 hover:bg-surface-2',
              )}
            >
              {o.label}
            </button>
          );
        })}
      </div>

      {reason && <p className="text-xs text-muted">{reason}</p>}

      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line pt-3 text-xs text-ink-2">
        <span className="flex min-w-0 flex-wrap items-center gap-1.5">
          {ac.last_command ? (
            <>
              Dernière commande : {commandText(ac.last_command)} <StatusBadge def={commandStatus(ac.last_command.status)} />
            </>
          ) : ac.reported_at ? (
            <>
              Rapporté <TimeAgo iso={ac.reported_at} />
            </>
          ) : ac.has_feedback ? (
            'Aucun message du module pour le moment'
          ) : (
            'Aucun topic d’état configuré'
          )}
        </span>
        <span className="flex gap-1">
          {ac.record_measurements && (
            <Button size="sm" variant="ghost" onClick={() => setChartOpen(true)}>
              <ChartLine className="size-4" aria-hidden /> Courbes
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={() => setHistoryOpen(true)}>
            <History className="size-4" aria-hidden /> Historique
          </Button>
        </span>
      </div>
      {historyOpen && <CommandHistory device={ac} onClose={() => setHistoryOpen(false)} />}
      {chartOpen && <ClimateHistoryDialog ac={ac} onClose={() => setChartOpen(false)} />}
    </Card>
  );
}

/** Ligne compacte (vue d'ensemble, kiosque). */
export function ClimateRow({ ac, commandsEnabled }: { ac: ClimateView; commandsEnabled: boolean }) {
  const { isAdmin } = useAuth();
  const reason = climateDisabledReason(ac, isAdmin, commandsEnabled);
  const send = useClimateCommand(ac);
  const on = ac.state?.power === true;
  const room = indoorTemperature(ac.state);
  return (
    <li className="flex items-center gap-3 py-2">
      <ClimateGlyph ac={ac} size="sm" />
      <div className="flex min-w-0 flex-col">
        <span className="truncate text-sm text-ink">{ac.name}</span>
        <span className="text-xs text-muted">
          {climateStateLabel(ac.state)}
          {on && ac.state?.target_temperature !== undefined && ` · ${formatTemperature(ac.state.target_temperature)}`}
          {room !== undefined && ` · pièce ${formatTemperature(room)}`}
        </span>
      </div>
      {isAdmin && (
        <Button
          size="sm"
          className="ml-auto"
          variant={on ? 'primary' : 'secondary'}
          disabled={reason !== null || send.isPending}
          loading={send.isPending}
          title={reason ?? undefined}
          aria-label={`${on ? 'Éteindre' : 'Allumer'} « ${ac.name} »`}
          onClick={() => send.mutate({ power: !on })}
        >
          <Power className="size-4" aria-hidden />
          {on ? 'Éteindre' : 'Allumer'}
        </Button>
      )}
    </li>
  );
}
