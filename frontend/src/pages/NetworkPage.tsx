import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Copy, ExternalLink, Radar, Square } from 'lucide-react';
import { useState, type FormEvent } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminNotice } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody } from '@/components/ui/card';
import { Field, FormError, Input } from '@/components/ui/form';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { formatNumber } from '@/lib/format';
import type { NetworkScan, ScannedHost } from '@/types/api';

/** Interface web de l'appareil, par ordre de préférence. */
const webPorts: [number, string][] = [
  [80, 'http'],
  [443, 'https'],
  [8123, 'http'],
  [8080, 'http'],
  [8443, 'https'],
];

function webUrl(host: ScannedHost): string | null {
  const found = webPorts.find(([port]) => host.open_ports.some((p) => p.port === port));
  if (!found) return null;
  const [port, scheme] = found;
  return port === 80 || port === 443 ? `${scheme}://${host.ip}/` : `${scheme}://${host.ip}:${port}/`;
}

function matches(host: ScannedHost, filter: string): boolean {
  const needle = filter.trim().toLowerCase();
  if (!needle) return true;
  return [
    host.ip,
    host.hostname,
    host.http_title,
    host.http_server,
    host.hint,
    host.known,
    host.device_name,
    host.model,
    host.mac,
    host.device_id,
    host.mqtt_prefix,
    ...host.open_ports.map((p) => `${p.service} ${p.port}`),
  ].some((v) => v?.toLowerCase().includes(needle));
}

/** Nom affiché : celui donné à l'appareil, à défaut son nom DNS ou le titre de sa page web. */
function hostName(host: ScannedHost): string | null {
  return host.device_name ?? host.hostname ?? host.http_title;
}

/** Détails sous le nom ; la page web n'est citée que si l'appareil n'a pas annoncé son modèle. */
function hostDetails(host: ScannedHost, name: string | null): string {
  return [
    host.model,
    host.hostname !== name && host.hostname,
    host.mac && `MAC ${host.mac}`,
    host.mqtt_prefix && `MQTT : ${host.mqtt_prefix}`,
    !host.model && host.http_title !== name && host.http_title,
    !host.model && host.http_server && `Serveur web : ${host.http_server}`,
  ]
    .filter(Boolean)
    .join(' · ');
}

export function NetworkPage() {
  const { isAdmin } = useAuth();
  const qc = useQueryClient();
  const { push } = useToast();
  const status = useQuery({
    queryKey: keys.networkScan,
    queryFn: api.networkScan,
    enabled: isAdmin,
    // Résultats publiés au fil du scan.
    refetchInterval: (q) => (q.state.data?.scan?.state === 'running' ? 1_000 : false),
  });
  const [target, setTarget] = useState<string | null>(null);
  const [filter, setFilter] = useState('');
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.networkScan });
  const start = useMutation({ mutationFn: api.startNetworkScan, onSuccess: refresh });
  const cancel = useMutation({
    mutationFn: api.cancelNetworkScan,
    onSuccess: refresh,
    onError: (e) => push({ title: 'Arrêt impossible', message: errorMessage(e), tone: 'error' }),
  });

  if (!isAdmin) {
    return (
      <>
        <PageHeader title="Scanner réseau" />
        <AdminNotice />
      </>
    );
  }

  const data = status.data;
  const scan = data?.scan ?? null;
  const running = scan?.state === 'running';
  const value = target ?? scan?.target ?? data?.suggestions[0] ?? '';
  const startError = start.error instanceof ApiError ? start.error : null;
  const fieldError = startError?.fieldMessage('target');
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (value.trim()) start.mutate(value.trim());
  };

  return (
    <>
      <PageHeader title="Scanner réseau" description="Appareils actifs du réseau local : nom, services ouverts et type probable." />
      {status.isLoading && <LoadingState rows={2} />}
      {status.isError && <ErrorState error={status.error} onRetry={() => void status.refetch()} />}
      {data && (
        <>
          <Card className="mb-4">
            <CardBody className="flex flex-col gap-3">
              <form onSubmit={submit} noValidate>
                <Field label="Adresses à analyser" error={fieldError}>
                  {(p) => (
                    <div className="flex flex-col gap-2 sm:flex-row">
                      <Input
                        {...p}
                        value={value}
                        onChange={(e) => setTarget(e.target.value)}
                        placeholder="192.168.1.0/24"
                        autoComplete="off"
                        spellCheck={false}
                        disabled={running}
                        className="font-mono sm:max-w-xs"
                      />
                      {running ? (
                        <Button variant="danger" onClick={() => cancel.mutate()} loading={cancel.isPending}>
                          <Square className="size-4" aria-hidden /> Arrêter
                        </Button>
                      ) : (
                        <Button type="submit" variant="primary" loading={start.isPending} disabled={!value.trim()}>
                          <Radar className="size-4" aria-hidden /> Scanner
                        </Button>
                      )}
                    </div>
                  )}
                </Field>
              </form>
              {data.suggestions.length > 0 && !running && (
                <div className="flex flex-wrap items-center gap-1.5 text-xs text-ink-2">
                  Suggestions :
                  {data.suggestions.map((s) => (
                    <button key={s} type="button" onClick={() => setTarget(s)} className="rounded-md border border-line px-2 py-1 font-mono text-ink hover:border-accent">
                      {s}
                    </button>
                  ))}
                </div>
              )}
              <p className="text-xs text-muted">
                Réseau (192.168.1.0/24), intervalle (192.168.1.10-50) ou adresse seule : {data.max_hosts} adresses au plus, dans les réseaux autorisés (
                {data.allowed_networks.join(', ') || 'aucun'}). Détection par ping puis sur {data.ports.length} ports TCP courants : un appareil qui ignore le ping
                et tous ces ports (téléphone en veille, pare-feu) n'apparaît pas. Les modules Shelly donnent leur nom, leur modèle et leur adresse MAC ;
                pour les autres appareils, l'adresse MAC n'est pas visible depuis le conteneur.
              </p>
              <FormError message={start.error && !fieldError ? errorMessage(start.error) : null} />
            </CardBody>
          </Card>
          {scan ? (
            <ScanResults scan={scan} filter={filter} onFilter={setFilter} />
          ) : (
            <EmptyState
              icon={<Radar className="size-6" aria-hidden />}
              title="Aucun scan lancé"
              description="Choisissez un réseau puis lancez le scan. Les appareils qui répondent au ping s'affichent en quelques secondes ; l'analyse complète d'un réseau /24 dure environ 30 secondes."
            />
          )}
        </>
      )}
    </>
  );
}

function ScanResults({ scan, filter, onFilter }: { scan: NetworkScan; filter: string; onFilter: (v: string) => void }) {
  const hosts = scan.hosts.filter((h) => matches(h, filter));
  const percent = scan.total > 0 ? Math.round((scan.scanned / scan.total) * 100) : 100;
  const found = `${scan.hosts.length} appareil${scan.hosts.length > 1 ? 's' : ''} actif${scan.hosts.length > 1 ? 's' : ''}`;
  return (
    <>
      <div className="mb-4 flex flex-col gap-1.5">
        <div className="flex flex-wrap items-baseline justify-between gap-2 text-sm">
          <span className="text-ink">
            {scan.state === 'running' && (
              <>
                Analyse de <code className="font-mono">{scan.target}</code>… {found}
              </>
            )}
            {scan.state === 'done' && (
              <>
                {found} sur <code className="font-mono">{scan.target}</code>
              </>
            )}
            {scan.state === 'cancelled' && (
              <>
                Scan interrompu : {found} sur <code className="font-mono">{scan.target}</code>
              </>
            )}
          </span>
          <span className="text-xs text-ink-2 tabular">
            {scan.state !== 'running' ? (
              <TimeAgo iso={scan.finished_at ?? scan.started_at} />
            ) : scan.scanned < scan.total ? (
              `${scan.scanned} / ${scan.total} adresses`
            ) : (
              'Identification des appareils…'
            )}
          </span>
        </div>
        {scan.state !== 'done' && (
          <div
            role="progressbar"
            aria-label="Progression du scan"
            aria-valuemin={0}
            aria-valuemax={scan.total}
            aria-valuenow={scan.scanned}
            className="h-1.5 overflow-hidden rounded-full bg-surface-2"
          >
            <div className="h-full rounded-full bg-accent transition-[width]" style={{ width: `${percent}%` }} />
          </div>
        )}
        {!scan.ping && (
          <p className="text-xs text-warning">
            Ping indisponible sur ce serveur : seuls les appareils qui ont un port ouvert parmi ceux testés sont détectés.
          </p>
        )}
      </div>
      {scan.hosts.length > 0 && (
        <Input aria-label="Filtrer les appareils" value={filter} onChange={(e) => onFilter(e.target.value)} placeholder="Filtrer (adresse, nom, service…)" className="mb-3 max-w-md" />
      )}
      {scan.hosts.length === 0 && scan.state !== 'running' && (
        <EmptyState
          title="Aucun appareil n'a répondu"
          description="Vérifiez que la plage correspond au réseau local de la machine qui héberge le tableau de bord."
        />
      )}
      {scan.hosts.length > 0 && hosts.length === 0 && <EmptyState title="Aucun appareil ne correspond au filtre" />}
      {hosts.length > 0 && (
        <Card>
          <ul className="flex flex-col divide-y divide-line">
            {hosts.map((h) => (
              <HostRow key={h.ip} host={h} />
            ))}
          </ul>
        </Card>
      )}
    </>
  );
}

function HostRow({ host }: { host: ScannedHost }) {
  const { push } = useToast();
  const url = webUrl(host);
  const name = hostName(host);
  const details = hostDetails(host, name);
  const copy = () => {
    void navigator.clipboard?.writeText(host.ip).then(() => push({ title: `${host.ip} copiée`, tone: 'info' }));
  };
  return (
    <li className="flex flex-col gap-2 px-4 py-3 sm:flex-row sm:items-start sm:justify-between">
      <div className="flex min-w-0 flex-col gap-1">
        <p className="flex flex-wrap items-center gap-2">
          <code className="font-mono text-sm font-semibold text-ink">{host.ip}</code>
          {host.known && <Badge tone="good">{host.known}</Badge>}
          {host.hint && <Badge tone="accent">{host.hint}</Badge>}
        </p>
        {name && <p className="truncate text-sm text-ink">{name}</p>}
        {details && <p className="text-xs break-words text-muted">{details}</p>}
        <p className="flex flex-wrap gap-1.5 text-xs">
          {host.open_ports.length === 0 ? (
            <span className="text-muted">Aucun port ouvert parmi ceux testés</span>
          ) : (
            host.open_ports.map((p) => (
              <span key={p.port} className="rounded-md bg-surface-2 px-1.5 py-0.5 text-ink-2">
                {p.service} <span className="text-muted tabular">{p.port}</span>
              </span>
            ))
          )}
        </p>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <span className="text-xs text-ink-2 tabular" title="Temps de réponse">
          {formatNumber(host.latency_ms, host.latency_ms < 10 ? 1 : 0)} ms
        </span>
        {url && (
          <a href={url} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-sm text-accent hover:bg-surface-2">
            Ouvrir <ExternalLink className="size-3.5" aria-hidden />
          </a>
        )}
        <Button size="icon" variant="ghost" onClick={copy} aria-label={`Copier l'adresse ${host.ip}`} title="Copier l'adresse">
          <Copy className="size-4" aria-hidden />
        </Button>
      </div>
    </li>
  );
}
