/** Disposition de la vue d'ensemble, propre à chaque appareil : ordre, largeur et visibilité des blocs. */

export const widgetTitles = {
  'stat-outdoor': 'Indicateur extérieur',
  'stat-weather': 'Indicateur météo',
  'stat-sensors': 'Indicateur capteurs',
  'stat-alerts': 'Indicateur alertes',
  temperatures: 'Températures des pièces',
  plan: 'Plan de la maison',
  ventilation: 'Aération',
  comfort: 'Nuit et humidité',
  cameras: 'Caméras',
  alerts: 'Alertes actives',
  system: 'Système',
  weather: 'Météo actuelle',
  pollen: 'Pollens',
  energy: 'Énergie',
  shutters: 'Volets roulants',
  switches: 'Prises et interrupteurs',
  gates: 'Garage et portail',
  events: 'Derniers événements',
} as const;

export type WidgetId = keyof typeof widgetTitles;

/**
 * Largeurs proposées, de la plus étroite à la plus large (sur grand écran ; tout passe en pleine largeur sur mobile).
 * Un sixième n'est appliqué qu'à partir de 2xl et vaut un quart en dessous.
 */
export const widgetSizes = [
  { id: 'sixth', label: '1/6', name: 'un sixième' },
  { id: 'quarter', label: '1/4', name: 'un quart' },
  { id: 'third', label: '1/3', name: 'un tiers' },
  { id: 'half', label: '1/2', name: 'la moitié' },
  { id: 'two-thirds', label: '2/3', name: 'deux tiers' },
  { id: 'full', label: '1/1', name: 'toute la largeur' },
] as const;

export type WidgetSize = (typeof widgetSizes)[number]['id'];

export interface WidgetLayout {
  id: WidgetId;
  size: WidgetSize;
  hidden: boolean;
}

/** Blocs dans l'ordre d'affichage, masqués compris (ils retrouvent leur place quand on les réaffiche). */
export type OverviewLayout = WidgetLayout[];

export const defaultOverviewLayout: OverviewLayout = [
  { id: 'stat-outdoor', size: 'quarter', hidden: false },
  { id: 'stat-weather', size: 'quarter', hidden: false },
  { id: 'stat-sensors', size: 'quarter', hidden: false },
  { id: 'stat-alerts', size: 'quarter', hidden: false },
  { id: 'temperatures', size: 'full', hidden: false },
  { id: 'plan', size: 'full', hidden: false },
  { id: 'ventilation', size: 'full', hidden: false },
  { id: 'comfort', size: 'full', hidden: false },
  { id: 'cameras', size: 'two-thirds', hidden: false },
  { id: 'alerts', size: 'third', hidden: false },
  { id: 'system', size: 'third', hidden: false },
  { id: 'weather', size: 'third', hidden: false },
  { id: 'pollen', size: 'third', hidden: false },
  { id: 'energy', size: 'third', hidden: false },
  { id: 'shutters', size: 'third', hidden: false },
  { id: 'switches', size: 'third', hidden: false },
  { id: 'gates', size: 'third', hidden: false },
  { id: 'events', size: 'full', hidden: false },
];

const STORAGE_KEY = 'shd-overview-layout';
const VERSION = 1;

function isWidgetId(v: unknown): v is WidgetId {
  return typeof v === 'string' && Object.hasOwn(widgetTitles, v);
}

function isWidgetSize(v: unknown): v is WidgetSize {
  return widgetSizes.some((s) => s.id === v);
}

/**
 * Valide une disposition enregistrée : entrées inconnues ou en double ignorées,
 * valeurs invalides remplacées par celles par défaut, et blocs absents (ajoutés
 * par une version plus récente) insérés après leur prédécesseur par défaut.
 */
export function normalizeLayout(raw: unknown): OverviewLayout {
  const items = Array.isArray(raw) ? raw : [];
  const defaults = new Map(defaultOverviewLayout.map((w) => [w.id, w]));
  const result: OverviewLayout = [];
  for (const item of items) {
    if (typeof item !== 'object' || item === null) continue;
    const { id, size, hidden } = item as Record<string, unknown>;
    if (!isWidgetId(id) || result.some((w) => w.id === id)) continue;
    const fallback = defaults.get(id)!;
    result.push({ id, size: isWidgetSize(size) ? size : fallback.size, hidden: typeof hidden === 'boolean' ? hidden : fallback.hidden });
  }
  defaultOverviewLayout.forEach((w, i) => {
    if (result.some((r) => r.id === w.id)) return;
    const previous = defaultOverviewLayout[i - 1];
    const at = previous ? result.findIndex((r) => r.id === previous.id) + 1 : 0;
    result.splice(at, 0, { ...w });
  });
  return result;
}

export function loadOverviewLayout(): OverviewLayout {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return defaultOverviewLayout;
    const parsed = JSON.parse(raw) as { version?: unknown; widgets?: unknown };
    return parsed.version === VERSION ? normalizeLayout(parsed.widgets) : defaultOverviewLayout;
  } catch {
    return defaultOverviewLayout;
  }
}

export function saveOverviewLayout(layout: OverviewLayout): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ version: VERSION, widgets: layout }));
  } catch {
    // stockage indisponible : disposition conservée le temps de la session
  }
}

/** Place `id` à la position de `target` (après lui si on le déplace vers la fin, avant sinon). */
export function moveWidget(layout: OverviewLayout, id: WidgetId, target: WidgetId): OverviewLayout {
  const from = layout.findIndex((w) => w.id === id);
  const to = layout.findIndex((w) => w.id === target);
  if (from < 0 || to < 0 || from === to) return layout;
  const next = [...layout];
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved!);
  return next;
}

export function updateWidget(layout: OverviewLayout, id: WidgetId, patch: Partial<Omit<WidgetLayout, 'id'>>): OverviewLayout {
  return layout.map((w) => (w.id === id ? { ...w, ...patch } : w));
}

/** Largeur voisine (`step` : -1 plus étroit, +1 plus large), bornée aux extrêmes. */
export function stepSize(size: WidgetSize, step: -1 | 1): WidgetSize {
  const i = widgetSizes.findIndex((s) => s.id === size);
  return widgetSizes[Math.min(widgetSizes.length - 1, Math.max(0, i + step))]!.id;
}

export function sizeInfo(size: WidgetSize) {
  return widgetSizes.find((s) => s.id === size)!;
}
