import { describe, expect, it } from 'vitest';
import { themeCategories, themeStyles } from '@/hooks/useTheme';

// Lecture directe des sources (chemins relatifs à frontend/, d'où Vitest est lancé) :
// avec `css: false`, Vitest vide les imports CSS, même en `?raw`.
// Spécificateur en variable : les tests n'ont pas les types Node.
const fsModule = 'node:fs';
const { readFileSync } = (await import(/* @vite-ignore */ fsModule)) as { readFileSync: (path: string, encoding: 'utf8') => string };
const css = readFileSync('src/styles/index.css', 'utf8');
const themeInit = readFileSync('public/theme-init.js', 'utf8');

// Blocs de variables de premier niveau : « :root, [data-style='classic'] »,
// « [data-theme='dark'] », « [data-style='…'] » et « [data-style='…'][data-theme='dark'] ».
const blocks = new Map<string, Record<string, string>>();
const uncommented = css.replace(/\/\*[\s\S]*?\*\//g, '');
for (const [, selector, body] of uncommented.matchAll(/^([^\s@{}][^{}]*?)\s*\{([^{}]*)\}/gm)) {
  const vars: Record<string, string> = {};
  for (const decl of body!.split(';')) {
    const m = decl.match(/^\s*(--[\w-]+)\s*:\s*([\s\S]+?)\s*$/);
    if (m) vars[m[1]!] = m[2]!;
  }
  if (Object.keys(vars).length > 0) blocks.set(selector!.replace(/\s+/g, ' '), vars);
}

/** Variables résolues comme le ferait la cascade pour <html data-style data-theme>. */
function resolve(style: string, scheme: 'light' | 'dark'): Record<string, string> {
  const layers = [":root, [data-style='classic']"];
  if (scheme === 'dark') layers.push("[data-theme='dark']");
  layers.push(`[data-style='${style}']`);
  if (scheme === 'dark') layers.push(`[data-style='${style}'][data-theme='dark']`);
  return Object.assign({}, ...layers.map((s) => blocks.get(s) ?? {}));
}

type Rgba = [number, number, number, number];

function parseColor(value: string): Rgba {
  const hex = value.match(/^#([0-9a-f]{3}|[0-9a-f]{6})$/i)?.[1];
  if (hex) {
    const full = hex.length === 3 ? [...hex].map((c) => c + c).join('') : hex;
    return [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16)).concat(1) as Rgba;
  }
  const rgba = value.match(/^rgba?\(([^)]+)\)$/)?.[1];
  if (rgba) {
    const [r, g, b, a = 1] = rgba.split(',').map(Number);
    return [r!, g!, b!, a];
  }
  throw new Error(`couleur non prise en charge : ${value}`);
}

/** Couleur translucide posée sur un fond opaque. */
function over([r, g, b, a]: Rgba, [br, bg, bb]: Rgba): Rgba {
  return [r * a + br * (1 - a), g * a + bg * (1 - a), b * a + bb * (1 - a), 1];
}

function luminance([r, g, b]: Rgba): number {
  const lin = (c: number) => ((c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

function contrast(a: Rgba, b: Rgba): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi! + 0.05) / (lo! + 0.05);
}

describe('styles d’affichage (feuille de style)', () => {
  it('déclare un bloc CSS pour chaque style proposé', () => {
    for (const { id } of themeStyles) {
      const selector = id === 'classic' ? ":root, [data-style='classic']" : `[data-style='${id}']`;
      expect(blocks.has(selector), id).toBe(true);
    }
  });

  it('range chaque style dans une catégorie, sans catégorie vide ni style en double', () => {
    expect(new Set(themeStyles.map((s) => s.id)).size).toBe(themeStyles.length);
    const categories = themeCategories.map((c) => c.id);
    for (const s of themeStyles) expect(categories, s.id).toContain(s.category);
    for (const c of categories) expect(themeStyles.some((s) => s.category === c), c).toBe(true);
  });

  it('applique le sombre avant le premier rendu pour les styles toujours sombres', () => {
    const darkOnly = JSON.parse(themeInit.match(/darkOnly = (\[[^\]]*\])/)![1]!.replace(/'/g, '"')) as string[];
    expect(darkOnly.sort()).toEqual(
      themeStyles
        .filter((s) => s.scheme === 'dark')
        .map((s) => s.id)
        .sort(),
    );
  });

  // Le Classique reprend la palette validée des graphiques : seuls les autres styles
  // s'engagent sur 4,5:1 (voir le commentaire qui les précède dans index.css).
  const cases = themeStyles
    .filter((s) => s.id !== 'classic')
    .flatMap((s) => (s.scheme ? [s.scheme] : (['light', 'dark'] as const)).map((scheme) => [s.id, scheme] as const));

  it.each(cases)('%s (%s) : textes, liens et boutons lisibles (4,5:1)', (style, scheme) => {
    const v = resolve(style, scheme);
    const page = parseColor(v['--page']!);
    const surface = over(parseColor(v['--surface']!), page);
    const accent = over(parseColor(v['--accent']!), surface);
    for (const token of ['--ink', '--ink-2', '--muted', '--accent']) {
      expect(contrast(over(parseColor(v[token]!), surface), surface), `${token} sur --surface`).toBeGreaterThanOrEqual(4.5);
    }
    // Titre et sous-titre de chaque page sont posés sur le fond de page, hors des cartes.
    for (const token of ['--ink', '--ink-2', '--muted']) {
      expect(contrast(over(parseColor(v[token]!), page), page), `${token} sur --page`).toBeGreaterThanOrEqual(4.5);
    }
    expect(contrast(parseColor(v['--on-accent']!), accent), '--on-accent sur --accent').toBeGreaterThanOrEqual(4.5);
    const soft = over(parseColor(v['--accent-soft']!), surface);
    expect(contrast(parseColor(v['--accent-ink']!), soft), '--accent-ink sur --accent-soft').toBeGreaterThanOrEqual(4.5);
  });
});
