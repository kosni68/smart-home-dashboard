import type { Action, AutomationDefinition, AutomationRun } from '@/types/api';

// --- Adressage des actions ---------------------------------------------------

export type Branch = 'then' | 'else';

/** Emplacement d'une action depuis la liste principale : `[2, 'then', 0]` = 1re action de « oui » du « Si » n° 3. */
export type ActionPath = (number | Branch)[];

/** Point d'insertion : liste (`[]` principale, ou chemin d'un « Si » suivi de sa branche) et rang. */
export interface InsertPoint {
  list: ActionPath;
  index: number;
}

export const branchLabels: Record<Branch, string> = { then: 'oui', else: 'non' };

export function nodeId(path: ActionPath): string {
  return `a:${path.join('.')}`;
}

export function samePoint(a: InsertPoint | null, b: InsertPoint | null): boolean {
  return !!a && !!b && a.index === b.index && a.list.join('.') === b.list.join('.');
}

/** Applique `fn` à la liste désignée, sans modifier l'original. */
function mapList(actions: Action[], list: ActionPath, fn: (items: Action[]) => Action[]): Action[] {
  if (list.length === 0) return fn(actions);
  const [index, branch] = list as [number, Branch];
  return actions.map((a, i) => (i === index && a.type === 'if' ? { ...a, [branch]: mapList(a[branch], list.slice(2), fn) } : a));
}

export function listAt(actions: Action[], list: ActionPath): Action[] {
  let items = actions;
  for (let i = 0; i < list.length; i += 2) {
    const a = items[list[i] as number];
    if (a?.type !== 'if') return [];
    items = a[list[i + 1] as Branch];
  }
  return items;
}

export function actionAt(actions: Action[], path: ActionPath): Action | undefined {
  return listAt(actions, path.slice(0, -1))[path.at(-1) as number];
}

export function insertAction(actions: Action[], at: InsertPoint, action: Action): Action[] {
  return mapList(actions, at.list, (items) => [...items.slice(0, at.index), action, ...items.slice(at.index)]);
}

export function updateAction(actions: Action[], path: ActionPath, action: Action): Action[] {
  const index = path.at(-1) as number;
  return mapList(actions, path.slice(0, -1), (items) => items.map((a, i) => (i === index ? action : a)));
}

export function removeAction(actions: Action[], path: ActionPath): Action[] {
  const index = path.at(-1) as number;
  return mapList(actions, path.slice(0, -1), (items) => items.filter((_, i) => i !== index));
}

/** Échange l'action avec sa voisine (`delta` −1 : avant, 1 : après) dans la même liste. */
export function moveAction(actions: Action[], path: ActionPath, delta: -1 | 1): Action[] {
  const index = path.at(-1) as number;
  return mapList(actions, path.slice(0, -1), (items) => {
    const target = index + delta;
    if (target < 0 || target >= items.length) return items;
    const next = [...items];
    [next[index], next[target]] = [next[target]!, next[index]!];
    return next;
  });
}

/** Nombre d'actions, branches comprises. */
export function countActions(actions: Action[]): number {
  return actions.reduce((n, a) => n + 1 + (a.type === 'if' ? countActions(a.then) + countActions(a.else) : 0), 0);
}

/** Niveaux de « Si / Sinon » au-dessus de la liste désignée. */
export function branchDepth(list: ActionPath): number {
  return list.length / 2;
}

// --- Disposition du graphe ---------------------------------------------------

export interface Point {
  x: number;
  y: number;
}

export interface FlowDims {
  nodeW: number;
  nodeH: number;
  gapX: number;
  gapY: number;
  pad: number;
  /** Côté des emplacements d'ajout. */
  slot: number;
  /** Emplacement « ajouter à la fin » après la dernière action. */
  end: boolean;
}

export const editorDims: FlowDims = { nodeW: 240, nodeH: 64, gapX: 72, gapY: 36, pad: 32, slot: 40, end: true };
export const previewDims: FlowDims = { nodeW: 36, nodeH: 36, gapX: 26, gapY: 10, pad: 4, slot: 10, end: false };

interface Box extends Point {
  w: number;
  h: number;
}

export type FlowNode = Box &
  (
    | { id: 'trigger'; kind: 'trigger' }
    | { id: 'conditions'; kind: 'conditions' }
    | { id: string; kind: 'action'; path: ActionPath; action: Action }
    /** Emplacement d'ajout : branche vide ou fin du scénario. */
    | { id: string; kind: 'add'; at: InsertPoint }
  );

export type Port = 'out' | Branch;

export interface FlowEdge {
  id: string;
  source: string;
  port: Port;
  target: string;
  /** Tracé SVG. */
  d: string;
  /** Bouton « + » d'insertion (absent quand la cible est déjà l'emplacement d'ajout). */
  insert: { at: InsertPoint; point: Point } | null;
}

export interface FlowLayout {
  nodes: FlowNode[];
  edges: FlowEdge[];
  width: number;
  height: number;
}

/** Sortie en attente de raccordement au nœud suivant. */
interface Out {
  node: FlowNode;
  port: Port;
  at: InsertPoint | null;
}

export function portPoint(node: FlowNode, port: Port): Point {
  // « oui » dans l'axe de sa branche, « non » vers le bas.
  const y = port === 'else' ? node.h * 0.85 : node.h / 2;
  return { x: node.x + node.w, y: node.y + y };
}

/** Tracé orthogonal arrondi ; `bend` : abscisse du segment vertical. */
function route(from: Point, to: Point, bend: number): string {
  if (Math.abs(from.y - to.y) < 0.5) return `M${from.x},${from.y} H${to.x}`;
  const dir = to.y > from.y ? 1 : -1;
  const r = Math.min(10, Math.abs(to.y - from.y) / 2, bend - from.x, to.x - bend);
  return `M${from.x},${from.y} H${bend - r} Q${bend},${from.y} ${bend},${from.y + dir * r} V${to.y - dir * r} Q${bend},${to.y} ${bend + r},${to.y} H${to.x}`;
}

/**
 * Graphe de gauche à droite : déclencheur, conditions, puis actions. Un « Si »
 * ouvre « oui » sur sa ligne et « non » en dessous ; les deux branches
 * rejoignent l'action suivante. `filter` affiche le nœud des conditions même vide.
 */
export function layoutFlow(def: AutomationDefinition, dims: FlowDims = editorDims, filter = false): FlowLayout {
  const col = dims.nodeW + dims.gapX;
  const row = dims.nodeH + dims.gapY;
  const nodes: FlowNode[] = [];
  const edges: FlowEdge[] = [];
  const cell = (c: number, r: number) => ({ x: dims.pad + c * col, y: dims.pad + r * row });
  const box = (c: number, r: number) => ({ ...cell(c, r), w: dims.nodeW, h: dims.nodeH });
  const slot = (c: number, r: number) => {
    const { x, y } = cell(c, r);
    return { x, y: y + (dims.nodeH - dims.slot) / 2, w: dims.slot, h: dims.slot };
  };

  const connect = (outs: Out[], target: FlowNode) => {
    const to = { x: target.x, y: target.y + target.h / 2 };
    for (const out of outs) {
      const from = portPoint(out.node, out.port);
      // Branche : départ horizontal (libellé « oui » / « non ») puis descente ; jonction : montée juste avant la cible.
      const bend = out.port === 'out' ? to.x - dims.gapX / 4 : from.x + dims.gapX / 2;
      const plusX = out.port === 'out' ? (from.x + bend) / 2 : (bend + to.x) / 2;
      const plusY = out.port === 'out' ? from.y : to.y;
      const at = target.kind === 'add' && samePoint(out.at, target.at) ? null : out.at;
      edges.push({
        id: `${out.node.id}:${out.port}->${target.id}`,
        source: out.node.id,
        port: out.port,
        target: target.id,
        d: route(from, to, bend),
        insert: at ? { at, point: { x: plusX, y: plusY } } : null,
      });
    }
  };

  const layoutList = (actions: Action[], list: ActionPath, c: number, r: number, inputs: Out[]): { col: number; rows: number; outs: Out[] } => {
    if (actions.length === 0 && list.length > 0) {
      const add: FlowNode = { id: `add:${list.join('.')}`, kind: 'add', at: { list, index: 0 }, ...slot(c, r) };
      nodes.push(add);
      connect(inputs, add);
      return { col: c + 1, rows: 1, outs: [{ node: add, port: 'out', at: null }] };
    }
    let rows = 1;
    let outs = inputs;
    actions.forEach((action, i) => {
      const path = [...list, i];
      const node: FlowNode = { id: nodeId(path), kind: 'action', path, action, ...box(c, r) };
      nodes.push(node);
      connect(outs, node);
      if (action.type !== 'if') {
        outs = [{ node, port: 'out', at: { list, index: i + 1 } }];
        c += 1;
        return;
      }
      const yes = layoutList(action.then, [...path, 'then'], c + 1, r, [{ node, port: 'then', at: { list: [...path, 'then'], index: 0 } }]);
      const no = layoutList(action.else, [...path, 'else'], c + 1, r + yes.rows, [{ node, port: 'else', at: { list: [...path, 'else'], index: 0 } }]);
      rows = Math.max(rows, yes.rows + no.rows);
      c = Math.max(yes.col, no.col);
      outs = [...yes.outs, ...no.outs];
    });
    return { col: c, rows, outs };
  };

  const trigger: FlowNode = { id: 'trigger', kind: 'trigger', ...box(0, 0) };
  nodes.push(trigger);
  let outs: Out[] = [{ node: trigger, port: 'out', at: { list: [], index: 0 } }];
  let start = 1;
  if (def.conditions.length > 0 || filter) {
    const conditions: FlowNode = { id: 'conditions', kind: 'conditions', ...box(1, 0) };
    nodes.push(conditions);
    // Pas d'action avant le filtre : rien à insérer entre déclencheur et conditions.
    connect([{ ...outs[0]!, at: null }], conditions);
    outs = [{ node: conditions, port: 'out', at: { list: [], index: 0 } }];
    start = 2;
  }
  const main = layoutList(def.actions, [], start, 0, outs);
  let width = main.col * col - dims.gapX;
  if (dims.end) {
    const end: FlowNode = { id: 'end', kind: 'add', at: { list: [], index: def.actions.length }, ...slot(main.col, 0) };
    nodes.push(end);
    connect(main.outs, end);
    width = main.col * col + dims.slot;
  }
  return { nodes, edges, width: width + dims.pad * 2, height: main.rows * row - dims.gapY + dims.pad * 2 };
}

// --- Erreurs de validation -----------------------------------------------------

/** Nœud concerné par un champ en erreur (`definition.actions.0.then.1.message` → `a:0.then.1`). */
export function errorNode(field: string): string | null {
  if (field.startsWith('definition.trigger')) return 'trigger';
  if (field.startsWith('definition.conditions')) return 'conditions';
  if (!field.startsWith('definition.actions.')) return null;
  const path: ActionPath = [];
  const parts = field.slice('definition.actions.'.length).split('.');
  for (let i = 0; i < parts.length; i++) {
    const n = Number(parts[i]);
    if (!Number.isInteger(n)) break;
    path.push(n);
    const branch = parts[i + 1];
    if (branch !== 'then' && branch !== 'else') break;
    path.push(branch);
    i++;
  }
  // Erreur sur une branche entière (`….then`) : nœud du « Si ».
  if (typeof path.at(-1) !== 'number') path.pop();
  return path.length > 0 ? nodeId(path) : null;
}

// --- Dernière exécution ------------------------------------------------------

export type NodeRunState = 'ok' | 'failed' | 'blocked' | 'skipped';

export interface RunTrace {
  states: Map<string, NodeRunState>;
  /** Branche suivie par chaque « Si » exécuté. */
  branches: Map<string, Branch>;
}

interface ActionResult {
  action?: string;
  status?: string;
  branch?: Branch;
  actions?: ActionResult[];
}

/**
 * Nœuds parcourus lors d'une exécution, d'après son compte rendu. Le parcours
 * s'arrête dès qu'un résultat ne correspond plus à la définition (règle
 * modifiée depuis).
 */
export function traceRun(def: AutomationDefinition, run: AutomationRun | undefined): RunTrace | null {
  const result = run?.result as { conditions?: { ok?: boolean }[]; actions?: ActionResult[] } | null | undefined;
  if (!run || !result) return null;
  const states = new Map<string, NodeRunState>([['trigger', 'ok']]);
  const branches = new Map<string, Branch>();
  const conditions = result.conditions ?? [];
  if (def.conditions.length > 0) {
    const met = conditions.length === def.conditions.length && conditions.every((c) => c.ok);
    states.set('conditions', met ? 'ok' : 'skipped');
    if (!met) return { states, branches };
  }
  const walk = (actions: Action[], results: ActionResult[], list: ActionPath): void => {
    for (const [i, r] of results.entries()) {
      const action = actions[i];
      if (!action || r.action !== action.type) return;
      const path = [...list, i];
      states.set(nodeId(path), r.status === 'failed' ? 'failed' : r.status === 'blocked' ? 'blocked' : 'ok');
      if (action.type === 'if' && r.branch) {
        branches.set(nodeId(path), r.branch);
        walk(action[r.branch], r.actions ?? [], [...path, r.branch]);
      }
    }
  };
  walk(def.actions, result.actions ?? [], []);
  return { states, branches };
}

/** Liaison empruntée lors de l'exécution. */
export function edgeTaken(edge: FlowEdge, trace: RunTrace | null): boolean {
  if (!trace || !trace.states.has(edge.source) || !trace.states.has(edge.target)) return false;
  return edge.port === 'out' || trace.branches.get(edge.source) === edge.port;
}
