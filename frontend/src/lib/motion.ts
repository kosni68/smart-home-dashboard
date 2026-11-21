import { useEffect, useState, useSyncExternalStore } from 'react';

/**
 * Animations de l'interface, selon le choix de l'appareil (attribut data-motion de
 * <html>, posé par useTheme et theme-init.js) : « system » suit prefers-reduced-motion
 * (sous Windows, « Afficher les animations dans Windows »), « full » anime toujours,
 * « reduced » coupe tout. Les animations CSS suivent les mêmes règles (styles/index.css).
 */

const QUERY = '(prefers-reduced-motion: reduce)';

function systemReduced(): boolean {
  return typeof window !== 'undefined' && typeof window.matchMedia === 'function' && window.matchMedia(QUERY).matches;
}

/** Mouvements à éviter maintenant (système ou réglage de l'appareil). */
export function motionReduced(): boolean {
  const choice = typeof document !== 'undefined' ? document.documentElement.dataset.motion : undefined;
  if (choice === 'reduced') return true;
  if (choice === 'full') return false;
  return systemReduced();
}

const listeners = new Set<() => void>();

/** À appeler après un changement de l'attribut data-motion. */
export function notifyMotionChange(): void {
  for (const l of listeners) l();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  const mq = typeof window !== 'undefined' && typeof window.matchMedia === 'function' ? window.matchMedia(QUERY) : null;
  mq?.addEventListener?.('change', listener);
  return () => {
    listeners.delete(listener);
    mq?.removeEventListener?.('change', listener);
  };
}

export function useReducedMotion(): boolean {
  return useSyncExternalStore(subscribe, motionReduced, () => false);
}

/** Le système demande moins d'animations (indépendamment du choix de l'appareil). */
export function useSystemReducedMotion(): boolean {
  return useSyncExternalStore(subscribe, systemReduced, () => false);
}

/**
 * Applique un changement d'affichage par un fondu enchaîné (API View Transitions),
 * à défaut ou si les mouvements sont réduits, immédiatement.
 */
export function withViewTransition(update: () => void, className?: string): void {
  const start = (document as Document & { startViewTransition?: (cb: () => void) => { finished: Promise<void> } }).startViewTransition;
  if (!start || motionReduced()) {
    update();
    return;
  }
  const root = document.documentElement;
  if (className) root.classList.add(className);
  try {
    const transition = start.call(document, update);
    void transition.finished.finally(() => className && root.classList.remove(className));
  } catch {
    if (className) root.classList.remove(className);
    update();
  }
}

/**
 * Suivi d'une valeur affichée en direct : `key` change à chaque nouvelle valeur
 * (pas au premier affichage), `direction` indique le sens de la variation.
 * Sert à rejouer une animation CSS par un élément remonté (clé React).
 */
export function useValueChange(value: number | null | undefined): { key: number; direction: 'up' | 'down' | null } {
  const [state, setState] = useState<{ value: number | null | undefined; key: number; direction: 'up' | 'down' | null }>({ value, key: 0, direction: null });
  // Calculé pendant le rendu (et non dans un effet) : la nouvelle valeur s'affiche
  // directement dans l'élément remonté, sans rendu intermédiaire sous l'ancienne clé.
  if (value !== state.value) {
    const before = state.value;
    const changed = before !== undefined && before !== null && value !== undefined && value !== null;
    const next = { value, key: changed ? state.key + 1 : state.key, direction: changed ? (value > before ? 'up' : 'down') : state.direction } as const;
    setState(next);
    return { key: next.key, direction: next.direction };
  }
  return { key: state.key, direction: state.direction };
}

/**
 * Premier tracé d'un graphique : vrai pendant l'animation d'apparition, une fois
 * les données arrivées, puis faux (les zooms et rechargements ne rejouent rien).
 */
export function useFirstReveal(ready: boolean, durationMs = 1400): boolean {
  const [reveal, setReveal] = useState(() => !motionReduced());
  useEffect(() => {
    if (!ready || !reveal) return;
    const id = window.setTimeout(() => setReveal(false), durationMs);
    return () => window.clearTimeout(id);
  }, [ready, reveal, durationMs]);
  return reveal && ready;
}
