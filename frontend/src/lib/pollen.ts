import type { Tone } from '@/components/ui/badge';
import { formatNumber } from '@/lib/format';
import type { AllergyEntry, PollenDay, PollenLevels, PollenTaxon, Symptom } from '@/types/api';

export interface TaxonInfo {
  id: PollenTaxon;
  label: string;
  /** Seuils (grains/m³) des niveaux faible, modéré, élevé et très élevé. */
  thresholds: [number, number, number, number];
}

/**
 * Taxons suivis (modèle européen CAMS) et seuils indicatifs : les graminées,
 * l'armoise et l'ambroisie, très allergisantes, gênent à des concentrations
 * plus faibles que les pollens d'arbres. La sensibilité varie d'une personne à l'autre.
 */
export const taxa: TaxonInfo[] = [
  { id: 'alder', label: 'Aulne', thresholds: [1, 10, 50, 150] },
  { id: 'birch', label: 'Bouleau', thresholds: [1, 10, 50, 150] },
  { id: 'grass', label: 'Graminées', thresholds: [1, 10, 30, 80] },
  { id: 'mugwort', label: 'Armoise', thresholds: [1, 5, 15, 50] },
  { id: 'olive', label: 'Olivier', thresholds: [1, 10, 50, 200] },
  { id: 'ragweed', label: 'Ambroisie', thresholds: [1, 5, 10, 30] },
];

export type PollenLevel = 0 | 1 | 2 | 3 | 4;

interface LevelInfo {
  label: string;
  tone: Tone;
}

/** Un libellé par niveau (indexé par {@link PollenLevel}). */
export const pollenLevels: readonly [LevelInfo, LevelInfo, LevelInfo, LevelInfo, LevelInfo] = [
  { label: 'Nul', tone: 'neutral' },
  { label: 'Faible', tone: 'good' },
  { label: 'Modéré', tone: 'warning' },
  { label: 'Élevé', tone: 'serious' },
  { label: 'Très élevé', tone: 'critical' },
];

/** Pastille de couleur d'un niveau (calendrier, légendes). */
export const pollenDotClass: Record<PollenLevel, string> = {
  0: 'bg-line-strong',
  1: 'bg-good',
  2: 'bg-warning',
  3: 'bg-serious',
  4: 'bg-critical',
};

export function levelOf(taxon: PollenTaxon, value: number | null | undefined): PollenLevel | null {
  if (value === null || value === undefined) return null;
  const info = taxa.find((t) => t.id === taxon);
  if (!info) return null;
  return info.thresholds.filter((min) => value >= min).length as PollenLevel;
}

/** Taxon au niveau le plus élevé (le premier en cas d'égalité) ; null sans aucune donnée. */
export function dominant(levels: PollenLevels | undefined): { taxon: TaxonInfo; level: PollenLevel; value: number } | null {
  if (!levels) return null;
  let best: { taxon: TaxonInfo; level: PollenLevel; value: number } | null = null;
  for (const taxon of taxa) {
    const value = levels[taxon.id];
    const level = levelOf(taxon.id, value);
    if (level === null || value === null) continue;
    if (!best || level > best.level) best = { taxon, level, value };
  }
  return best;
}

export function formatGrains(value: number | null | undefined): string {
  return value === null || value === undefined ? '—' : `${formatNumber(value, value < 10 ? 1 : 0)} grains/m³`;
}

export function hasPollenData(levels: PollenLevels | undefined): boolean {
  return !!levels && taxa.some((t) => levels[t.id] !== null && levels[t.id] !== undefined);
}

export const severities: LevelInfo[] = [
  { label: 'Aucune gêne', tone: 'good' },
  { label: 'Légère', tone: 'warning' },
  { label: 'Modérée', tone: 'serious' },
  { label: 'Forte', tone: 'critical' },
  { label: 'Très forte', tone: 'critical' },
];

/** Fond d'une journée du calendrier selon le ressenti noté. */
export const severityCellClass = ['bg-good-soft', 'bg-warning-soft', 'bg-serious-soft', 'bg-critical-soft', 'bg-critical text-white'];

export const symptomLabels: Record<Symptom, string> = {
  sneezing: 'Éternuements',
  runny_nose: 'Nez qui coule',
  blocked_nose: 'Nez bouché',
  itchy_eyes: 'Yeux qui piquent',
  itchy_throat: 'Gorge qui gratte',
  cough: 'Toux',
  breathing: 'Gêne respiratoire',
  skin: 'Démangeaisons cutanées',
  fatigue: 'Fatigue',
  headache: 'Maux de tête',
};

/** Date locale au format AAAA-MM-JJ. */
export function isoDay(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

export function addDays(day: string, n: number): string {
  const [y, m, d] = day.split('-').map(Number);
  return isoDay(new Date(y!, m! - 1, d! + n));
}

/** Semaines (lundi → dimanche) couvrant le mois ; null hors du mois. */
export function monthGrid(year: number, month: number): (string | null)[][] {
  const offset = (new Date(year, month, 1).getDay() + 6) % 7;
  const count = new Date(year, month + 1, 0).getDate();
  const cells: (string | null)[] = [
    ...Array<null>(offset).fill(null),
    ...Array.from({ length: count }, (_, i) => isoDay(new Date(year, month, i + 1))),
  ];
  while (cells.length % 7 !== 0) cells.push(null);
  const weeks: (string | null)[][] = [];
  for (let i = 0; i < cells.length; i += 7) weeks.push(cells.slice(i, i + 7));
  return weeks;
}

export function formatDay(day: string, options: Intl.DateTimeFormatOptions = { weekday: 'long', day: 'numeric', month: 'long' }): string {
  return new Date(`${day}T12:00:00`).toLocaleDateString('fr-FR', options);
}

export interface TaxonCorrelation {
  taxon: TaxonInfo;
  /** Jours notés où le taxon atteignait au moins le niveau modéré. */
  highDays: number;
  lowDays: number;
  highAvg: number;
  lowAvg: number;
}

const average = (values: number[]) => values.reduce((a, b) => a + b, 0) / values.length;

/**
 * Ressenti moyen les jours où chaque taxon atteint au moins le niveau modéré,
 * comparé aux autres jours notés ; seuls les taxons observés au moins
 * `minDays` jours de chaque côté sont retenus, du plus au moins marqué.
 */
export function correlate(entries: AllergyEntry[], pollen: PollenDay[], minDays = 3): TaxonCorrelation[] {
  const byDay = new Map(pollen.map((p) => [p.date, p.levels]));
  return taxa
    .map((taxon) => {
      const high: number[] = [];
      const low: number[] = [];
      for (const entry of entries) {
        const level = levelOf(taxon.id, byDay.get(entry.day)?.[taxon.id]);
        if (level === null) continue;
        (level >= 2 ? high : low).push(entry.severity);
      }
      return { taxon, highDays: high.length, lowDays: low.length, highAvg: high.length ? average(high) : 0, lowAvg: low.length ? average(low) : 0 };
    })
    .filter((c) => c.highDays >= minDays && c.lowDays >= minDays)
    .sort((a, b) => b.highAvg - b.lowAvg - (a.highAvg - a.lowAvg));
}
