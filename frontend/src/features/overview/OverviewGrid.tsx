import {
  DndContext,
  DragOverlay,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  pointerWithin,
  useSensor,
  useSensors,
  type Announcements,
  type CollisionDetection,
  type UniqueIdentifier,
} from '@dnd-kit/core';
import { SortableContext, sortableKeyboardCoordinates, useSortable, type SortingStrategy } from '@dnd-kit/sortable';
import { Eye, EyeOff, FoldVertical, GripVertical, Minus, Plus, UnfoldVertical } from 'lucide-react';
import { useState, type ReactNode } from 'react';
import { EmptyState } from '@/components/states';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/cn';
import {
  moveWidget,
  sizeInfo,
  stepRows,
  stepSize,
  updateWidget,
  widgetRows,
  widgetSizes,
  widgetTitles,
  type OverviewLayout,
  type WidgetId,
  type WidgetLayout,
  type WidgetRows,
  type WidgetSize,
} from './layout';

/** Colonnes occupées sur une grille de 12 : moitié sur mobile pour les plus petits blocs, puis largeur demandée sur grand écran. */
const sizeClass: Record<WidgetSize, string> = {
  sixth: 'col-span-6 lg:col-span-3 2xl:col-span-2',
  quarter: 'col-span-6 lg:col-span-3',
  third: 'col-span-12 sm:col-span-6 lg:col-span-4',
  half: 'col-span-12 sm:col-span-6',
  'two-thirds': 'col-span-12 lg:col-span-8',
  'three-quarters': 'col-span-12 lg:col-span-9',
  'five-sixths': 'col-span-12 lg:col-span-9 2xl:col-span-10',
  full: 'col-span-12',
};

/** Lignes occupées sur grand écran ; sur mobile, les blocs s'empilent simplement. */
const rowClass: Record<WidgetRows, string> = {
  1: '',
  2: 'lg:row-span-2',
  3: 'lg:row-span-3',
  4: 'lg:row-span-4',
};

const rowsName = (rows: WidgetRows) => (rows === 1 ? '1 ligne' : `${rows} lignes`);

type Widgets = Partial<Record<WidgetId, ReactNode>>;

/** Les blocs restent en place pendant le glisser : un repère indique où le bloc sera déposé. */
const noShift: SortingStrategy = () => null;

/** Le bloc sous le pointeur ; à défaut (clavier, pointeur dans un espace), le plus proche. */
const collision: CollisionDetection = (args) => {
  const hits = pointerWithin(args);
  return hits.length > 0 ? hits : closestCenter(args);
};

const titleOf = (id: UniqueIdentifier) => widgetTitles[id as WidgetId] ?? String(id);

const announcements: Announcements = {
  onDragStart: ({ active }) => `Bloc « ${titleOf(active.id)} » saisi.`,
  onDragOver: ({ active, over }) =>
    over && over.id !== active.id ? `Le bloc prendra la place de « ${titleOf(over.id)} ».` : 'Le bloc reste à sa place.',
  onDragEnd: ({ active, over }) =>
    over && over.id !== active.id ? `Bloc « ${titleOf(active.id)} » déplacé à la place de « ${titleOf(over.id)} ».` : `Bloc « ${titleOf(active.id)} » laissé à sa place.`,
  onDragCancel: ({ active }) => `Déplacement du bloc « ${titleOf(active.id)} » annulé.`,
};

const screenReaderInstructions = {
  draggable: 'Pour déplacer ce bloc, appuyez sur Espace ou Entrée, choisissez sa nouvelle place avec les flèches, puis appuyez de nouveau sur Espace ou Entrée. Échap annule.',
};

/**
 * Grille de blocs (vue d'ensemble, kiosque). Un contenu `null` ou absent n'a rien à
 * afficher pour l'instant : le bloc est omis, sauf en personnalisation où il reste
 * déplaçable, avec le message de `placeholders` s'il y en a un. Les blocs de `exclude`
 * (module masqué) n'apparaissent nulle part, pas même parmi les blocs masqués, mais
 * gardent leur place dans la disposition enregistrée.
 */
export function OverviewGrid({
  layout,
  widgets,
  editing,
  onChange,
  placeholders,
  exclude,
}: {
  layout: OverviewLayout;
  widgets: Widgets;
  editing: boolean;
  onChange: (layout: OverviewLayout) => void;
  placeholders?: Partial<Record<WidgetId, string>>;
  exclude?: readonly WidgetId[];
}) {
  const visible = layout.filter((w) => !w.hidden && !exclude?.includes(w.id));

  if (!editing) {
    const shown = visible.filter((w) => widgets[w.id] != null);
    if (shown.length === 0) {
      return <EmptyState title="Tous les blocs sont masqués" description="Utilisez « Personnaliser » pour choisir les blocs à afficher." />;
    }
    return (
      <div className="grid grid-cols-12 gap-4">
        {shown.map((w) => (
          <div key={w.id} className={cn(sizeClass[w.size], rowClass[w.rows], 'grid min-w-0 @container')}>
            {widgets[w.id]}
          </div>
        ))}
      </div>
    );
  }

  return <EditableGrid layout={layout} visible={visible} widgets={widgets} placeholders={placeholders} exclude={exclude} onChange={onChange} />;
}

function EditableGrid({
  layout,
  visible,
  widgets,
  placeholders,
  exclude,
  onChange,
}: {
  layout: OverviewLayout;
  visible: WidgetLayout[];
  widgets: Widgets;
  placeholders?: Partial<Record<WidgetId, string>>;
  exclude?: readonly WidgetId[];
  onChange: (layout: OverviewLayout) => void;
}) {
  const [activeId, setActiveId] = useState<WidgetId | null>(null);
  const [overId, setOverId] = useState<WidgetId | null>(null);
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );
  const hidden = layout.filter((w) => w.hidden && !exclude?.includes(w.id));
  const indexOf = (id: WidgetId | null) => visible.findIndex((w) => w.id === id);
  const reset = () => {
    setActiveId(null);
    setOverId(null);
  };

  return (
    <div className="flex flex-col gap-4">
      <p role="status" className="rounded-xl border border-accent/40 bg-accent-soft px-4 py-3 text-sm text-ink">
        <strong>Personnalisation :</strong> glissez un bloc par sa poignée pour le déplacer (au clavier : Espace, puis les flèches). Sur grand écran, les boutons
        − et + changent sa largeur, les flèches verticales sa hauteur : un bloc haut laisse s'empiler les blocs suivants à côté de lui. L'œil le masque. La
        disposition est enregistrée sur cet appareil.
      </p>
      <DndContext
        sensors={sensors}
        collisionDetection={collision}
        accessibility={{ announcements, screenReaderInstructions }}
        onDragStart={({ active }) => setActiveId(active.id as WidgetId)}
        onDragOver={({ over }) => setOverId((over?.id as WidgetId | undefined) ?? null)}
        onDragEnd={({ active, over }) => {
          reset();
          if (over && active.id !== over.id) onChange(moveWidget(layout, active.id as WidgetId, over.id as WidgetId));
        }}
        onDragCancel={reset}
      >
        <SortableContext items={visible.map((w) => w.id)} strategy={noShift}>
          {visible.length === 0 ? (
            <EmptyState title="Tous les blocs sont masqués" description="Réaffichez-en depuis la liste ci-dessous." />
          ) : (
            <div className="grid grid-cols-12 gap-4">
              {visible.map((w) => (
                <EditableCell
                  key={w.id}
                  item={w}
                  dropSide={activeId && overId === w.id && activeId !== w.id ? (indexOf(activeId) < indexOf(w.id) ? 'after' : 'before') : null}
                  placeholder={placeholders?.[w.id]}
                  onChange={(patch) => onChange(updateWidget(layout, w.id, patch))}
                >
                  {widgets[w.id]}
                </EditableCell>
              ))}
            </div>
          )}
        </SortableContext>
        <DragOverlay dropAnimation={null}>
          {activeId && (
            <div className="inline-flex cursor-grabbing items-center gap-2 rounded-xl border border-accent bg-surface px-3 py-2 text-sm font-medium text-ink shadow-lg">
              <GripVertical className="size-4 text-accent" aria-hidden />
              {widgetTitles[activeId]}
            </div>
          )}
        </DragOverlay>
      </DndContext>

      {hidden.length > 0 && (
        <section aria-labelledby="hidden-widgets-title" className="rounded-2xl border border-dashed border-line-strong p-4">
          <h2 id="hidden-widgets-title" className="text-sm font-semibold text-ink">
            Blocs masqués
          </h2>
          <p className="mt-0.5 text-xs text-muted">Un bloc réaffiché retrouve sa place précédente.</p>
          <ul className="mt-3 flex flex-wrap gap-2">
            {hidden.map((w) => (
              <li key={w.id}>
                <Button size="sm" onClick={() => onChange(updateWidget(layout, w.id, { hidden: false }))} aria-label={`Afficher le bloc « ${widgetTitles[w.id]} »`}>
                  <Eye className="size-4" aria-hidden /> {widgetTitles[w.id]}
                </Button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

function EditableCell({
  item,
  dropSide,
  placeholder,
  onChange,
  children,
}: {
  item: WidgetLayout;
  dropSide: 'before' | 'after' | null;
  placeholder?: string;
  onChange: (patch: Partial<Omit<WidgetLayout, 'id'>>) => void;
  children: ReactNode;
}) {
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, isDragging } = useSortable({ id: item.id, attributes: { roleDescription: 'bloc déplaçable' } });
  const title = widgetTitles[item.id];
  const size = sizeInfo(item.size);
  const smallest = item.size === widgetSizes[0].id;
  const largest = item.size === widgetSizes[widgetSizes.length - 1]!.id;
  const lowest = item.rows === widgetRows[0];
  const highest = item.rows === widgetRows[widgetRows.length - 1];

  return (
    <div ref={setNodeRef} className={cn(sizeClass[item.size], rowClass[item.rows], 'relative flex min-w-0 flex-col gap-1.5 transition-opacity', isDragging && 'opacity-40')}>
      {dropSide && (
        <span aria-hidden className={cn('absolute inset-y-0 z-10 w-1 rounded-full bg-accent', dropSide === 'before' ? '-left-2.5' : '-right-2.5')} />
      )}
      <div className={cn('flex flex-wrap items-center gap-0.5 rounded-xl border border-dashed border-accent/60 bg-accent-soft p-1', dropSide && 'border-solid border-accent')}>
        <button
          ref={setActivatorNodeRef}
          type="button"
          className="grid size-8 shrink-0 cursor-grab touch-none place-items-center rounded-lg text-accent-ink hover:bg-surface active:cursor-grabbing"
          {...attributes}
          {...listeners}
          aria-label={`Déplacer le bloc « ${title} »`}
          title="Glisser pour déplacer"
        >
          <GripVertical className="size-4" aria-hidden />
        </button>
        <span className="min-w-0 flex-1 truncate px-1 text-xs font-semibold text-accent-ink">{title}</span>
        <div className="flex items-center">
          <ToolButton label={`Réduire la largeur du bloc « ${title} »`} disabled={smallest} onClick={() => onChange({ size: stepSize(item.size, -1) })}>
            <Minus className="size-3.5" aria-hidden />
          </ToolButton>
          <span className="w-8 text-center text-xs font-medium text-accent-ink tabular" title={`Largeur : ${size.name}`}>
            <span aria-hidden>{size.label}</span>
            <span className="sr-only">Largeur : {size.name}</span>
          </span>
          <ToolButton label={`Élargir le bloc « ${title} »`} disabled={largest} onClick={() => onChange({ size: stepSize(item.size, 1) })}>
            <Plus className="size-3.5" aria-hidden />
          </ToolButton>
        </div>
        <div className="flex items-center">
          <ToolButton label={`Réduire la hauteur du bloc « ${title} »`} disabled={lowest} onClick={() => onChange({ rows: stepRows(item.rows, -1) })}>
            <FoldVertical className="size-3.5" aria-hidden />
          </ToolButton>
          <span className="w-5 text-center text-xs font-medium text-accent-ink tabular" title={`Hauteur : ${rowsName(item.rows)}`}>
            <span aria-hidden>{item.rows}</span>
            <span className="sr-only">Hauteur : {rowsName(item.rows)}</span>
          </span>
          <ToolButton label={`Augmenter la hauteur du bloc « ${title} »`} disabled={highest} onClick={() => onChange({ rows: stepRows(item.rows, 1) })}>
            <UnfoldVertical className="size-3.5" aria-hidden />
          </ToolButton>
          <ToolButton label={`Masquer le bloc « ${title} »`} onClick={() => onChange({ hidden: true })}>
            <EyeOff className="size-3.5" aria-hidden />
          </ToolButton>
        </div>
      </div>
      {/* Contenu inerte : pas de clic ni de focus parasite pendant la personnalisation. */}
      <div inert className="grid flex-1 select-none @container">
        {children ?? (
          <div className="grid min-h-24 place-items-center rounded-2xl border border-dashed border-line p-4 text-center text-sm text-muted">
            {placeholder ?? "Rien à afficher pour l'instant : le bloc apparaîtra dès qu'il aura du contenu."}
          </div>
        )}
      </div>
    </div>
  );
}

function ToolButton({ label, disabled, onClick, children }: { label: string; disabled?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      aria-label={label}
      title={label}
      className="grid size-8 place-items-center rounded-lg text-accent-ink hover:bg-surface disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent"
    >
      {children}
    </button>
  );
}
