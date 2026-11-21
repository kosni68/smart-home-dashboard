import { useId } from 'react';
import { cn } from '@/lib/cn';
import type { SparkPoint } from './sparklines';

const W = 100;
const H = 32;
/** Marge verticale (en unités du dessin) pour que le trait ne touche pas les bords. */
const PAD = 3;

export interface SparkGeometry {
  line: string;
  area: string;
  band: { y: number; h: number } | null;
  last: { x: number; y: number };
}

/**
 * Tracé d'une mini-courbe dans un repère de 100 × 32 : la valeur la plus basse en bas,
 * la plus haute en haut ; la plage de confort est ajoutée à l'échelle quand elle est
 * proche des valeurs (sinon elle écraserait la courbe).
 */
export function sparkGeometry(points: SparkPoint[], band?: { min: number; max: number }): SparkGeometry | null {
  if (points.length < 2) return null;
  const t0 = points[0]!.t;
  const t1 = points[points.length - 1]!.t;
  let lo = Math.min(...points.map((p) => p.v));
  let hi = Math.max(...points.map((p) => p.v));
  const reach = Math.max(1, hi - lo);
  const showBand = band !== undefined && band.min <= hi + reach && band.max >= lo - reach;
  if (showBand) {
    lo = Math.min(lo, band.min);
    hi = Math.max(hi, band.max);
  }
  if (hi - lo < 0.5) {
    const mid = (hi + lo) / 2;
    lo = mid - 0.25;
    hi = mid + 0.25;
  }
  const x = (t: number) => (t1 === t0 ? W : ((t - t0) / (t1 - t0)) * W);
  const y = (v: number) => PAD + (1 - (v - lo) / (hi - lo)) * (H - 2 * PAD);
  const coords = points.map((p) => `${x(p.t).toFixed(2)},${y(p.v).toFixed(2)}`);
  const line = `M${coords.join('L')}`;
  const area = `${line}L${W},${H}L0,${H}Z`;
  const last = points[points.length - 1]!;
  return {
    line,
    area,
    band: showBand ? { y: y(band.max), h: Math.max(0, y(band.min) - y(band.max)) } : null,
    last: { x: x(last.t), y: y(last.v) },
  };
}

/**
 * Mini-courbe des dernières heures, plage de confort en fond et point pulsé sur la
 * dernière valeur. Décorative pour les lecteurs d'écran au-delà de son résumé (`label`).
 */
export function Sparkline({ points, band, label, className }: { points: SparkPoint[]; band?: { min: number; max: number }; label: string; className?: string }) {
  const gradient = useId();
  const g = sparkGeometry(points, band);
  if (!g) return null;
  return (
    <div role="img" aria-label={label} title={label} className={cn('spark relative h-9 w-full text-accent', className)}>
      <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="spark-reveal absolute inset-0 size-full overflow-visible" aria-hidden>
        <defs>
          <linearGradient id={gradient} x1="0" x2="0" y1="0" y2="1">
            <stop offset="0%" stopColor="currentColor" stopOpacity="0.28" />
            <stop offset="100%" stopColor="currentColor" stopOpacity="0" />
          </linearGradient>
        </defs>
        {g.band && <rect x="0" y={g.band.y} width={W} height={g.band.h} fill="var(--good)" fillOpacity="0.1" />}
        <path d={g.area} fill={`url(#${gradient})`} stroke="none" />
        <path d={g.line} fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinejoin="round" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
      </svg>
      <span
        aria-hidden
        className="spark-dot absolute size-2 -translate-x-1/2 -translate-y-1/2 rounded-full bg-accent"
        style={{ left: `${g.last.x}%`, top: `${(g.last.y / H) * 100}%` }}
      />
    </div>
  );
}
