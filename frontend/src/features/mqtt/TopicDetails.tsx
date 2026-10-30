import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ChevronRight, Copy, Eraser, GitCompare, Send } from 'lucide-react';
import { useMemo, useState } from 'react';
import { CartesianGrid, Line, LineChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { ErrorState, LoadingState } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Select } from '@/components/ui/form';
import { useChartTheme } from '@/features/charts/useChartTheme';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { formatDateTime, formatNumber, kindLabel } from '@/lib/format';
import {
  clockTime,
  diffLines,
  formatBytes,
  numericSeries,
  payloadKindLabels,
  prettyPayload,
  tokenizeJson,
  type JsonTokenKind,
  type TopicNode,
} from '@/lib/mqtt';
import type { BindingResult, MessageSample, TopicDetail } from '@/types/api';

const resultTone = { ok: 'good', ignored: 'neutral', error: 'critical' } as const;
const resultLabel = { ok: 'Interprété', ignored: 'Ignoré', error: 'Invalide' } as const;

/** Détail d'un niveau de l'arbre ; à monter avec `key={node.path}` pour repartir de zéro. */
export function TopicDetails({
  node,
  publishEnabled,
  onSelectPath,
  onPublishHere,
}: {
  node: TopicNode;
  publishEnabled: boolean;
  onSelectPath: (path: string) => void;
  onPublishHere: (topic: string, payload: string) => void;
}) {
  const summary = node.topic;
  const detail = useQuery({
    queryKey: keys.explorerTopic(node.path, summary?.rev ?? 0),
    queryFn: () => api.explorerTopic(node.path),
    enabled: summary !== null,
    placeholderData: (previous) => previous,
  });

  return (
    <Card>
      <CardBody className="flex flex-col gap-4">
        <TopicPath path={node.path} onSelectPath={onSelectPath} />
        {summary === null ? (
          <div className="flex flex-col items-start gap-3 text-sm text-ink-2">
            <p>
              Aucun message publié sur ce niveau exact. Sous-arbre : {node.topicCount} topic{node.topicCount > 1 ? 's' : ''}, {node.messageCount} message
              {node.messageCount > 1 ? 's' : ''}.
            </p>
            <Button size="sm" onClick={() => onPublishHere(node.path, '')}>
              <Send className="size-3.5" aria-hidden /> Publier sur ce topic
            </Button>
          </div>
        ) : detail.isError ? (
          <ErrorState error={detail.error} onRetry={() => void detail.refetch()} />
        ) : !detail.data ? (
          <LoadingState rows={2} />
        ) : (
          <MessageView detail={detail.data} publishEnabled={publishEnabled} onPublishHere={onPublishHere} />
        )}
      </CardBody>
    </Card>
  );
}

function TopicPath({ path, onSelectPath }: { path: string; onSelectPath: (path: string) => void }) {
  const { push } = useToast();
  const segments = path.split('/');
  return (
    <div className="flex items-start justify-between gap-2">
      <nav aria-label="Niveaux du topic" className="min-w-0">
        <ol className="flex flex-wrap items-center gap-0.5 font-mono text-sm">
          {segments.map((segment, i) => {
            const prefix = segments.slice(0, i + 1).join('/');
            const last = i === segments.length - 1;
            return (
              <li key={prefix} className="flex items-center gap-0.5">
                {i > 0 && <ChevronRight className="size-3.5 text-muted" aria-hidden />}
                {last ? (
                  <span className="font-semibold break-all text-ink" aria-current="page">
                    {segment || '(vide)'}
                  </span>
                ) : (
                  <button type="button" onClick={() => onSelectPath(prefix)} className="break-all text-accent hover:underline">
                    {segment || '(vide)'}
                  </button>
                )}
              </li>
            );
          })}
        </ol>
      </nav>
      <Button size="sm" variant="ghost" onClick={() => void navigator.clipboard?.writeText(path).then(() => push({ title: 'Topic copié', tone: 'info' }))}>
        <Copy className="size-3.5" aria-hidden /> Copier
      </Button>
    </div>
  );
}

function MessageView({ detail, publishEnabled, onPublishHere }: { detail: TopicDetail; publishEnabled: boolean; onPublishHere: (topic: string, payload: string) => void }) {
  const { push } = useToast();
  const qc = useQueryClient();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [raw, setRaw] = useState(false);
  const [compare, setCompare] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const history = detail.history;
  const found = selectedId === null ? 0 : history.findIndex((s) => s.id === selectedId);
  const index = Math.max(0, found);
  const current = history[index] ?? detail.last;
  const previous = history[index + 1];
  const last = detail.last;

  const clear = useMutation({
    mutationFn: () => api.publishMqtt({ topic: detail.topic, payload: '', qos: 1, retain: true }),
    onSuccess: () => {
      setConfirmClear(false);
      push({ title: 'Message retenu effacé', message: detail.topic, tone: 'success' });
      void qc.invalidateQueries({ queryKey: keys.explorerTopics });
    },
    onError: (err) => {
      setConfirmClear(false);
      push({ title: 'Effacement impossible', message: errorMessage(err), tone: 'error' });
    },
  });

  return (
    <>
      <div className="flex flex-wrap items-center gap-1.5 text-xs">
        <Badge>{payloadKindLabels[current.payload_kind]}</Badge>
        {current.retained && <Badge tone="warning">retenu</Badge>}
        <Badge>QoS {current.qos}</Badge>
        <Badge>{formatBytes(current.payload_size)}</Badge>
        <span className="text-ink-2">
          {index === 0 ? (
            <>
              Reçu <TimeAgo iso={current.received_at} />
            </>
          ) : (
            `Message du ${formatDateTime(current.received_at)}`
          )}{' '}
          · {detail.message_count} message{detail.message_count > 1 ? 's' : ''} depuis le {formatDateTime(detail.first_seen)}
        </span>
      </div>

      <section aria-labelledby="mqtt-value-title" className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 id="mqtt-value-title" className="text-sm font-semibold text-ink">
            {index === 0 ? 'Valeur' : 'Valeur (message précédent)'}
          </h3>
          <div className="flex flex-wrap gap-1">
            {current.payload_kind === 'json' && (
              <Button size="sm" variant="ghost" onClick={() => setRaw((r) => !r)} aria-pressed={raw}>
                {raw ? 'Formaté' : 'Brut'}
              </Button>
            )}
            <Button size="sm" variant="ghost" onClick={() => setCompare((c) => !c)} aria-pressed={compare} disabled={!previous}>
              <GitCompare className="size-3.5" aria-hidden /> Comparer au précédent
            </Button>
            <Button size="sm" variant="ghost" onClick={() => void navigator.clipboard?.writeText(current.payload_preview).then(() => push({ title: 'Valeur copiée', tone: 'info' }))}>
              <Copy className="size-3.5" aria-hidden /> Copier
            </Button>
          </div>
        </div>
        <pre className="max-h-96 overflow-auto rounded-lg bg-surface-2 p-3 font-mono text-xs break-all whitespace-pre-wrap text-ink">
          {compare && previous ? <Diff before={previous} after={current} /> : raw ? current.payload_preview || '(vide)' : <Payload sample={current} />}
        </pre>
        {current.truncated && <p className="text-xs text-muted">Aperçu tronqué : le message complet fait {formatBytes(current.payload_size)}.</p>}
        <div className="flex flex-wrap gap-2">
          <Button size="sm" onClick={() => onPublishHere(detail.topic, current.payload_kind === 'json' ? prettyPayload(current.payload_preview, 'json') : current.payload_preview)}>
            <Send className="size-3.5" aria-hidden /> Republier cette valeur
          </Button>
          {last.retained && last.payload_kind !== 'empty' && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => setConfirmClear(true)}
              disabled={!publishEnabled}
              title={publishEnabled ? undefined : 'Publication désactivée (Configuration › Sécurité)'}
            >
              <Eraser className="size-3.5" aria-hidden /> Effacer le message retenu
            </Button>
          )}
        </div>
      </section>

      <History history={history} total={detail.message_count} selectedIndex={index} onSelect={(sample, i) => setSelectedId(i === 0 ? null : sample.id)} />
      <NumericChart detail={detail} />
      <Interpretation results={last.results} suggestions={last.suggestions} />

      <ConfirmDialog
        open={confirmClear}
        onOpenChange={setConfirmClear}
        title="Effacer le message retenu ?"
        description={`Un message vide et retenu est publié sur « ${detail.topic} » : le broker ne transmettra plus l'ancienne valeur aux nouveaux abonnés.`}
        confirmLabel="Effacer"
        loading={clear.isPending}
        onConfirm={() => clear.mutate()}
      />
    </>
  );
}

const tokenClass: Record<JsonTokenKind, string> = {
  key: 'text-accent-ink',
  string: 'text-ink',
  number: 'font-semibold text-ink',
  literal: 'font-semibold text-ink-2',
  plain: 'text-ink-2',
};

function Payload({ sample }: { sample: MessageSample }) {
  if (sample.payload_preview === '') return <em className="text-muted">(vide)</em>;
  if (sample.payload_kind !== 'json') return <>{sample.payload_preview}</>;
  return (
    <>
      {tokenizeJson(prettyPayload(sample.payload_preview, 'json')).map((token, i) => (
        <span key={i} className={tokenClass[token.kind]}>
          {token.text}
        </span>
      ))}
    </>
  );
}

function Diff({ before, after }: { before: MessageSample; after: MessageSample }) {
  const lines = diffLines(prettyPayload(before.payload_preview, before.payload_kind), prettyPayload(after.payload_preview, after.payload_kind));
  if (lines.every((l) => l.kind === 'same')) {
    return (
      <>
        <em className="text-muted">Identique au message précédent.</em>
        {'\n'}
        {after.payload_preview}
      </>
    );
  }
  return (
    <>
      {lines.map((line, i) => (
        <span key={i} className={cn('block', line.kind === 'added' && 'bg-good-soft', line.kind === 'removed' && 'bg-critical-soft')}>
          <span aria-hidden className="select-none text-muted">
            {line.kind === 'added' ? '+ ' : line.kind === 'removed' ? '− ' : '  '}
          </span>
          {line.kind !== 'same' && <span className="sr-only">{line.kind === 'added' ? 'ajouté : ' : 'retiré : '}</span>}
          {line.text}
        </span>
      ))}
    </>
  );
}

function History({ history, total, selectedIndex, onSelect }: { history: MessageSample[]; total: number; selectedIndex: number; onSelect: (sample: MessageSample, index: number) => void }) {
  return (
    <section aria-labelledby="mqtt-history-title" className="flex flex-col gap-2">
      <h3 id="mqtt-history-title" className="text-sm font-semibold text-ink">
        Historique{' '}
        <span className="font-normal text-ink-2">
          ({history.length} dernier{history.length > 1 ? 's' : ''} message{history.length > 1 ? 's' : ''} conservé{history.length > 1 ? 's' : ''} sur {total})
        </span>
      </h3>
      <ol className="max-h-56 divide-y divide-line overflow-auto rounded-lg border border-line">
        {history.map((sample, i) => (
          <li key={sample.id}>
            <button
              type="button"
              onClick={() => onSelect(sample, i)}
              aria-pressed={i === selectedIndex}
              className={cn('flex w-full items-baseline gap-3 px-3 py-1.5 text-left text-xs hover:bg-surface-2', i === selectedIndex && 'bg-accent-soft')}
            >
              <time dateTime={sample.received_at} title={formatDateTime(sample.received_at)} className="shrink-0 text-ink-2 tabular">
                {clockTime(sample.received_at)}
              </time>
              <span className="min-w-0 flex-1 truncate font-mono text-ink">{sample.payload_preview || '(vide)'}</span>
              {sample.retained && <span className="shrink-0 text-muted">retenu</span>}
            </button>
          </li>
        ))}
      </ol>
    </section>
  );
}

function NumericChart({ detail }: { detail: TopicDetail }) {
  const theme = useChartTheme();
  const fields = useMemo(() => {
    if (detail.last.payload_kind === 'number') return [{ path: null, label: 'Valeur' }];
    return detail.last.suggestions.map((s) => ({ path: s.path, label: s.suggested_kind ? `${s.path} (${kindLabel(s.suggested_kind)})` : s.path }));
  }, [detail.last]);
  // Par défaut, le premier champ dont la valeur varie (sinon une mesure reconnue).
  const preferred = useMemo(() => {
    const varies = (path: string | null) => new Set(numericSeries(detail.history, path).map((p) => p.value)).size > 1;
    return fields.find((f) => varies(f.path)) ?? fields.find((f) => detail.last.suggestions.some((s) => s.path === f.path && s.suggested_kind)) ?? fields[0];
  }, [fields, detail.history, detail.last]);
  const [field, setField] = useState<string | null | undefined>(undefined);
  const active = field === undefined ? preferred : (fields.find((f) => f.path === field) ?? preferred);
  const points = useMemo(() => (active ? numericSeries(detail.history, active.path) : []), [detail.history, active]);
  if (!active) return null;
  return (
    <section aria-labelledby="mqtt-chart-title" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 id="mqtt-chart-title" className="text-sm font-semibold text-ink">
          Graphique
        </h3>
        {fields.length > 1 && (
          <Select aria-label="Champ à représenter" value={active.path ?? ''} onChange={(e) => setField(e.target.value)} className="h-8 max-w-xs font-mono text-xs">
            {fields.map((f) => (
              <option key={f.path ?? ''} value={f.path ?? ''}>
                {f.label}
              </option>
            ))}
          </Select>
        )}
      </div>
      {points.length < 2 ? (
        <p className="text-xs text-muted">Le graphique apparaît à partir de deux valeurs numériques dans l'historique.</p>
      ) : (
        <div className="h-40" role="img" aria-label={`Évolution de ${active.label} sur les ${points.length} derniers messages`}>
          <ResponsiveContainer width="100%" height="100%">
            <LineChart data={points} margin={{ top: 8, right: 8, bottom: 0, left: 0 }}>
              <CartesianGrid stroke={theme.grid} strokeDasharray="3 3" vertical={false} />
              <XAxis
                dataKey="t"
                type="number"
                scale="time"
                domain={['dataMin', 'dataMax']}
                tickFormatter={(t: number) => clockTime(new Date(t).toISOString())}
                stroke={theme.axis}
                fontSize={11}
                minTickGap={24}
              />
              <YAxis width={48} stroke={theme.axis} fontSize={11} domain={['auto', 'auto']} tickFormatter={(v: number) => formatNumber(v, 2)} />
              <Tooltip
                labelFormatter={(t) => formatDateTime(new Date(Number(t)).toISOString())}
                formatter={(v) => [formatNumber(Number(v), 2), active.label]}
                contentStyle={{ background: theme.surface, borderColor: theme.grid, color: theme.ink, fontSize: 12 }}
              />
              <Line type="monotone" dataKey="value" stroke={theme.series[0]} strokeWidth={2} dot={{ r: 2 }} isAnimationActive={false} />
            </LineChart>
          </ResponsiveContainer>
        </div>
      )}
    </section>
  );
}

function Interpretation({ results, suggestions }: { results: BindingResult[]; suggestions: TopicDetail['last']['suggestions'] }) {
  const { push } = useToast();
  const copy = (text: string) => void navigator.clipboard?.writeText(text).then(() => push({ title: 'Copié', tone: 'info' }));
  return (
    <section aria-labelledby="mqtt-interpretation-title" className="flex flex-col gap-2 text-sm">
      <h3 id="mqtt-interpretation-title" className="text-sm font-semibold text-ink">
        Interprétation par le tableau de bord
      </h3>
      {results.length === 0 ? (
        <p className="text-ink-2">Aucune liaison : ce topic n'alimente aucun équipement.</p>
      ) : (
        results.map((r, i) => (
          <div key={i} className="rounded-lg border border-line p-3">
            <p className="flex flex-wrap items-center gap-2 font-medium text-ink">
              {r.device_name} <Badge tone={resultTone[r.status]}>{resultLabel[r.status]}</Badge>
            </p>
            {r.values.map((v) => (
              <p key={v.kind} className="text-ink-2">
                {kindLabel(v.kind)} = <strong className="text-ink">{formatNumber(v.value, 2)} {v.unit}</strong>
                {v.source_path && ` (champ ${v.source_path})`}
              </p>
            ))}
            {r.timestamp_source && (
              <p className="text-xs text-muted">
                Horodatage : {r.timestamp_source === 'payload' ? 'message' : r.timestamp_source === 'reception' ? 'réception' : 'retenu, date inconnue (non historisé)'}
              </p>
            )}
            {r.message && <p className={r.status === 'error' ? 'text-critical' : 'text-ink-2'}>{r.message}</p>}
          </div>
        ))
      )}
      {suggestions.length > 0 && (
        <div>
          <p className="mb-1 text-xs text-ink-2">Champs numériques détectés (à utiliser dans un décodage JSON, cliquer pour copier) :</p>
          <ul className="flex flex-wrap gap-1.5">
            {suggestions.map((s) => (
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
    </section>
  );
}
