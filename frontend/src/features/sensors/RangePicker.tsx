import { useState } from 'react';
import { Field, Input } from '@/components/ui/form';
import { cn } from '@/lib/cn';
import type { HistoryPreset, HistoryRange } from './HistoryChart';

const PRESETS: { value: HistoryPreset; label: string; title: string; ms: number }[] = [
  { value: '24h', label: '24 h', title: '24 dernières heures', ms: 24 * 3_600_000 },
  { value: '7d', label: '7 j', title: '7 derniers jours', ms: 7 * 86_400_000 },
  { value: '30d', label: '30 j', title: '30 derniers jours', ms: 30 * 86_400_000 },
  { value: '365d', label: '1 an', title: '12 derniers mois', ms: 365 * 86_400_000 },
];

const HOUR = 3_600_000;
/** Limite du serveur (3 ans). */
const MAX_SPAN = 3 * 366 * 86_400_000;

/** Bornes concrètes d'une plage (une période prédéfinie court jusqu'à maintenant). */
export function rangeBounds(range: HistoryRange, now = Date.now()): { from: number; to: number } {
  if (typeof range !== 'string') return range;
  return { from: now - PRESETS.find((p) => p.value === range)!.ms, to: now };
}

const pad = (n: number) => String(n).padStart(2, '0');

/** Valeur d'un champ `datetime-local` (heure locale, à la minute). */
export function toLocalInput(ts: number): string {
  const d = new Date(ts);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function rangeError(from: string, to: string, now = Date.now()): string | null {
  const a = from ? new Date(from).getTime() : NaN;
  const b = to ? new Date(to).getTime() : NaN;
  if (Number.isNaN(a) || Number.isNaN(b)) return 'Indiquez une date de début et une date de fin.';
  if (a >= now) return 'Le début doit être dans le passé.';
  if (b <= a) return 'La fin doit suivre le début.';
  if (b - a < HOUR) return 'La plage doit couvrir au moins une heure.';
  if (b - a > MAX_SPAN) return 'La plage est limitée à 3 ans.';
  return null;
}

interface RangePickerProps {
  value: HistoryRange;
  onChange: (range: HistoryRange) => void;
}

/** Périodes prédéfinies et bouton « Personnalisée » (les dates se règlent avec `CustomRangeFields`). */
export function RangePresets({ value, onChange }: RangePickerProps) {
  const custom = typeof value !== 'string';
  const button = (active: boolean) =>
    cn('rounded-md px-2.5 py-1 text-sm whitespace-nowrap', active ? 'bg-accent-soft font-medium text-accent-ink' : 'text-ink-2 hover:text-ink');
  return (
    <div role="group" aria-label="Période" className="flex flex-wrap rounded-lg border border-line p-0.5">
      {PRESETS.map((p) => (
        <button key={p.value} type="button" title={p.title} onClick={() => onChange(p.value)} aria-pressed={value === p.value} className={button(value === p.value)}>
          {p.label}
        </button>
      ))}
      <button
        type="button"
        onClick={() => {
          if (custom) return;
          // Part de la période affichée, arrondie à la minute.
          const { from, to } = rangeBounds(value);
          onChange({ from: Math.floor(from / 60_000) * 60_000, to: Math.floor(to / 60_000) * 60_000 });
        }}
        aria-pressed={custom}
        className={button(custom)}
      >
        Personnalisée
      </button>
    </div>
  );
}

/**
 * Dates de début et de fin d'une plage libre. La plage n'est appliquée que valide ;
 * une saisie incomplète ou incohérente reste affichée avec son message d'erreur.
 */
export function CustomRangeFields({ value, onChange }: { value: { from: number; to: number }; onChange: (range: { from: number; to: number }) => void }) {
  const [from, setFrom] = useState(() => toLocalInput(value.from));
  const [to, setTo] = useState(() => toLocalInput(value.to));
  // La plage a changé ailleurs (« Définir comme plage ») : les champs suivent.
  const [synced, setSynced] = useState(value);
  if (synced.from !== value.from || synced.to !== value.to) {
    setSynced(value);
    setFrom(toLocalInput(value.from));
    setTo(toLocalInput(value.to));
  }
  const error = rangeError(from, to);
  const update = (nextFrom: string, nextTo: string) => {
    setFrom(nextFrom);
    setTo(nextTo);
    if (rangeError(nextFrom, nextTo)) return;
    const next = { from: new Date(nextFrom).getTime(), to: new Date(nextTo).getTime() };
    setSynced(next);
    onChange(next);
  };
  const now = toLocalInput(Date.now());
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex flex-wrap items-start gap-3">
        <Field label="Du">
          {(props) => <Input {...props} type="datetime-local" value={from} max={now} onChange={(e) => update(e.target.value, to)} aria-invalid={error ? true : undefined} className="w-auto" />}
        </Field>
        <Field label="Au">
          {(props) => <Input {...props} type="datetime-local" value={to} onChange={(e) => update(from, e.target.value)} aria-invalid={error ? true : undefined} className="w-auto" />}
        </Field>
      </div>
      {error && (
        <p role="alert" className="text-xs text-critical">
          {error}
        </p>
      )}
    </div>
  );
}
