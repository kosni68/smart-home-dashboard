import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';
import { useValueChange } from '@/lib/motion';

/**
 * Valeur reçue en direct : à chaque nouvelle valeur, le texte arrive en glissant,
 * par le bas si elle monte, par le haut si elle baisse (rien au premier affichage).
 * Le texte affiché est toujours la valeur finale : seule l'entrée est animée.
 */
export function LiveValue({ value, children, className }: { value: number | null | undefined; children: ReactNode; className?: string }) {
  const { key, direction } = useValueChange(value);
  return (
    <span key={key} className={cn('inline-block', key > 0 && (direction === 'up' ? 'live-roll-up' : 'live-roll-down'), className)}>
      {children}
    </span>
  );
}

/**
 * Bref éclairage d'une carte à l'arrivée d'une nouvelle valeur. Le parent doit être
 * positionné (relative) ; l'éclairage ne capte pas les clics.
 */
export function LiveFlash({ value }: { value: number | null | undefined }) {
  const { key } = useValueChange(value);
  if (key === 0) return null;
  return <span key={key} aria-hidden className="live-flash pointer-events-none absolute inset-0 rounded-[inherit]" />;
}
