import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';

export type GaugeTone = 'good' | 'warning' | 'critical' | 'accent' | 'muted';

const toneStroke: Record<GaugeTone, string> = {
  good: 'var(--good)',
  warning: 'var(--warning)',
  critical: 'var(--critical)',
  accent: 'var(--accent)',
  muted: 'var(--muted)',
};

/**
 * Jauge circulaire : l'arc se remplit jusqu'à la valeur (transition douce quand elle
 * change), le texte au centre reste la valeur lisible. `band` : plage de confort
 * repérée par un liseré sur le pourtour. `caption` : nom court de la mesure affiché
 * sous l'anneau (« Humidité »), sans quoi deux jauges en % se confondent.
 */
export function RingGauge({
  value,
  min = 0,
  max = 100,
  band,
  tone,
  label,
  caption,
  size = 'md',
  children,
}: {
  value: number;
  min?: number;
  max?: number;
  band?: { min: number; max: number };
  tone: GaugeTone;
  /** Libellé complet lu par les lecteurs d'écran (« Humidité 48 % »). */
  label: string;
  /** Nom visible sous l'anneau ; déjà compris dans `label` pour les lecteurs d'écran. */
  caption?: string;
  size?: 'sm' | 'md';
  children: ReactNode;
}) {
  const span = max - min || 1;
  const pct = (v: number) => Math.min(100, Math.max(0, ((v - min) / span) * 100));
  const fill = pct(value);
  const ring = (
    <span role="img" aria-label={label} title={label} className={cn('ring-gauge relative inline-grid shrink-0 place-items-center', size === 'md' ? 'size-12' : 'size-10')}>
      <svg viewBox="0 0 40 40" className="absolute inset-0 size-full -rotate-90" aria-hidden>
        <circle cx="20" cy="20" r="16" fill="none" stroke="var(--line)" strokeWidth="3.5" />
        {band && (
          <circle
            cx="20"
            cy="20"
            r="19"
            fill="none"
            stroke="var(--good)"
            strokeOpacity="0.55"
            strokeWidth="1.5"
            pathLength={100}
            strokeDasharray={`${pct(band.max) - pct(band.min)} 100`}
            strokeDashoffset={-pct(band.min)}
          />
        )}
        <circle
          className="ring-gauge-arc"
          cx="20"
          cy="20"
          r="16"
          fill="none"
          stroke={toneStroke[tone]}
          strokeWidth="3.5"
          strokeLinecap="round"
          pathLength={100}
          strokeDasharray="100 100"
          strokeDashoffset={100 - fill}
        />
      </svg>
      <span className={cn('relative font-semibold text-ink tabular', size === 'md' ? 'text-[0.7rem]' : 'text-[0.62rem]')}>{children}</span>
    </span>
  );
  if (!caption) return ring;
  return (
    <span className="inline-flex shrink-0 flex-col items-center gap-1">
      {ring}
      <span className={cn('leading-none whitespace-nowrap text-muted', size === 'md' ? 'text-[0.68rem]' : 'text-[0.62rem]')} aria-hidden>
        {caption}
      </span>
    </span>
  );
}
