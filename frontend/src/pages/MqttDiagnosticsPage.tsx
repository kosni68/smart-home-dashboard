import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ChevronDown, ChevronRight, Copy, Eraser, Pause, Play } from 'lucide-react';
import { useState } from 'react';
import { api, keys } from '@/api/endpoints';
import { AdminNotice } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { StatusBadge, TimeAgo, mqttStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody } from '@/components/ui/card';
import { Input } from '@/components/ui/form';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { formatDateTime, formatNumber, kindLabel } from '@/lib/format';
import type { DiagnosticEntry } from '@/types/api';

const resultTone = { ok: 'good', ignored: 'neutral', error: 'critical' } as const;
const resultLabel = { ok: 'Interprété', ignored: 'Ignoré', error: 'Invalide' } as const;

export function MqttDiagnosticsPage() {
  const { isAdmin } = useAuth();
  const qc = useQueryClient();
  const [filter, setFilter] = useState('');
  const [live, setLive] = useState(true);
  const diag = useQuery({
    queryKey: keys.diagnostics(filter),
    queryFn: () => api.diagnostics(filter),
    enabled: isAdmin,
    refetchInterval: live ? 3000 : false,
  });
  const clear = useMutation({ mutationFn: api.clearDiagnostics, onSuccess: () => void qc.invalidateQueries({ queryKey: keys.diagnosticsAll }) });

  if (!isAdmin) {
    return (
      <>
        <PageHeader title="Diagnostic MQTT" />
        <AdminNotice />
      </>
    );
  }

  return (
    <>
      <PageHeader
        title="Diagnostic MQTT"
        description="Messages reçus (mémoire, non enregistrés) avec le résultat de leur interprétation. Les valeurs sensibles sont masquées."
        actions={
          <>
            <Button size="sm" onClick={() => setLive((l) => !l)} aria-pressed={live}>
              {live ? <Pause className="size-4" aria-hidden /> : <Play className="size-4" aria-hidden />}
              {live ? 'Pause' : 'Reprendre'}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => clear.mutate()} loading={clear.isPending}>
              <Eraser className="size-4" aria-hidden /> Vider
            </Button>
          </>
        }
      />
      {diag.data && (
        <Card className="mb-4">
          <CardBody className="flex flex-col gap-2 text-sm">
            <div className="flex flex-wrap items-center gap-2">
              <StatusBadge def={mqttStatus(diag.data.status.state)} />
              <span className="text-ink-2">{diag.data.status.broker ?? 'broker non configuré'}</span>
              <span className="text-ink-2">· {diag.data.total_recorded} message(s) observé(s) depuis le démarrage</span>
            </div>
            {diag.data.status.detail && <p className="text-ink">{diag.data.status.detail}</p>}
            <p className="text-xs break-all text-muted">Abonnements : {diag.data.status.subscriptions.join(', ') || 'aucun'}</p>
          </CardBody>
        </Card>
      )}
      <Input aria-label="Filtrer par topic" value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filtrer par topic (ex. : salon)" className="mb-4 max-w-md" />
      {diag.isLoading && <LoadingState />}
      {diag.isError && <ErrorState error={diag.error} onRetry={() => void diag.refetch()} />}
      {diag.data && (
        <Tabs defaultValue="topics">
          <TabsList>
            <TabsTrigger value="topics">Par topic ({diag.data.topics.length})</TabsTrigger>
            <TabsTrigger value="recent">Flux récent ({diag.data.recent.length})</TabsTrigger>
          </TabsList>
          <TabsContent value="topics">
            <EntryList entries={diag.data.topics} empty="Aucun topic observé. Vérifiez la connexion au broker et les abonnements." />
          </TabsContent>
          <TabsContent value="recent">
            <EntryList entries={diag.data.recent} empty="Aucun message reçu." />
          </TabsContent>
        </Tabs>
      )}
    </>
  );
}

function EntryList({ entries, empty }: { entries: DiagnosticEntry[]; empty: string }) {
  if (entries.length === 0) return <EmptyState title={empty} />;
  return (
    <div className="flex flex-col gap-2">
      {entries.map((e) => (
        <Entry key={`${e.id}-${e.topic}`} entry={e} />
      ))}
    </div>
  );
}

function Entry({ entry }: { entry: DiagnosticEntry }) {
  const [open, setOpen] = useState(false);
  const { push } = useToast();
  const copy = (text: string) => {
    void navigator.clipboard?.writeText(text).then(() => push({ title: 'Copié', tone: 'info' }));
  };
  return (
    <Card>
      <button type="button" onClick={() => setOpen((o) => !o)} className="flex w-full flex-col gap-1 px-4 py-3 text-left sm:flex-row sm:items-center sm:gap-3" aria-expanded={open}>
        {open ? <ChevronDown className="hidden size-4 shrink-0 text-muted sm:block" aria-hidden /> : <ChevronRight className="hidden size-4 shrink-0 text-muted sm:block" aria-hidden />}
        <code className="min-w-0 flex-1 text-sm break-all text-ink">{entry.topic}</code>
        <span className="flex flex-wrap items-center gap-1.5">
          <Badge>{entry.payload_kind}</Badge>
          {entry.retained && <Badge tone="warning">retenu</Badge>}
          {entry.results.length === 0 ? (
            <Badge tone="neutral">Aucune liaison</Badge>
          ) : (
            entry.results.map((r, i) => (
              <Badge key={i} tone={resultTone[r.status]}>
                {resultLabel[r.status]} · {r.device_name}
              </Badge>
            ))
          )}
          <span className="text-xs text-muted">
            <TimeAgo iso={entry.received_at} />
          </span>
        </span>
      </button>
      {open && (
        <div className="flex flex-col gap-3 border-t border-line px-4 py-3 text-sm">
          <div>
            <div className="mb-1 flex items-center justify-between">
              <span className="text-xs text-ink-2">
                Payload ({entry.payload_size} octets, QoS {entry.qos}, reçu le {formatDateTime(entry.received_at)}){entry.truncated && ' — tronqué'}
              </span>
              <Button size="sm" variant="ghost" onClick={() => copy(entry.payload_preview)}>
                <Copy className="size-3.5" aria-hidden /> Copier
              </Button>
            </div>
            <pre className="max-h-64 overflow-auto rounded-lg bg-surface-2 p-3 font-mono text-xs break-all whitespace-pre-wrap text-ink">{entry.payload_preview || '(vide)'}</pre>
          </div>
          {entry.results.map((r, i) => (
            <div key={i} className="rounded-lg border border-line p-3">
              <p className="font-medium text-ink">
                {r.device_name} — {resultLabel[r.status]}
              </p>
              {r.values.map((v) => (
                <p key={v.kind} className="text-ink-2">
                  {kindLabel(v.kind)} = <strong className="text-ink">{formatNumber(v.value, 2)} {v.unit}</strong>
                  {v.source_path && ` (champ ${v.source_path})`}
                </p>
              ))}
              {r.timestamp_source && <p className="text-xs text-muted">Horodatage : {r.timestamp_source === 'payload' ? 'message' : r.timestamp_source === 'reception' ? 'réception' : 'retenu, date inconnue (non historisé)'}</p>}
              {r.message && <p className={r.status === 'error' ? 'text-critical' : 'text-ink-2'}>{r.message}</p>}
            </div>
          ))}
          {entry.suggestions.length > 0 && (
            <div>
              <p className="mb-1 text-xs text-ink-2">Champs numériques détectés (à utiliser dans un décodage JSON) :</p>
              <ul className="flex flex-wrap gap-1.5">
                {entry.suggestions.map((s) => (
                  <li key={s.path}>
                    <button type="button" onClick={() => copy(s.path)} className="rounded-md border border-line px-2 py-1 font-mono text-xs text-ink hover:border-accent">
                      {s.path} = {s.value}
                      {s.suggested_kind && ` → ${s.suggested_kind}`}
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
    </Card>
  );
}
