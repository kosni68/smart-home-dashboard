import type { ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Activity, CheckCircle2, Database, HardDrive, Radio, Server, Video, XCircle } from 'lucide-react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { StatusBadge, TimeAgo, cameraStatus, mqttStatus, sensorHealthStatus, severityStatus } from '@/components/status';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { useRealtime } from '@/hooks/useRealtime';
import { formatDateTime, formatDuration, formatNumber } from '@/lib/format';

const ok = { tone: 'good' as const, icon: CheckCircle2, label: 'Opérationnel' };
const ko = { tone: 'critical' as const, icon: XCircle, label: 'En erreur' };

export function HealthPage() {
  const health = useQuery({ queryKey: keys.health, queryFn: api.health, refetchInterval: 15_000 });
  const realtime = useRealtime();
  const h = health.data;

  return (
    <>
      <PageHeader
        title="Santé du système"
        description={h ? `Version ${h.version} · démarré il y a ${formatDuration(h.uptime_seconds)} · actualisation toutes les 15 s` : undefined}
      />
      {health.isLoading && <LoadingState rows={4} />}
      {health.isError && <ErrorState title="API Rust injoignable" error={health.error} onRetry={() => void health.refetch()} />}
      {h && (
        <div className="flex flex-col gap-5">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
            <Tile icon={<Server className="size-4" />} title="API Rust" status={<StatusBadge def={ok} />}>
              Heure serveur {formatDateTime(h.server_time)}
            </Tile>
            <Tile icon={<Database className="size-4" />} title="PostgreSQL" status={<StatusBadge def={h.database.status === 'ok' ? ok : ko} />}>
              {h.database.status === 'ok'
                ? `Latence ${formatNumber(h.database.latency_ms ?? 0, 1)} ms · ${h.database.pool_size} connexion(s)`
                : h.database.error}
            </Tile>
            <Tile icon={<Radio className="size-4" />} title="Broker MQTT" status={<StatusBadge def={mqttStatus(h.mqtt.state)} />}>
              {h.mqtt.broker ?? 'non configuré'}
              {h.mqtt.detail && <span className="block text-ink">{h.mqtt.detail}</span>}
              {h.mqtt.last_error && (
                <span className="block text-critical">
                  {h.mqtt.last_error} (<TimeAgo iso={h.mqtt.last_error_at} />)
                </span>
              )}
            </Tile>
            <Tile
              icon={<Video className="size-4" />}
              title="Passerelle vidéo"
              status={<StatusBadge def={!h.gateway.enabled ? { tone: 'neutral', icon: Video, label: 'Désactivée' } : h.gateway.reachable ? ok : ko} />}
            >
              {h.gateway.version ? `MediaMTX ${h.gateway.version} · ${h.gateway.managed_paths} chemin(s)` : (h.gateway.last_error ?? 'vérification en cours')}
            </Tile>
          </div>

          <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
            <Card>
              <CardHeader title="Enregistrement des mesures" icon={<HardDrive className="size-4" aria-hidden />} />
              <CardBody className="grid grid-cols-2 gap-2 text-sm">
                <Stat label="État" value={<StatusBadge def={h.persistence.healthy ? ok : ko} />} />
                <Stat label="Enregistrées" value={h.persistence.persisted} />
                <Stat label="En attente" value={h.persistence.pending} />
                <Stat label="Perdues (file pleine)" value={h.persistence.dropped} />
                <Stat label="Lots en échec" value={h.persistence.failed_batches} />
                <Stat label="Événements perdus" value={h.events_dropped} />
                {h.persistence.last_error && (
                  <p className="col-span-2 text-critical">
                    Dernière erreur (<TimeAgo iso={h.persistence.last_error_at} />) : {h.persistence.last_error}
                  </p>
                )}
              </CardBody>
            </Card>
            <Card>
              <CardHeader title="MQTT et temps réel" icon={<Activity className="size-4" aria-hidden />} actions={<Link to="/diagnostic/mqtt" className="text-sm text-accent hover:underline">Diagnostic →</Link>} />
              <CardBody className="grid grid-cols-2 gap-2 text-sm">
                <Stat label="Messages reçus" value={h.mqtt.messages_received} />
                <Stat label="Messages abandonnés" value={h.mqtt.messages_dropped} />
                <Stat label="Dernier message" value={<TimeAgo iso={h.mqtt.last_message_at} />} />
                <Stat label="Clients WebSocket" value={h.websocket_clients} />
                <Stat label="Ce navigateur" value={realtime.state === 'open' ? 'connecté en temps réel' : realtime.state === 'connecting' ? 'connexion…' : 'déconnecté'} />
                <p className="col-span-2 text-xs break-all text-muted">Abonnements : {h.subscriptions.join(', ') || 'aucun'}</p>
              </CardBody>
            </Card>
          </div>

          <Card>
            <CardHeader title="Capteurs — dernière réception par topic" />
            <CardBody className="overflow-x-auto">
              <table className="w-full min-w-[40rem] text-sm">
                <thead className="text-left text-xs text-ink-2">
                  <tr>
                    <th className="pb-2 font-medium">Capteur</th>
                    <th className="pb-2 font-medium">État</th>
                    <th className="pb-2 font-medium">Dernière mesure</th>
                    <th className="pb-2 font-medium">Topics (dernier message, nb, erreurs)</th>
                  </tr>
                </thead>
                <tbody>
                  {h.sensors.map((s) => (
                    <tr key={s.device_id} className="border-t border-line align-top">
                      <td className="py-2 text-ink">{s.room_name ? `${s.room_name} — ${s.name}` : s.name}</td>
                      <td className="py-2">
                        <StatusBadge def={sensorHealthStatus(s.health)} />
                      </td>
                      <td className="py-2 text-ink-2">
                        <TimeAgo iso={s.last_update} />
                      </td>
                      <td className="py-2 text-xs text-ink-2">
                        {s.bindings.map((b) => (
                          <div key={b.topic}>
                            <code className="text-ink">{b.topic}</code> · <TimeAgo iso={b.last_message_at} /> · {b.message_count} msg · {b.error_count} erreur(s)
                            {b.last_error && <span className="block text-critical">{b.last_error}</span>}
                          </div>
                        ))}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </CardBody>
          </Card>

          <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
            <Card>
              <CardHeader title="Caméras" />
              <CardBody className="flex flex-col gap-2 text-sm">
                {h.cameras.length === 0 && <p className="text-muted">Aucune caméra.</p>}
                {h.cameras.map((c) => (
                  <div key={c.id} className="flex flex-wrap items-center gap-2">
                    <span className="text-ink">{c.name}</span>
                    <StatusBadge def={cameraStatus(c.status.state)} />
                    <span className="text-xs text-muted">
                      {c.status.gateway_ready ? `flux actif · ${c.status.readers} lecteur(s)` : 'flux en veille'}
                      {c.status.tracks.length > 0 && ` · ${c.status.tracks.join(', ')}`}
                    </span>
                    {c.status.message && <span className="w-full text-xs text-ink-2">{c.status.message}</span>}
                  </div>
                ))}
              </CardBody>
            </Card>
            <Card>
              <CardHeader title="Dernières erreurs d'intégration" />
              <CardBody>
                {h.recent_errors.length === 0 ? (
                  <EmptyState title="Aucune erreur récente" />
                ) : (
                  <ul className="flex flex-col divide-y divide-line text-sm">
                    {h.recent_errors.map((e) => (
                      <li key={e.id} className="flex flex-col gap-1 py-2">
                        <span className="flex items-center gap-2 text-xs text-muted">
                          <StatusBadge def={severityStatus(e.severity)} /> <TimeAgo iso={e.ts} /> · {e.source}
                        </span>
                        <span className="break-words text-ink">{e.message}</span>
                      </li>
                    ))}
                  </ul>
                )}
              </CardBody>
            </Card>
          </div>
        </div>
      )}
    </>
  );
}

function Tile({ icon, title, status, children }: { icon: ReactNode; title: string; status: ReactNode; children: ReactNode }) {
  return (
    <Card className="flex flex-col gap-2 p-4">
      <div className="flex items-center justify-between gap-2">
        <span className="flex items-center gap-1.5 text-sm font-medium text-ink">
          {icon}
          {title}
        </span>
        {status}
      </div>
      <div className="text-xs break-words text-ink-2">{children}</div>
    </Card>
  );
}

function Stat({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div>
      <p className="text-xs text-ink-2">{label}</p>
      <p className="font-medium text-ink tabular">{value}</p>
    </div>
  );
}
