import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import { coversExtent, fitWindow, panWindow, zoomWindow, type TimeWindow } from './timeAxis';

interface ZoomGestureOptions {
  /** Fenêtre affichée (l'étendue complète sans zoom). */
  view: TimeWindow;
  extent: TimeWindow;
  /** Marges de la zone de tracé dans le conteneur : axe vertical à gauche, marge à droite. */
  inset: { left: number; right: number };
  /** `null` : retour à la vue complète. */
  onChange: (view: TimeWindow | null) => void;
}

type Gesture =
  | { kind: 'select'; from: number; x: number }
  | { kind: 'pan'; x: number; view: TimeWindow }
  | { kind: 'pinch'; distance: number; anchor: number; view: TimeWindow };

/** Seuil (px) sous lequel un appui-glisser reste un simple clic. */
const DRAG_THRESHOLD = 6;

function plotWidth(el: HTMLElement, inset: ZoomGestureOptions['inset']): number {
  return Math.max(1, el.getBoundingClientRect().width - inset.left - inset.right);
}

function timeAt(el: HTMLElement, { view, inset }: ZoomGestureOptions, clientX: number): number {
  const rect = el.getBoundingClientRect();
  const width = rect.width - inset.left - inset.right;
  const ratio = width > 0 ? Math.min(1, Math.max(0, (clientX - rect.left - inset.left) / width)) : 0.5;
  return view[0] + ratio * (view[1] - view[0]);
}

/**
 * Zoom et déplacement sur la zone de tracé. Souris : glisser sélectionne une période à
 * agrandir, Maj + glisser déplace, Ctrl + molette (ou pincement du pavé tactile) zoome,
 * double-clic revient à la vue complète. Tactile : un doigt déplace, deux doigts zooment ;
 * le défilement vertical de la page reste libre (`touch-action: pan-y`). Clavier : + et −,
 * flèches gauche et droite, Échap.
 */
export function useZoomGestures(options: ZoomGestureOptions) {
  const [el, setEl] = useState<HTMLDivElement | null>(null);
  const latest = useRef(options);
  const gesture = useRef<Gesture | null>(null);
  const pointers = useRef(new Map<number, number>());
  const [selection, setSelection] = useState<TimeWindow | null>(null);
  const [panning, setPanning] = useState(false);

  useEffect(() => {
    latest.current = options;
  });

  const apply = (view: TimeWindow) => latest.current.onChange(coversExtent(view, latest.current.extent) ? null : view);

  // Écouteur natif : React enregistre `wheel` en passif, ce qui interdit preventDefault.
  useEffect(() => {
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      const opts = latest.current;
      const { view, extent } = opts;
      const commit = (next: TimeWindow) => opts.onChange(coversExtent(next, extent) ? null : next);
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault();
        commit(zoomWindow(view, Math.exp(e.deltaY * 0.002), timeAt(el, opts, e.clientX), extent));
      } else if (Math.abs(e.deltaX) > Math.abs(e.deltaY) && !coversExtent(view, extent)) {
        // Balayage horizontal du pavé tactile : déplacement. La molette seule fait défiler la page.
        e.preventDefault();
        commit(panWindow(view, (e.deltaX / plotWidth(el, opts.inset)) * (view[1] - view[0]), extent));
      }
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [el]);

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (!el || (e.pointerType === 'mouse' && e.button !== 0)) return;
    el.setPointerCapture(e.pointerId);
    pointers.current.set(e.pointerId, e.clientX);
    const opts = latest.current;
    if (pointers.current.size === 2) {
      const [x1, x2] = [...pointers.current.values()] as [number, number];
      gesture.current = { kind: 'pinch', distance: Math.abs(x1 - x2), anchor: timeAt(el, opts, (x1 + x2) / 2), view: opts.view };
      setSelection(null);
    } else if (e.pointerType === 'touch' || e.shiftKey) {
      gesture.current = { kind: 'pan', x: e.clientX, view: opts.view };
      setPanning(true);
    } else {
      const from = timeAt(el, opts, e.clientX);
      gesture.current = { kind: 'select', from, x: e.clientX };
      setSelection([from, from]);
    }
  };

  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const g = gesture.current;
    if (!el || !g || !pointers.current.has(e.pointerId)) return;
    pointers.current.set(e.pointerId, e.clientX);
    const opts = latest.current;
    if (g.kind === 'select') {
      setSelection([g.from, timeAt(el, opts, e.clientX)]);
    } else if (g.kind === 'pan') {
      apply(panWindow(g.view, ((g.x - e.clientX) / plotWidth(el, opts.inset)) * (g.view[1] - g.view[0]), opts.extent));
    } else if (pointers.current.size === 2) {
      const [x1, x2] = [...pointers.current.values()] as [number, number];
      const distance = Math.abs(x1 - x2);
      if (g.distance > 20 && distance > 0) apply(zoomWindow(g.view, g.distance / distance, g.anchor, opts.extent));
    }
  };

  const onPointerEnd = (e: PointerEvent<HTMLDivElement>) => {
    pointers.current.delete(e.pointerId);
    const g = gesture.current;
    if (el && g?.kind === 'select' && e.type === 'pointerup' && Math.abs(e.clientX - g.x) > DRAG_THRESHOLD) {
      apply(fitWindow(g.from, timeAt(el, latest.current, e.clientX), latest.current.extent));
    }
    // Après un pincement, le doigt restant n'enchaîne pas sur un déplacement.
    gesture.current = null;
    setSelection(null);
    setPanning(false);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const { view, extent, onChange } = latest.current;
    const span = view[1] - view[0];
    const middle = (view[0] + view[1]) / 2;
    if (e.key === '+' || e.key === '=') apply(zoomWindow(view, 0.5, middle, extent));
    else if (e.key === '-' || e.key === '_') apply(zoomWindow(view, 2, middle, extent));
    else if (e.key === 'ArrowLeft') apply(panWindow(view, -span / 4, extent));
    else if (e.key === 'ArrowRight') apply(panWindow(view, span / 4, extent));
    else if (e.key === 'Escape' || e.key === '0') onChange(null);
    else return;
    e.preventDefault();
  };

  return {
    ref: setEl,
    selection,
    /** Un geste est en cours : l'infobulle s'efface pour ne pas gêner. */
    active: selection !== null || panning,
    panning,
    handlers: {
      onPointerDown,
      onPointerMove,
      onPointerUp: onPointerEnd,
      onPointerCancel: onPointerEnd,
      onDoubleClick: () => latest.current.onChange(null),
      onKeyDown,
    },
  };
}

/** Valeur stabilisée : ne change qu'après `delay` ms sans nouvelle modification. */
export function useDebouncedValue<T>(value: T, delay: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return debounced;
}
