import { AirVent, Ban, Bell, CircleCheck, CircleMinus, CircleX, Funnel, House, Maximize, Plus, Power, ScrollText, Split, Timer, Video, Zap, ZoomIn, ZoomOut, type LucideIcon } from 'lucide-react';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/cn';
import type { Action, AutomationDefinition, CameraView, Device, LocationTracker } from '@/types/api';
import { branchLabels, edgeTaken, layoutFlow, previewDims, samePoint, type Branch, type FlowLayout, type FlowNode, type InsertPoint, type NodeRunState, type RunTrace } from './flow';
import { actionLabels, describeAction, describeCondition, describeTrigger } from './scenario';

export type Tone = 'trigger' | 'logic' | 'device' | 'message' | 'camera' | 'wait';

export const toneClasses: Record<Tone, string> = {
  trigger: 'bg-warning-soft text-warning',
  logic: 'bg-accent-soft text-accent-ink',
  device: 'bg-good-soft text-good',
  message: 'bg-serious-soft text-serious',
  camera: 'bg-critical-soft text-critical',
  wait: 'bg-surface-2 text-ink-2',
};

/** Fond et couleur d'icône de l'aperçu SVG. */
const previewTones: Record<Tone, [string, string]> = {
  trigger: ['fill-warning-soft', 'text-warning'],
  logic: ['fill-accent-soft', 'text-accent-ink'],
  device: ['fill-good-soft', 'text-good'],
  message: ['fill-serious-soft', 'text-serious'],
  camera: ['fill-critical-soft', 'text-critical'],
  wait: ['fill-surface-2', 'text-ink-2'],
};

export const actionMeta: Record<Action['type'], { icon: LucideIcon; tone: Tone }> = {
  notify: { icon: Bell, tone: 'message' },
  log_event: { icon: ScrollText, tone: 'message' },
  device_command: { icon: Power, tone: 'device' },
  climate_control: { icon: AirVent, tone: 'device' },
  delay: { icon: Timer, tone: 'wait' },
  record_camera: { icon: Video, tone: 'camera' },
  set_house_mode: { icon: House, tone: 'device' },
  if: { icon: Split, tone: 'logic' },
};

/** Titres courts des nœuds (le résumé nomme l'équipement ou la caméra). */
const nodeTitles: Partial<Record<Action['type'], string>> = { device_command: 'Commande', record_camera: 'Enregistrement' };

export interface NodeMeta {
  icon: LucideIcon;
  tone: Tone;
  title: string;
  summary: string;
}

/** Icône, couleur, titre et résumé d'un nœud. */
export function nodeMeta(node: FlowNode, def: AutomationDefinition, devices: Device[], cameras: CameraView[], trackers: LocationTracker[] = []): NodeMeta {
  switch (node.kind) {
    case 'trigger':
      return { icon: Zap, tone: 'trigger', title: 'Déclencheur', summary: describeTrigger(def.trigger, devices, cameras, trackers) };
    case 'conditions':
      return {
        icon: Funnel,
        tone: 'logic',
        title: 'Conditions',
        summary: def.conditions.length ? def.conditions.map((c) => describeCondition(c, devices, cameras, trackers)).join(' et ') : 'Aucune condition',
      };
    case 'action':
      return {
        ...actionMeta[node.action.type],
        title: nodeTitles[node.action.type] ?? actionLabels[node.action.type],
        summary: describeAction(node.action, devices, cameras, trackers),
      };
    case 'add':
      return { icon: Plus, tone: 'wait', title: 'Ajouter', summary: '' };
  }
}

/** Libellé d'un point d'insertion (bouton « + »). */
export function insertLabel(at: InsertPoint, mainLength: number): string {
  if (at.list.length === 0) return at.index >= mainLength ? 'Ajouter une étape à la fin' : `Insérer une étape en position ${at.index + 1}`;
  const branch = at.list.at(-1) as Branch;
  const step = (at.list.at(-2) as number) + 1;
  return `Insérer une étape dans « ${branchLabels[branch]} » de l’étape ${step}${at.index > 0 ? `, position ${at.index + 1}` : ''}`;
}

const runIcons: Record<NodeRunState, { icon: LucideIcon; className: string; label: string }> = {
  ok: { icon: CircleCheck, className: 'text-good', label: 'exécuté' },
  failed: { icon: CircleX, className: 'text-critical', label: 'en échec' },
  blocked: { icon: Ban, className: 'text-warning', label: 'bloqué' },
  skipped: { icon: CircleMinus, className: 'text-muted', label: 'conditions non remplies' },
};

const MIN_ZOOM = 0.3;
const MAX_ZOOM = 1.6;
const READABLE_ZOOM = 0.75;
const clamp = (k: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, k));

interface View {
  x: number;
  y: number;
  k: number;
}

/** Canevas de l'éditeur : graphe déplaçable (glisser) et zoomable (molette, pincement, boutons). */
export function FlowCanvas({
  def,
  layout,
  devices,
  cameras,
  trackers = [],
  selected,
  insertAt,
  errors,
  trace,
  onSelect,
  onInsert,
  onDelete,
  className,
}: {
  def: AutomationDefinition;
  layout: FlowLayout;
  devices: Device[];
  cameras: CameraView[];
  /** Téléphones suivis (noms des zones). */
  trackers?: LocationTracker[];
  selected: string | null;
  insertAt: InsertPoint | null;
  /** Nœuds en erreur de validation. */
  errors: Set<string>;
  trace: RunTrace | null;
  onSelect: (id: string) => void;
  onInsert: (at: InsertPoint) => void;
  onDelete: (id: string) => void;
  className?: string;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<View>({ x: 0, y: 0, k: 1 });
  // Vue ajustée au graphe tant que l'utilisateur ne l'a pas déplacée.
  const moved = useRef(false);
  const pointers = useRef(new Map<number, { x: number; y: number }>());

  // Zoom minimal de l'ajustement : lisible à l'ouverture, tout le graphe après « Ajuster ».
  const fitFloor = useRef(READABLE_ZOOM);

  const fit = useCallback(() => {
    const el = viewport.current;
    if (!el || !el.clientWidth || !el.clientHeight) return;
    const k = clamp(Math.max(fitFloor.current, Math.min(1, el.clientWidth / layout.width, el.clientHeight / layout.height)));
    // Graphe trop large : début (déclencheur) visible plutôt que le milieu.
    const x = layout.width * k <= el.clientWidth ? (el.clientWidth - layout.width * k) / 2 : 0;
    const y = layout.height * k <= el.clientHeight ? (el.clientHeight - layout.height * k) / 2 : 0;
    setView({ k, x, y });
  }, [layout.width, layout.height]);

  useLayoutEffect(() => {
    if (!moved.current) fit();
  }, [fit]);

  useEffect(() => {
    const el = viewport.current;
    if (!el) return;
    const observer = new ResizeObserver(() => !moved.current && fit());
    observer.observe(el);
    return () => observer.disconnect();
  }, [fit]);

  const zoomAt = useCallback((px: number, py: number, factor: number) => {
    moved.current = true;
    setView((v) => {
      const k = clamp(v.k * factor);
      return { k, x: px - ((px - v.x) * k) / v.k, y: py - ((py - v.y) * k) / v.k };
    });
  }, []);

  const zoomCenter = (factor: number) => {
    const el = viewport.current;
    zoomAt((el?.clientWidth ?? 0) / 2, (el?.clientHeight ?? 0) / 2, factor);
  };

  // Molette : zoom ; Maj + molette : défilement horizontal. Écouteur non passif pour bloquer le défilement de la page.
  useEffect(() => {
    const el = viewport.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      if (e.shiftKey) {
        moved.current = true;
        setView((v) => ({ ...v, x: v.x - (e.deltaY || e.deltaX) }));
        return;
      }
      const rect = el.getBoundingClientRect();
      zoomAt(e.clientX - rect.left, e.clientY - rect.top, Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015)));
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [zoomAt]);

  // Nœud choisi hors de la vue : recentrage.
  useEffect(() => {
    const el = viewport.current;
    const node = layout.nodes.find((n) => n.id === selected);
    if (!el || !node || !el.clientWidth) return;
    setView((v) => {
      const left = v.x + node.x * v.k;
      const top = v.y + node.y * v.k;
      const inside = left >= 0 && top >= 0 && left + node.w * v.k <= el.clientWidth && top + node.h * v.k <= el.clientHeight;
      return inside ? v : { ...v, x: el.clientWidth / 2 - (node.x + node.w / 2) * v.k, y: el.clientHeight / 2 - (node.y + node.h / 2) * v.k };
    });
  }, [selected, layout]);

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest('button')) return;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const all = pointers.current;
    const prev = all.get(e.pointerId);
    if (!prev) return;
    const cur = { x: e.clientX, y: e.clientY };
    const other = [...all.entries()].find(([id]) => id !== e.pointerId)?.[1];
    moved.current = true;
    if (other) {
      // Pincement : zoom autour du milieu des deux doigts.
      const rect = e.currentTarget.getBoundingClientRect();
      const before = Math.hypot(prev.x - other.x, prev.y - other.y);
      const after = Math.hypot(cur.x - other.x, cur.y - other.y);
      if (before > 0) zoomAt((cur.x + other.x) / 2 - rect.left, (cur.y + other.y) / 2 - rect.top, after / before);
    } else {
      setView((v) => ({ ...v, x: v.x + cur.x - prev.x, y: v.y + cur.y - prev.y }));
    }
    all.set(e.pointerId, cur);
  };
  const onPointerUp = (e: ReactPointerEvent<HTMLDivElement>) => {
    pointers.current.delete(e.pointerId);
  };

  return (
    <div
      ref={viewport}
      className={cn('relative cursor-grab touch-none overflow-hidden bg-surface-2 select-none active:cursor-grabbing', className)}
      style={{ backgroundImage: 'radial-gradient(var(--line) 1px, transparent 1px)', backgroundSize: `${20 * view.k}px ${20 * view.k}px`, backgroundPosition: `${view.x}px ${view.y}px` }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
      // Le focus d'un nœud hors champ fait défiler le conteneur : seule la transformation déplace la vue.
      onScroll={(e) => {
        e.currentTarget.scrollLeft = 0;
        e.currentTarget.scrollTop = 0;
      }}
      role="region"
      aria-label="Graphe du scénario"
    >
      <div className="absolute top-0 left-0 origin-top-left" style={{ width: layout.width, height: layout.height, transform: `translate(${view.x}px, ${view.y}px) scale(${view.k})` }}>
        <svg className="pointer-events-none absolute inset-0 overflow-visible" width={layout.width} height={layout.height} aria-hidden>
          {layout.edges.map((edge) => {
            const taken = edgeTaken(edge, trace);
            const toAdd = layout.nodes.find((n) => n.id === edge.target)?.kind === 'add';
            return (
              <path
                key={edge.id}
                d={edge.d}
                fill="none"
                className={taken ? 'stroke-good' : toAdd ? 'stroke-line-strong' : 'stroke-muted'}
                strokeWidth={taken ? 3 : 2}
                strokeDasharray={toAdd ? '5 5' : undefined}
              />
            );
          })}
        </svg>
        {layout.nodes.map((node) =>
          node.kind === 'add' ? (
            <button
              key={node.id}
              type="button"
              aria-label={insertLabel(node.at, def.actions.length)}
              title={insertLabel(node.at, def.actions.length)}
              onClick={() => onInsert(node.at)}
              className={cn(
                'absolute grid place-items-center rounded-lg border-2 border-dashed bg-surface text-ink-2 transition-colors hover:border-accent hover:text-accent-ink',
                samePoint(insertAt, node.at) ? 'border-accent text-accent-ink' : 'border-line-strong',
              )}
              style={{ left: node.x, top: node.y, width: node.w, height: node.h }}
            >
              <Plus className="size-5" aria-hidden />
            </button>
          ) : (
            <NodeCard
              key={node.id}
              node={node}
              meta={nodeMeta(node, def, devices, cameras, trackers)}
              selected={selected === node.id}
              error={errors.has(node.id)}
              run={trace?.states.get(node.id)}
              onSelect={() => onSelect(node.id)}
              onDelete={node.kind === 'trigger' ? undefined : () => onDelete(node.id)}
            />
          ),
        )}
        {layout.edges.map(
          (edge) =>
            edge.insert && (
              <button
                key={`plus-${edge.id}`}
                type="button"
                aria-label={insertLabel(edge.insert.at, def.actions.length)}
                title={insertLabel(edge.insert.at, def.actions.length)}
                onClick={() => onInsert(edge.insert!.at)}
                className={cn(
                  'absolute grid size-6 -translate-x-1/2 -translate-y-1/2 place-items-center rounded-full border bg-surface text-ink-2 shadow-sm transition hover:scale-110 hover:border-accent hover:text-accent-ink',
                  samePoint(insertAt, edge.insert.at) ? 'border-accent text-accent-ink' : 'border-line-strong',
                )}
                style={{ left: edge.insert.point.x, top: edge.insert.point.y }}
              >
                <Plus className="size-3.5" aria-hidden />
              </button>
            ),
        )}
      </div>
      <div className="absolute bottom-3 left-3 flex gap-1 rounded-lg border border-line bg-surface p-1 shadow-sm">
        <Button size="icon" variant="ghost" className="size-8" aria-label="Zoom avant" onClick={() => zoomCenter(1.2)}>
          <ZoomIn className="size-4" />
        </Button>
        <Button size="icon" variant="ghost" className="size-8" aria-label="Zoom arrière" onClick={() => zoomCenter(1 / 1.2)}>
          <ZoomOut className="size-4" />
        </Button>
        <Button
          size="icon"
          variant="ghost"
          className="size-8"
          aria-label="Ajuster à l’écran"
          onClick={() => {
            moved.current = false;
            fitFloor.current = MIN_ZOOM;
            fit();
          }}
        >
          <Maximize className="size-4" />
        </Button>
      </div>
    </div>
  );
}

function NodeCard({
  node,
  meta,
  selected,
  error,
  run,
  onSelect,
  onDelete,
}: {
  node: FlowNode;
  meta: NodeMeta;
  selected: boolean;
  error: boolean;
  run: NodeRunState | undefined;
  onSelect: () => void;
  onDelete?: () => void;
}) {
  const Icon = meta.icon;
  const branching = node.kind === 'action' && node.action.type === 'if';
  const status = run ? runIcons[run] : null;
  return (
    <div className="absolute" style={{ left: node.x, top: node.y, width: node.w, height: node.h }}>
      <button
        type="button"
        data-node={node.id}
        aria-label={`${meta.title} : ${meta.summary}${status ? ` (${status.label})` : ''}${error ? ' — à corriger' : ''}`}
        aria-pressed={selected}
        title={meta.summary}
        onClick={onSelect}
        onKeyDown={(e) => {
          if (onDelete && (e.key === 'Delete' || e.key === 'Backspace')) {
            e.preventDefault();
            onDelete();
          }
        }}
        className={cn(
          'card flex size-full items-center gap-3 border bg-surface px-3 text-left shadow-sm transition-[border-color,box-shadow] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent',
          node.kind === 'trigger' ? 'rounded-l-[2rem] rounded-r-xl' : 'rounded-xl',
          error ? 'border-critical' : selected ? 'border-accent' : 'border-line hover:border-line-strong',
          selected && 'ring-2 ring-accent/35',
        )}
      >
        <span className={cn('grid size-10 shrink-0 place-items-center rounded-lg', toneClasses[meta.tone])}>
          <Icon className="size-5" aria-hidden />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm font-medium text-ink">{meta.title}</span>
          <span className="line-clamp-2 text-xs leading-snug text-ink-2">{meta.summary}</span>
        </span>
      </button>
      {node.kind !== 'trigger' && <span className="pointer-events-none absolute top-1/2 -left-1.5 size-3 -translate-y-1/2 rounded-full border-2 border-surface bg-muted" aria-hidden />}
      {branching ? (
        (['then', 'else'] as const).map((b) => (
          <span key={b} className="pointer-events-none absolute -right-1.5 flex -translate-y-1/2 items-center" style={{ top: `${b === 'then' ? 50 : 85}%` }} aria-hidden>
            <span className={cn('size-3 rounded-full border-2 border-surface', b === 'then' ? 'bg-good' : 'bg-critical')} />
            <span className={cn('absolute left-4 text-[0.65rem] leading-none font-semibold tracking-wide text-ink-2 uppercase', b === 'then' ? 'bottom-2.5' : 'top-2.5')}>
              {branchLabels[b]}
            </span>
          </span>
        ))
      ) : (
        <span className="pointer-events-none absolute top-1/2 -right-1.5 size-3 -translate-y-1/2 rounded-full border-2 border-surface bg-muted" aria-hidden />
      )}
      {status && (
        <span className="pointer-events-none absolute -top-2 -right-2 rounded-full bg-surface" aria-hidden>
          <status.icon className={cn('size-5', status.className)} />
        </span>
      )}
    </div>
  );
}

/** Aperçu miniature non interactif (liste des scénarios), mis à l'échelle par le navigateur. */
export function FlowPreview({
  def,
  devices,
  cameras,
  trackers = [],
  className,
}: {
  def: AutomationDefinition;
  devices: Device[];
  cameras: CameraView[];
  trackers?: LocationTracker[];
  className?: string;
}) {
  const layout = layoutFlow(def, previewDims);
  const metas = layout.nodes.map((node) => ({ node, meta: nodeMeta(node, def, devices, cameras, trackers) }));
  return (
    <svg
      viewBox={`0 0 ${layout.width} ${layout.height}`}
      className={cn('block h-auto max-w-full', className)}
      style={{ width: layout.width }}
      role="img"
      aria-label={`Graphe : ${metas
        .filter(({ node }) => node.kind !== 'add')
        .map(({ meta }) => meta.title)
        .join(' → ')}`}
    >
      {layout.edges.map((edge) => (
        <path key={edge.id} d={edge.d} fill="none" className="stroke-line-strong" strokeWidth={1.5} />
      ))}
      {metas.map(({ node, meta }) => {
        if (node.kind === 'add') return <circle key={node.id} cx={node.x + node.w / 2} cy={node.y + node.h / 2} r={node.w / 2 - 1} className="fill-surface stroke-line-strong" strokeDasharray="2 2" />;
        const Icon = meta.icon;
        const [fill, color] = previewTones[meta.tone];
        const iconSize = node.w * 0.5;
        return (
          <g key={node.id}>
            <title>{`${meta.title} : ${meta.summary}`}</title>
            <rect x={node.x} y={node.y} width={node.w} height={node.h} rx={node.kind === 'trigger' ? node.h / 2 : 8} className={cn(fill, 'stroke-line')} />
            <Icon x={node.x + (node.w - iconSize) / 2} y={node.y + (node.h - iconSize) / 2} width={iconSize} height={iconSize} className={color} aria-hidden />
          </g>
        );
      })}
    </svg>
  );
}
