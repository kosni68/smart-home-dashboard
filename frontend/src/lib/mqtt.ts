import type { ExplorerTopicsResponse, MessageSample, PayloadKind, TopicSummary } from '@/types/api';

/** État cumulé de l'explorateur : topics connus et dernière réponse du serveur. */
export interface ExplorerState {
  status: ExplorerTopicsResponse['status'];
  listening_until: string | null;
  publish_enabled: boolean;
  rev: number;
  total_recorded: number;
  topics: Map<string, TopicSummary>;
}

/** Applique une réponse (liste complète ou topics modifiés) à l'état connu. */
export function mergeExplorer(prev: ExplorerState | undefined, res: ExplorerTopicsResponse): ExplorerState {
  let topics: Map<string, TopicSummary>;
  if (res.full || !prev) {
    topics = new Map(res.topics.map((t) => [t.topic, t]));
  } else if (res.topics.length === 0) {
    // Rien de nouveau : même référence, l'arbre n'est pas recalculé.
    topics = prev.topics;
  } else {
    topics = new Map(prev.topics);
    for (const t of res.topics) topics.set(t.topic, t);
  }
  return {
    status: res.status,
    listening_until: res.listening_until,
    publish_enabled: res.publish_enabled,
    rev: res.rev,
    total_recorded: res.total_recorded,
    topics,
  };
}

/** Niveau de l'arbre des topics. */
export interface TopicNode {
  /** Segment du topic (entre deux « / »). */
  name: string;
  /** Topic complet jusqu'à ce niveau. */
  path: string;
  /** Dernier message publié sur ce topic exact, s'il y en a un. */
  topic: TopicSummary | null;
  children: TopicNode[];
  /** Topics porteurs d'un message dans ce sous-arbre (lui compris). */
  topicCount: number;
  messageCount: number;
  /** Révision la plus récente du sous-arbre (mise en évidence des changements). */
  rev: number;
}

interface Draft {
  name: string;
  path: string;
  topic: TopicSummary | null;
  children: Map<string, Draft>;
}

const collator = new Intl.Collator('fr', { numeric: true, sensitivity: 'base' });

export function buildTopicTree(topics: Iterable<TopicSummary>): TopicNode {
  const root: Draft = { name: '', path: '', topic: null, children: new Map() };
  for (const summary of topics) {
    const segments = summary.topic.split('/');
    let node = root;
    segments.forEach((segment, i) => {
      let child = node.children.get(segment);
      if (!child) {
        child = { name: segment, path: segments.slice(0, i + 1).join('/'), topic: null, children: new Map() };
        node.children.set(segment, child);
      }
      node = child;
    });
    node.topic = summary;
  }
  return finish(root);
}

function finish(draft: Draft): TopicNode {
  const children = [...draft.children.values()].map(finish).sort((a, b) => collator.compare(a.name, b.name));
  let topicCount = draft.topic ? 1 : 0;
  let messageCount = draft.topic?.message_count ?? 0;
  let rev = draft.topic?.rev ?? 0;
  for (const child of children) {
    topicCount += child.topicCount;
    messageCount += child.messageCount;
    rev = Math.max(rev, child.rev);
  }
  return { name: draft.name, path: draft.path, topic: draft.topic, children, topicCount, messageCount, rev };
}

export function findNode(root: TopicNode, path: string): TopicNode | null {
  let node: TopicNode | undefined = root;
  for (const segment of path.split('/')) {
    node = node.children.find((c) => c.name === segment);
    if (!node) return null;
  }
  return node;
}

/** Niveaux parents d'un topic : `a/b/c` → `a`, `a/b`. */
export function ancestorPaths(path: string): string[] {
  const segments = path.split('/');
  return segments.slice(0, -1).map((_, i) => segments.slice(0, i + 1).join('/'));
}

/** Chemins de tous les niveaux ayant des enfants (« tout déplier »). */
export function branchPaths(root: TopicNode): string[] {
  const out: string[] = [];
  const walk = (node: TopicNode) => {
    for (const child of node.children) {
      if (child.children.length > 0) {
        out.push(child.path);
        walk(child);
      }
    }
  };
  walk(root);
  return out;
}

/** Recherche insensible à la casse dans le topic et le début de sa valeur. */
export function filterTopics(topics: Iterable<TopicSummary>, search: string): TopicSummary[] {
  const needle = search.trim().toLowerCase();
  const all = [...topics];
  if (!needle) return all;
  return all.filter((t) => t.topic.toLowerCase().includes(needle) || t.preview.toLowerCase().includes(needle));
}

export const payloadKindLabels: Record<PayloadKind, string> = {
  empty: 'vide',
  number: 'nombre',
  json: 'JSON',
  text: 'texte',
  binary: 'binaire',
};

/** JSON indenté quand c'est possible (un aperçu tronqué reste brut). */
export function prettyPayload(preview: string, kind: PayloadKind): string {
  if (kind !== 'json') return preview;
  try {
    return JSON.stringify(JSON.parse(preview), null, 2);
  } catch {
    return preview;
  }
}

export type JsonTokenKind = 'key' | 'string' | 'number' | 'literal' | 'plain';

/** Découpe un texte JSON pour la coloration syntaxique. */
export function tokenizeJson(text: string): { kind: JsonTokenKind; text: string }[] {
  const out: { kind: JsonTokenKind; text: string }[] = [];
  const re = /("(?:\\.|[^"\\])*")(\s*:)?|\b(?:true|false|null)\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g;
  let last = 0;
  for (const match of text.matchAll(re)) {
    const index = match.index;
    if (index > last) out.push({ kind: 'plain', text: text.slice(last, index) });
    const [token, quoted, colon] = match;
    if (quoted !== undefined) {
      out.push({ kind: colon ? 'key' : 'string', text: quoted });
      if (colon) out.push({ kind: 'plain', text: colon });
    } else {
      out.push({ kind: /^[tfn]/.test(token) ? 'literal' : 'number', text: token });
    }
    last = index + token.length;
  }
  if (last < text.length) out.push({ kind: 'plain', text: text.slice(last) });
  return out;
}

export interface DiffLine {
  kind: 'same' | 'added' | 'removed';
  text: string;
}

/** Différences ligne à ligne (plus longue sous-suite commune). */
export function diffLines(before: string, after: string): DiffLine[] {
  const a = before.split('\n');
  const b = after.split('\n');
  if (a.length * b.length > 250_000) {
    return [...a.map((text) => ({ kind: 'removed' as const, text })), ...b.map((text) => ({ kind: 'added' as const, text }))];
  }
  const width = b.length + 1;
  const lcs = new Uint32Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lcs[i * width + j] = a[i] === b[j] ? lcs[(i + 1) * width + j + 1]! + 1 : Math.max(lcs[(i + 1) * width + j]!, lcs[i * width + j + 1]!);
    }
  }
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      out.push({ kind: 'same', text: a[i]! });
      i++;
      j++;
    } else if (lcs[(i + 1) * width + j]! >= lcs[i * width + j + 1]!) {
      out.push({ kind: 'removed', text: a[i]! });
      i++;
    } else {
      out.push({ kind: 'added', text: b[j]! });
      j++;
    }
  }
  while (i < a.length) out.push({ kind: 'removed', text: a[i++]! });
  while (j < b.length) out.push({ kind: 'added', text: b[j++]! });
  return out;
}

/**
 * Valeur numérique d'un message : le payload lui-même (`path` nul) ou un
 * champ JSON désigné comme dans le décodage (`params.temp`, `0.value`).
 */
export function numericValue(sample: Pick<MessageSample, 'payload_kind' | 'payload_preview'>, path: string | null): number | null {
  if (path === null) {
    if (sample.payload_kind !== 'number') return null;
    const value = Number(sample.payload_preview);
    return Number.isFinite(value) ? value : null;
  }
  if (sample.payload_kind !== 'json') return null;
  let current: unknown;
  try {
    current = JSON.parse(sample.payload_preview);
  } catch {
    return null;
  }
  for (const segment of path.split('.')) {
    if (current === null || typeof current !== 'object') return null;
    current = (current as Record<string, unknown>)[segment];
  }
  return typeof current === 'number' && Number.isFinite(current) ? current : null;
}

/** Série chronologique d'un historique (reçu du plus récent au plus ancien). */
export function numericSeries(history: MessageSample[], path: string | null): { t: number; value: number }[] {
  const points: { t: number; value: number }[] = [];
  for (let i = history.length - 1; i >= 0; i--) {
    const sample = history[i]!;
    const value = numericValue(sample, path);
    if (value !== null) points.push({ t: Date.parse(sample.received_at), value });
  }
  return points;
}

/** Heure à la seconde près (messages rapprochés de l'historique). */
export function clockTime(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? '—' : d.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} o`;
  return `${(bytes / 1024).toLocaleString('fr-FR', { maximumFractionDigits: 1 })} Ko`;
}

/** Boucle locale (localhost, 127.x, ::1) : adresse que les modules du réseau ne peuvent pas joindre. */
export function isLoopbackHost(host: string): boolean {
  const h = host.trim().toLowerCase().replace(/^\[|\]$/g, '');
  return h === 'localhost' || h.endsWith('.localhost') || h === '::1' || h === '0.0.0.0' || /^127\./.test(h);
}

/**
 * Adresse du broker intégré à saisir dans les modules : celle configurée côté
 * serveur (IP LAN de la machine Docker), sinon celle ouverte dans le navigateur
 * si elle est joignable depuis le réseau, sinon `null` (inconnue).
 */
export function brokerHostForModules(configured: string | null | undefined, pageHost: string): string | null {
  if (configured?.trim()) return configured.trim();
  return pageHost && !isLoopbackHost(pageHost) ? pageHost : null;
}
