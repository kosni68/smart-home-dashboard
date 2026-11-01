import { readPref, writePref, type DevicePrefKey } from '@/features/personalization/devicePrefs';

/**
 * Dispositions en blocs (vue d'ensemble, mode kiosque), propres à chaque appareil :
 * ordre, largeur, hauteur et visibilité des blocs.
 */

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
  babyphone: 'Babyphone',
  system: 'Système',
  weather: 'Météo actuelle',
  pollen: 'Pollens',
  energy: 'Énergie',
  shutters: 'Volets roulants',
  switches: 'Prises et interrupteurs',
  gates: 'Garage et portail',
  events: 'Derniers événements',
  // Blocs propres au mode kiosque.
  'kiosk-rooms': 'Températures en grand',
  'house-mode': 'Mode de la maison',
  'kiosk-camera': 'Caméra en direct',
} as const;

export type WidgetId = keyof typeof widgetTitles;

export type KioskWidgetId = 'kiosk-rooms' | 'house-mode' | 'kiosk-camera';

/**
 * Largeurs proposées, de la plus étroite à la plus large (sur grand écran ; tout passe en pleine largeur sur mobile).
 * Un sixième et cinq sixièmes ne s'appliquent qu'à partir de 2xl ; en dessous, ils valent un quart et trois quarts.
 */
export const widgetSizes = [
  { id: 'sixth', label: '1/6', name: 'un sixième' },
  { id: 'quarter', label: '1/4', name: 'un quart' },
  { id: 'third', label: '1/3', name: 'un tiers' },
  { id: 'half', label: '1/2', name: 'la moitié' },
  { id: 'two-thirds', label: '2/3', name: 'deux tiers' },
  { id: 'three-quarters', label: '3/4', name: 'trois quarts' },
  { id: 'five-sixths', label: '5/6', name: 'cinq sixièmes' },
  { id: 'full', label: '1/1', name: 'toute la largeur' },
] as const;

export type WidgetSize = (typeof widgetSizes)[number]['id'];

/** Hauteur en lignes de la grille (sur grand écran) : un bloc haut laisse s'empiler les blocs voisins à côté de lui. */
export const widgetRows = [1, 2, 3, 4] as const;

export type WidgetRows = (typeof widgetRows)[number];

export interface WidgetLayout {
  id: WidgetId;
  size: WidgetSize;
  rows: WidgetRows;
  hidden: boolean;
}

/** Blocs dans l'ordre d'affichage, masqués compris (ils retrouvent leur place quand on les réaffiche). */
export type OverviewLayout = WidgetLayout[];

const block = (id: WidgetId, size: WidgetSize, { rows = 1, hidden = false }: { rows?: WidgetRows; hidden?: boolean } = {}): WidgetLayout => ({ id, size, rows, hidden });

export const defaultOverviewLayout: OverviewLayout = [
  block('stat-outdoor', 'quarter'),
  block('stat-weather', 'quarter'),
  block('stat-sensors', 'quarter'),
  block('stat-alerts', 'quarter'),
  block('temperatures', 'full'),
  block('plan', 'full'),
  block('ventilation', 'full'),
  block('comfort', 'full'),
  block('cameras', 'two-thirds'),
  block('alerts', 'third'),
  // Absent tant que le module babyphone est masqué.
  block('babyphone', 'third'),
  block('system', 'third'),
  block('weather', 'third'),
  block('pollen', 'third'),
  block('energy', 'third'),
  block('shutters', 'third'),
  block('switches', 'third'),
  block('gates', 'third'),
  block('events', 'full'),
];

/**
 * Kiosque : les blocs de la vue d'ensemble sont proposés masqués, à afficher depuis la
 * personnalisation, sauf le babyphone (absent tant que le module est masqué).
 */
export const defaultKioskLayout: OverviewLayout = [
  block('kiosk-rooms', 'two-thirds', { rows: 2 }),
  block('house-mode', 'third'),
  block('ventilation', 'third'),
  block('kiosk-camera', 'full'),
  ...defaultOverviewLayout.filter((w) => w.id !== 'ventilation').map((w) => ({ ...w, hidden: w.id !== 'babyphone' })),
];

const VERSION = 1;

function isWidgetSize(v: unknown): v is WidgetSize {
  return widgetSizes.some((s) => s.id === v);
}

function isWidgetRows(v: unknown): v is WidgetRows {
  return widgetRows.some((r) => r === v);
}

/**
 * Valide une disposition enregistrée par rapport aux blocs de `defaults` : entrées
 * inconnues ou en double ignorées, valeurs invalides ou absentes remplacées par celles
 * par défaut, et blocs absents (ajoutés par une version plus récente) insérés après
 * leur prédécesseur par défaut.
 */
export function normalizeLayout(raw: unknown, defaults: OverviewLayout = defaultOverviewLayout): OverviewLayout {
  const items = Array.isArray(raw) ? raw : [];
  const byId = new Map(defaults.map((w) => [w.id as string, w]));
  const result: OverviewLayout = [];
  for (const item of items) {
    if (typeof item !== 'object' || item === null) continue;
    const { id, size, rows, hidden } = item as Record<string, unknown>;
    const fallback = typeof id === 'string' ? byId.get(id) : undefined;
    if (!fallback || result.some((w) => w.id === fallback.id)) continue;
    result.push({
      id: fallback.id,
      size: isWidgetSize(size) ? size : fallback.size,
      rows: isWidgetRows(rows) ? rows : fallback.rows,
      hidden: typeof hidden === 'boolean' ? hidden : fallback.hidden,
    });
  }
  defaults.forEach((w, i) => {
    if (result.some((r) => r.id === w.id)) return;
    const previous = defaults[i - 1];
    const at = previous ? result.findIndex((r) => r.id === previous.id) + 1 : 0;
    result.splice(at, 0, { ...w });
  });
  return result;
}

function loadLayout(key: DevicePrefKey, defaults: OverviewLayout): OverviewLayout {
  try {
    const raw = readPref(key);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as { version?: unknown; widgets?: unknown };
    return parsed.version === VERSION ? normalizeLayout(parsed.widgets, defaults) : defaults;
  } catch {
    return defaults;
  }
}

function saveLayout(key: DevicePrefKey, layout: OverviewLayout): void {
  writePref(key, JSON.stringify({ version: VERSION, widgets: layout }));
}

const OVERVIEW_KEY = 'shd-overview-layout';
const KIOSK_KEY = 'shd-kiosk-layout';

export const loadOverviewLayout = () => loadLayout(OVERVIEW_KEY, defaultOverviewLayout);
export const saveOverviewLayout = (layout: OverviewLayout) => saveLayout(OVERVIEW_KEY, layout);
export const loadKioskLayout = () => loadLayout(KIOSK_KEY, defaultKioskLayout);
export const saveKioskLayout = (layout: OverviewLayout) => saveLayout(KIOSK_KEY, layout);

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

/** Hauteur voisine (`step` : -1 plus basse, +1 plus haute), bornée aux extrêmes. */
export function stepRows(rows: WidgetRows, step: -1 | 1): WidgetRows {
  const i = widgetRows.indexOf(rows);
  return widgetRows[Math.min(widgetRows.length - 1, Math.max(0, i + step))]!;
}

export function sizeInfo(size: WidgetSize) {
  return widgetSizes.find((s) => s.id === size)!;
}

/** Vrai si la disposition est celle par défaut. */
export function isDefaultLayout(layout: OverviewLayout, defaults: OverviewLayout): boolean {
  return JSON.stringify(layout) === JSON.stringify(defaults);
}
