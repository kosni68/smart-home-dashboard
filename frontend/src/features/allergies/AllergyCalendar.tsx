import { Pill } from 'lucide-react';
import { cn } from '@/lib/cn';
import { dominant, formatDay, monthGrid, pollenDotClass, pollenLevels, severities, severityCellClass } from '@/lib/pollen';
import type { AllergyEntry, PollenDay } from '@/types/api';

const weekdays = ['lun.', 'mar.', 'mer.', 'jeu.', 'ven.', 'sam.', 'dim.'];

/** Mois du journal : ressenti noté (couleur et intensité), traitement et pic de pollens de chaque jour. */
export function AllergyCalendar({
  year,
  month,
  entries,
  pollen,
  today,
  onSelect,
}: {
  year: number;
  month: number;
  entries: AllergyEntry[];
  pollen: PollenDay[];
  today: string;
  onSelect: (day: string) => void;
}) {
  const byDay = new Map(entries.map((e) => [e.day, e]));
  const pollenByDay = new Map(pollen.map((p) => [p.date, p.levels]));
  return (
    <table className="w-full table-fixed border-separate border-spacing-1">
      <caption className="sr-only">Journal des allergies, {new Date(year, month, 1).toLocaleDateString('fr-FR', { month: 'long', year: 'numeric' })}</caption>
      <thead>
        <tr>
          {weekdays.map((d) => (
            <th key={d} scope="col" className="pb-1 text-xs font-medium text-ink-2">
              {d}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {monthGrid(year, month).map((week, i) => (
          <tr key={i}>
            {week.map((day, j) => {
              if (!day) return <td key={j} />;
              const entry = byDay.get(day);
              const top = dominant(pollenByDay.get(day));
              const future = day > today;
              const label = [
                formatDay(day),
                entry ? `ressenti : ${severities[entry.severity]?.label ?? entry.severity}` : future ? 'à venir' : 'non noté',
                entry?.medication ? 'traitement pris' : null,
                top ? `pollens : ${pollenLevels[top.level].label.toLowerCase()} (${top.taxon.label.toLowerCase()})` : null,
              ]
                .filter(Boolean)
                .join(' — ');
              return (
                <td key={day}>
                  <button
                    type="button"
                    onClick={() => onSelect(day)}
                    disabled={future}
                    aria-label={label}
                    title={label}
                    className={cn(
                      'relative flex h-14 w-full flex-col items-center justify-between rounded-lg border p-1 text-ink transition-colors focus-visible:outline-2 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-40 sm:h-16',
                      entry ? cn(severityCellClass[entry.severity], 'border-transparent') : 'border-line hover:bg-surface-2',
                      day === today && 'ring-2 ring-accent',
                    )}
                  >
                    <span className="self-start text-xs font-medium tabular">{Number(day.slice(8))}</span>
                    {entry && <span className="text-sm leading-none font-semibold tabular">{entry.severity}</span>}
                    <span className="flex h-3 items-center gap-1">
                      {top && <span className={cn('size-2 rounded-full', pollenDotClass[top.level])} aria-hidden />}
                      {entry?.medication && <Pill className="size-3" aria-hidden />}
                    </span>
                  </button>
                </td>
              );
            })}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** Légende des couleurs du calendrier. */
export function CalendarLegend() {
  return (
    <div className="flex flex-col gap-2 text-xs text-ink-2">
      <ul className="flex flex-wrap gap-x-3 gap-y-1" aria-label="Ressenti">
        {severities.map((s, i) => (
          <li key={s.label} className="inline-flex items-center gap-1.5">
            <span className={cn('inline-grid size-4 place-items-center rounded text-[10px] font-semibold', severityCellClass[i])} aria-hidden>
              {i}
            </span>
            {s.label}
          </li>
        ))}
      </ul>
      <ul className="flex flex-wrap gap-x-3 gap-y-1" aria-label="Pic de pollens">
        {pollenLevels.map((l, i) => (
          <li key={l.label} className="inline-flex items-center gap-1.5">
            <span className={cn('size-2 rounded-full', pollenDotClass[i as keyof typeof pollenDotClass])} aria-hidden />
            Pollens {l.label.toLowerCase()}
          </li>
        ))}
        <li className="inline-flex items-center gap-1.5">
          <Pill className="size-3" aria-hidden /> Traitement pris
        </li>
      </ul>
    </div>
  );
}
