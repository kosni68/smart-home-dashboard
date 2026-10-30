import { ChevronDown, ChevronRight, Link2 } from 'lucide-react';
import { useEffect, useRef, type RefObject } from 'react';
import { cn } from '@/lib/cn';
import type { TopicNode } from '@/lib/mqtt';

/** Arbre des topics façon MQTT Explorer : valeur en ligne, compteurs, changements mis en évidence. */
export function TopicTree({
  root,
  expanded,
  expandAll = false,
  selected,
  onToggle,
  onSelect,
}: {
  root: TopicNode;
  expanded: Set<string>;
  /** Recherche en cours : tous les niveaux sont dépliés. */
  expandAll?: boolean;
  selected: string | null;
  onToggle: (path: string) => void;
  onSelect: (node: TopicNode) => void;
}) {
  return (
    <ul aria-label="Topics MQTT" className="font-mono text-xs">
      {root.children.map((child) => (
        <TreeItem key={child.path} node={child} level={0} expanded={expanded} expandAll={expandAll} selected={selected} onToggle={onToggle} onSelect={onSelect} />
      ))}
    </ul>
  );
}

function TreeItem({
  node,
  level,
  expanded,
  expandAll,
  selected,
  onToggle,
  onSelect,
}: {
  node: TopicNode;
  level: number;
  expanded: Set<string>;
  expandAll: boolean;
  selected: string | null;
  onToggle: (path: string) => void;
  onSelect: (node: TopicNode) => void;
}) {
  const rowRef = useRef<HTMLDivElement>(null);
  useFlashOnChange(rowRef, node.rev);
  const hasChildren = node.children.length > 0;
  const open = hasChildren && (expandAll || expanded.has(node.path));
  const isSelected = selected === node.path;
  const name = node.name === '' ? '(vide)' : node.name;
  return (
    <li>
      <div ref={rowRef} className={cn('flex items-center rounded-md pr-2', isSelected ? 'bg-accent-soft' : 'hover:bg-surface-2')} style={{ paddingLeft: `${level * 0.875}rem` }}>
        {hasChildren ? (
          <button
            type="button"
            onClick={() => onToggle(node.path)}
            aria-expanded={open}
            aria-label={`${open ? 'Replier' : 'Déplier'} ${node.path}`}
            disabled={expandAll}
            className="grid size-6 shrink-0 place-items-center rounded text-muted hover:text-ink disabled:opacity-60"
          >
            {open ? <ChevronDown className="size-3.5" aria-hidden /> : <ChevronRight className="size-3.5" aria-hidden />}
          </button>
        ) : (
          <span className="size-6 shrink-0" aria-hidden />
        )}
        <button
          type="button"
          onClick={() => onSelect(node)}
          aria-current={isSelected ? 'true' : undefined}
          title={node.path}
          className="flex min-w-0 flex-1 items-baseline gap-1.5 py-1 text-left"
        >
          <span className={cn('shrink-0', isSelected ? 'font-semibold text-accent-ink' : 'font-medium text-ink')}>{name}</span>
          {node.topic && (
            <span className="min-w-0 truncate text-ink-2">
              = {node.topic.preview === '' ? <em className="text-muted">(vide)</em> : node.topic.preview}
            </span>
          )}
          {node.topic?.bound && <Link2 className="size-3 shrink-0 self-center text-accent" role="img" aria-label="lié à un équipement" />}
          {hasChildren && (
            <span className="shrink-0 font-sans text-muted">
              ({node.topicCount} topic{node.topicCount > 1 ? 's' : ''}, {node.messageCount} message{node.messageCount > 1 ? 's' : ''})
            </span>
          )}
        </button>
      </div>
      {open && (
        <ul>
          {node.children.map((child) => (
            <TreeItem key={child.path} node={child} level={level + 1} expanded={expanded} expandAll={expandAll} selected={selected} onToggle={onToggle} onSelect={onSelect} />
          ))}
        </ul>
      )}
    </li>
  );
}

/** Bref surlignage d'une ligne dont le sous-arbre vient de recevoir un message. */
function useFlashOnChange(ref: RefObject<HTMLElement | null>, rev: number) {
  const previous = useRef(rev);
  useEffect(() => {
    if (rev === previous.current) return;
    previous.current = rev;
    const el = ref.current;
    if (!el || typeof el.animate !== 'function') return;
    if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return;
    el.animate([{ backgroundColor: 'var(--color-accent-soft)' }, { backgroundColor: 'transparent' }], { duration: 1200, easing: 'ease-out' });
  }, [ref, rev]);
}
