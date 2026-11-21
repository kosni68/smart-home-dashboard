import { useQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { api, keys } from '@/api/endpoints';
import type { HistoryResponse } from '@/types/api';

/** Point d'une mini-courbe : instant (ms) et valeur moyenne de l'intervalle. */
export interface SparkPoint {
  t: number;
  v: number;
}

/** L'API limite une requête d'historique à 20 séries. */
const MAX_SERIES = 20;
const REFRESH_MS = 5 * 60_000;

export function sparkPoints(history: HistoryResponse | undefined): Map<string, SparkPoint[]> {
  const out = new Map<string, SparkPoint[]>();
  for (const s of history?.series ?? []) {
    out.set(
      s.device_id,
      s.points.map((p) => ({ t: new Date(p.ts).getTime(), v: p.avg })).filter((p) => Number.isFinite(p.t) && Number.isFinite(p.v)),
    );
  }
  return out;
}

/**
 * Dernières 24 h d'une mesure pour plusieurs capteurs (mini-courbes des cartes).
 * Requête à part de l'historique détaillé : elle n'est pas relancée à chaque mesure
 * reçue en direct (la carte ajoute elle-même la dernière valeur), mais toutes les 5 min.
 */
export function useSparklines(kind: string, deviceIds: string[]): Map<string, SparkPoint[]> {
  const ids = [...new Set(deviceIds)].sort().slice(0, MAX_SERIES);
  const list = ids.join(',');
  const query = useQuery({
    queryKey: keys.sparklines(kind, list),
    queryFn: () => api.history(kind, '24h', ids),
    enabled: ids.length > 0,
    staleTime: REFRESH_MS,
    refetchInterval: REFRESH_MS,
  });
  return useMemo(() => sparkPoints(query.data), [query.data]);
}

/** Mini-courbe complétée par la valeur courante, si elle est plus récente que le dernier point. */
export function withLatest(points: SparkPoint[] | undefined, latest: { ts: string; value: number } | undefined): SparkPoint[] {
  const base = points ?? [];
  if (!latest) return base;
  const t = new Date(latest.ts).getTime();
  const last = base[base.length - 1];
  if (!Number.isFinite(t) || (last && t <= last.t)) return base;
  return [...base, { t, v: latest.value }];
}

export interface Trend {
  direction: 'up' | 'down' | 'flat';
  /** Variation sur la période (unité de la mesure). */
  delta: number;
  /** Durée réellement couverte (ms). */
  spanMs: number;
}

/**
 * Tendance : dernière valeur comparée à celle d'il y a environ une heure (au moins
 * 30 min d'écart, sinon pas de tendance). En dessous du seuil, la valeur est stable.
 */
export function trendOf(points: SparkPoint[], threshold: number, windowMs = 3600_000): Trend | null {
  const last = points[points.length - 1];
  if (!last) return null;
  let reference: SparkPoint | undefined;
  for (const p of points) {
    if (p.t <= last.t - windowMs) reference = p;
    else break;
  }
  reference ??= points[0];
  if (!reference || last.t - reference.t < windowMs / 2) return null;
  const delta = last.v - reference.v;
  return { direction: delta >= threshold ? 'up' : delta <= -threshold ? 'down' : 'flat', delta, spanMs: last.t - reference.t };
}
