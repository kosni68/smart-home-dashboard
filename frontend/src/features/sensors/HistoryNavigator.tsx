import { useMemo, useRef, type PointerEvent } from 'react';
import { coversExtent, MIN_SPAN, panWindow, type TimeWindow } from '../charts/timeAxis';

type Row = { ts: number } & Record<string, unknown>;

interface NavigatorProps {
  rows: Row[];
  series: { id: string; color: string }[];
  extent: TimeWindow;
  view: TimeWindow | null;
  onChange: (view: TimeWindow | null) => void;
  /** Aligne la barre sur la zone de tracé du graphique. */
  inset: { left: number; right: number };
}

type Drag = { mode: 'move' | 'start' | 'end'; x: number; view: TimeWindow };

/** Tracé simplifié de chaque série dans un repère 1000 × 100, coupé aux trous de mesure. */
function overviewPaths(rows: Row[], series: NavigatorProps['series'], extent: TimeWindow) {
  let lo = Infinity;
  let hi = -Infinity;
  for (const row of rows) {
    for (const s of series) {
      const v = row[s.id];
      if (typeof v === 'number') {
        lo = Math.min(lo, v);
        hi = Math.max(hi, v);
      }
    }
  }
  const span = extent[1] - extent[0] || 1;
  const range = hi - lo || 1;
  return series.map((s) => {
    let d = '';
    let pen = false;
    for (const row of rows) {
      const v = row[s.id];
      if (typeof v !== 'number') {
        pen = pen && v === undefined;
        continue;
      }
      const x = ((row.ts - extent[0]) / span) * 1000;
      const y = 90 - ((v - lo) / range) * 80;
      d += `${pen ? 'L' : 'M'}${x.toFixed(1)} ${y.toFixed(1)}`;
      pen = true;
    }
    return { id: s.id, color: s.color, d };
  });
}

/**
 * Barre de navigation : aperçu de toute la plage et fenêtre affichée, à déplacer
 * en la faisant glisser ou à redimensionner par ses poignées ; un appui hors de la
 * fenêtre la recentre à cet endroit.
 */
export function HistoryNavigator({ rows, series, extent, view, onChange, inset }: NavigatorProps) {
  const ref = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  const paths = useMemo(() => overviewPaths(rows, series, extent), [rows, series, extent]);
  const current = view ?? extent;
  const span = extent[1] - extent[0] || 1;
  const left = ((current[0] - extent[0]) / span) * 100;
  const width = ((current[1] - current[0]) / span) * 100;
  const apply = (w: TimeWindow) => onChange(coversExtent(w, extent) ? null : w);
  const msPerPixel = () => span / Math.max(1, ref.current?.getBoundingClientRect().width ?? 1);

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (!ref.current || (e.pointerType === 'mouse' && e.button !== 0)) return;
    const handle = (e.target as HTMLElement).closest<HTMLElement>('[data-handle]')?.dataset.handle as Drag['mode'] | undefined;
    let start = current;
    if (!handle) {
      const rect = ref.current.getBoundingClientRect();
      const t = extent[0] + ((e.clientX - rect.left) / Math.max(1, rect.width)) * span;
      start = panWindow(current, t - (current[0] + current[1]) / 2, extent);
      apply(start);
    }
    ref.current.setPointerCapture(e.pointerId);
    drag.current = { mode: handle ?? 'move', x: e.clientX, view: start };
  };

  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    const dt = (e.clientX - d.x) * msPerPixel();
    const [a, b] = d.view;
    if (d.mode === 'move') apply(panWindow(d.view, dt, extent));
    else if (d.mode === 'start') apply([Math.max(extent[0], Math.min(a + dt, b - MIN_SPAN)), b]);
    else apply([a, Math.min(extent[1], Math.max(b + dt, a + MIN_SPAN))]);
  };

  const onPointerEnd = () => {
    drag.current = null;
  };

  return (
    <div
      ref={ref}
      className="relative h-11 touch-pan-y select-none"
      style={{ marginLeft: inset.left, marginRight: inset.right }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      aria-hidden
    >
      <svg viewBox="0 0 1000 100" preserveAspectRatio="none" className="absolute inset-0 size-full rounded-md border border-line bg-surface-2/50">
        {paths.map((p) => (
          <path key={p.id} d={p.d} fill="none" stroke={p.color} strokeOpacity={0.75} strokeWidth={1.25} vectorEffect="non-scaling-stroke" />
        ))}
      </svg>
      <div className="absolute inset-y-0 left-0 rounded-l-md bg-page/75" style={{ width: `${left}%` }} />
      <div className="absolute inset-y-0 right-0 rounded-r-md bg-page/75" style={{ width: `${Math.max(0, 100 - left - width)}%` }} />
      <div
        data-handle="move"
        className="absolute inset-y-0 cursor-grab rounded-md border-2 border-accent/70 active:cursor-grabbing"
        style={{ left: `${left}%`, width: `${width}%` }}
      >
        {(['start', 'end'] as const).map((h) => (
          // Poignée de 24 px de large pour la cible tactile, centrée sur le bord.
          <span key={h} data-handle={h} className={`absolute inset-y-0 w-6 cursor-ew-resize ${h === 'start' ? '-left-3' : '-right-3'}`}>
            <span className="absolute top-1/2 left-1/2 h-5 w-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full border border-surface bg-accent" />
          </span>
        ))}
      </div>
    </div>
  );
}
