import { useMemo } from 'react';
import { useTheme } from '@/hooks/useTheme';

export interface ChartTheme {
  series: string[];
  grid: string;
  axis: string;
  ink: string;
  ink2: string;
  surface: string;
}

const FALLBACK: ChartTheme = {
  series: ['#2a78d6', '#eb6834', '#1baf7a', '#eda100', '#e87ba4', '#008300', '#6250d6', '#e34948'],
  grid: '#e1e0d9',
  axis: '#898781',
  ink: '#0b0b0b',
  ink2: '#52514e',
  surface: '#fcfcfb',
};

/** Couleurs des graphiques lues depuis les jetons CSS du thème actif. */
export function useChartTheme(): ChartTheme {
  const { resolved } = useTheme();
  return useMemo(() => {
    if (typeof window === 'undefined' || typeof getComputedStyle !== 'function') return FALLBACK;
    const style = getComputedStyle(document.documentElement);
    const read = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
    return {
      series: FALLBACK.series.map((c, i) => read(`--series-${i + 1}`, c)),
      grid: read('--grid', FALLBACK.grid),
      axis: read('--axis', FALLBACK.axis),
      ink: read('--ink', FALLBACK.ink),
      ink2: read('--ink-2', FALLBACK.ink2),
      surface: read('--surface', FALLBACK.surface),
    };
    // Le thème résolu déclenche la relecture des variables CSS.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [resolved]);
}

/** Couleur stable d'une entité : son rang dans la liste complète, jamais dans la liste filtrée. */
export function colorForIndex(theme: ChartTheme, index: number): string {
  return theme.series[index % theme.series.length] ?? FALLBACK.series[0]!;
}
