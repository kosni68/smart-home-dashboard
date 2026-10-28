import { useSyncExternalStore } from 'react';

export interface ChartTheme {
  series: string[];
  grid: string;
  axis: string;
  ink: string;
  ink2: string;
  surface: string;
  good: string;
}

const FALLBACK: ChartTheme = {
  series: ['#2a78d6', '#eb6834', '#1baf7a', '#eda100', '#e87ba4', '#008300', '#6250d6', '#e34948'],
  grid: '#e1e0d9',
  axis: '#898781',
  ink: '#0b0b0b',
  ink2: '#52514e',
  surface: '#fcfcfb',
  good: '#0ca30c',
};

function readChartTheme(): ChartTheme {
  if (typeof getComputedStyle !== 'function') return FALLBACK;
  const style = getComputedStyle(document.documentElement);
  const read = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  return {
    series: FALLBACK.series.map((c, i) => read(`--series-${i + 1}`, c)),
    grid: read('--grid', FALLBACK.grid),
    axis: read('--axis', FALLBACK.axis),
    ink: read('--ink', FALLBACK.ink),
    ink2: read('--ink-2', FALLBACK.ink2),
    surface: read('--surface', FALLBACK.surface),
    good: read('--good', FALLBACK.good),
  };
}

// Les attributs de <html> sont posés par un effet du fournisseur de thème, après
// le rendu des graphiques : on les observe pour relire les variables une fois appliquées.
function subscribe(onChange: () => void): () => void {
  const observer = new MutationObserver(onChange);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-style'] });
  return () => observer.disconnect();
}

let cached: { key: string; theme: ChartTheme } | null = null;

function snapshot(): ChartTheme {
  const { theme, style } = document.documentElement.dataset;
  const key = `${theme}/${style}`;
  if (cached?.key !== key) cached = { key, theme: readChartTheme() };
  return cached.theme;
}

/** Couleurs des graphiques lues depuis les jetons CSS du thème et du style actifs. */
export function useChartTheme(): ChartTheme {
  return useSyncExternalStore(subscribe, snapshot, () => FALLBACK);
}

/** Couleur stable d'une entité : son rang dans la liste complète, jamais dans la liste filtrée. */
export function colorForIndex(theme: ChartTheme, index: number): string {
  return theme.series[index % theme.series.length] ?? FALLBACK.series[0]!;
}
