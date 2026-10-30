import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ChevronsDownUp, ChevronsUpDown, Eraser, Pause, Play, Search } from 'lucide-react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminNotice } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { StatusBadge, mqttStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody } from '@/components/ui/card';
import { Input } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { PublishCard, type PublishDraft } from '@/features/mqtt/PublishCard';
import { TopicDetails } from '@/features/mqtt/TopicDetails';
import { TopicTree } from '@/features/mqtt/TopicTree';
import { useAuth } from '@/hooks/useAuth';
import { ancestorPaths, branchPaths, buildTopicTree, filterTopics, findNode, mergeExplorer, type ExplorerState, type TopicNode } from '@/lib/mqtt';

const POLL_MS = 2000;
/** Le serveur garde l'écoute de `#` 30 s : renouvelée bien avant. */
const LISTEN_RENEW_MS = 10_000;

export function MqttExplorerPage() {
  const { isAdmin } = useAuth();
  const qc = useQueryClient();
  const [paused, setPaused] = useState(false);
  const [listenAll, setListenAll] = useState(true);
  const [search, setSearch] = useState('');
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [selected, setSelected] = useState<string | null>(null);
  const [draft, setDraft] = useState<PublishDraft>({ topic: '', payload: '' });
  const detailsRef = useRef<HTMLDivElement>(null);
  const payloadRef = useRef<HTMLTextAreaElement>(null);

  // Requêtes incrémentales : seuls les topics modifiés depuis la dernière révision.
  const explorer = useQuery({
    queryKey: keys.explorerTopics,
    queryFn: async () => {
      const previous = qc.getQueryData<ExplorerState>(keys.explorerTopics);
      return mergeExplorer(previous, await api.explorerTopics(previous?.rev ?? null));
    },
    enabled: isAdmin,
    refetchInterval: paused ? false : POLL_MS,
    structuralSharing: false,
  });

  useEffect(() => {
    if (!isAdmin || !listenAll) return;
    const renew = () => void api.setExplorerListening(true).catch(() => undefined);
    renew();
    const id = window.setInterval(renew, LISTEN_RENEW_MS);
    return () => window.clearInterval(id);
  }, [isAdmin, listenAll]);

  const clear = useMutation({
    mutationFn: api.clearDiagnostics,
    onSuccess: () => {
      setSelected(null);
      void qc.invalidateQueries({ queryKey: keys.explorerTopics });
    },
  });

  const topics = explorer.data?.topics;
  const fullTree = useMemo(() => buildTopicTree(topics?.values() ?? []), [topics]);
  const searching = search.trim() !== '';
  const tree = useMemo(() => (searching ? buildTopicTree(filterTopics(topics?.values() ?? [], search)) : fullTree), [fullTree, topics, search, searching]);
  const selectedNode = selected === null ? null : findNode(fullTree, selected);

  if (!isAdmin) {
    return (
      <>
        <PageHeader title="Explorateur MQTT" />
        <AdminNotice />
      </>
    );
  }

  const select = (path: string) => {
    setSelected(path);
    setDraft((d) => ({ ...d, topic: path }));
    setExpanded((prev) => new Set([...prev, ...ancestorPaths(path), path]));
    if (window.matchMedia?.('(max-width: 1023px)').matches) detailsRef.current?.scrollIntoView?.({ behavior: 'smooth', block: 'start' });
  };

  const toggle = (path: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });

  const publishHere = (topic: string, payload: string) => {
    setDraft({ topic, payload });
    payloadRef.current?.scrollIntoView?.({ behavior: 'smooth', block: 'center' });
    payloadRef.current?.focus({ preventScroll: true });
  };

  const changeListening = (on: boolean) => {
    setListenAll(on);
    if (!on) void api.setExplorerListening(false).catch(() => undefined);
  };

  const data = explorer.data;
  return (
    <>
      <PageHeader
        title="Explorateur MQTT"
        description="Tous les topics du broker en direct : valeurs, historique, comparaison, graphique, interprétation et publication. Données en mémoire, valeurs sensibles masquées."
        actions={
          <>
            <Button size="sm" onClick={() => setPaused((p) => !p)} aria-pressed={paused}>
              {paused ? <Play className="size-4" aria-hidden /> : <Pause className="size-4" aria-hidden />}
              {paused ? 'Reprendre' : 'Pause'}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => clear.mutate()} loading={clear.isPending}>
              <Eraser className="size-4" aria-hidden /> Vider
            </Button>
          </>
        }
      />
      {explorer.isLoading && <LoadingState />}
      {explorer.isError && !data && <ErrorState error={explorer.error} onRetry={() => void explorer.refetch()} />}
      {data && (
        <>
          <StatusBar data={data} listenAll={listenAll} onListenChange={changeListening} paused={paused} />
          {explorer.isError && (
            <p role="status" className="mb-4 rounded-lg bg-warning-soft px-3 py-2 text-sm text-ink">
              Mise à jour impossible ({errorMessage(explorer.error)}) : nouvel essai automatique.
            </p>
          )}
          <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,5fr)_minmax(0,7fr)]">
            <Card className="flex max-h-[60dvh] min-h-64 flex-col lg:sticky lg:top-4 lg:max-h-[calc(100dvh-2rem)]">
              <div className="flex items-center gap-1 border-b border-line p-2">
                <div className="relative min-w-0 flex-1">
                  <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted" aria-hidden />
                  <Input aria-label="Rechercher un topic ou une valeur" placeholder="Rechercher (topic ou valeur)" value={search} onChange={(e) => setSearch(e.target.value)} className="h-9 pl-8" />
                </div>
                <Button size="icon" variant="ghost" aria-label="Tout déplier" title="Tout déplier" onClick={() => setExpanded(new Set(branchPaths(fullTree)))} disabled={searching}>
                  <ChevronsUpDown className="size-4" aria-hidden />
                </Button>
                <Button size="icon" variant="ghost" aria-label="Tout replier" title="Tout replier" onClick={() => setExpanded(new Set())} disabled={searching}>
                  <ChevronsDownUp className="size-4" aria-hidden />
                </Button>
              </div>
              <div className="min-h-0 flex-1 overflow-auto p-2">
                {tree.children.length === 0 ? (
                  <EmptyState
                    title={searching ? 'Aucun topic ne correspond à la recherche.' : 'Aucun topic observé pour le moment.'}
                    description={searching ? undefined : 'Vérifiez la connexion au broker ; les messages retenus apparaissent dès l’abonnement à tous les topics.'}
                  />
                ) : (
                  <TopicTree root={tree} expanded={expanded} expandAll={searching} selected={selected} onToggle={toggle} onSelect={(node: TopicNode) => select(node.path)} />
                )}
              </div>
            </Card>
            <div ref={detailsRef} className="flex min-w-0 scroll-mt-4 flex-col gap-4">
              {selectedNode ? (
                <TopicDetails key={selectedNode.path} node={selectedNode} publishEnabled={data.publish_enabled} onSelectPath={select} onPublishHere={publishHere} />
              ) : (
                <Card>
                  <CardBody>
                    <EmptyState title="Sélectionnez un topic" description="Sa valeur, son historique et l'interprétation qu'en fait le tableau de bord s'affichent ici." />
                  </CardBody>
                </Card>
              )}
              <PublishCard draft={draft} onChange={setDraft} enabled={data.publish_enabled} payloadRef={payloadRef} />
            </div>
          </div>
        </>
      )}
    </>
  );
}

function StatusBar({ data, listenAll, onListenChange, paused }: { data: ExplorerState; listenAll: boolean; onListenChange: (on: boolean) => void; paused: boolean }) {
  const { status } = data;
  const listening = data.listening_until !== null;
  return (
    <Card className="mb-4">
      <CardBody className="flex flex-col gap-3 text-sm lg:flex-row lg:items-start lg:justify-between">
        <div className="flex min-w-0 flex-col gap-1">
          <div className="flex flex-wrap items-center gap-2">
            <StatusBadge def={mqttStatus(status.state)} />
            <span className="text-ink-2">{status.broker ?? 'broker non configuré'}</span>
            <span className="text-ink-2">
              {data.topics.size} topic{data.topics.size > 1 ? 's' : ''} · {data.total_recorded} message{data.total_recorded > 1 ? 's' : ''} observé{data.total_recorded > 1 ? 's' : ''} depuis le démarrage
            </span>
            {paused && <Badge tone="warning">affichage en pause</Badge>}
          </div>
          {status.detail && <p className="text-ink">{status.detail}</p>}
          <details className="text-xs text-muted">
            <summary className="cursor-pointer">Abonnements ({status.subscriptions.length})</summary>
            <p className="mt-1 font-mono break-all">{status.subscriptions.join(', ') || 'aucun'}</p>
          </details>
        </div>
        <div className="shrink-0 lg:max-w-xs">
          <Switch
            checked={listenAll}
            onCheckedChange={onListenChange}
            label="Écouter tous les topics (#)"
            description={
              listening
                ? 'Abonnement à # et $SYS/# actif tant que cette page reste ouverte.'
                : listenAll
                  ? 'Activation de l’écoute…'
                  : 'Seuls les topics suivis par le tableau de bord sont reçus.'
            }
          />
        </div>
      </CardBody>
    </Card>
  );
}
