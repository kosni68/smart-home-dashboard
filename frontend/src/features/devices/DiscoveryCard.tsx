import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Plus, Radar } from 'lucide-react';
import { useState } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Dialog } from '@/components/ui/dialog';
import { Field, FormError, Input, Select } from '@/components/ui/form';
import { useNow } from '@/hooks/useNow';
import { useToast } from '@/hooks/useToast';
import { formatDuration, formatReading, kindLabel } from '@/lib/format';
import type { DiscoveredDevice, DiscoverySource, PhysicalState, ProposedShutter, Room } from '@/types/api';
import { shutterStateLabels } from './ShutterConfigForm';

const sourceLabels: Record<DiscoverySource, string> = {
  home_assistant: 'Annonce Home Assistant',
  shelly: 'Shelly',
  json: 'JSON',
  topics: 'Topics MQTT',
};

/** Capteurs repérés sur le broker MQTT, ajoutés en un clic (administrateurs). */
export function DiscoveryCard({ rooms }: { rooms: Room[] }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const discovery = useQuery({
    queryKey: keys.discovery,
    queryFn: api.discovery,
    // Liste rafraîchie pendant un scan.
    refetchInterval: (q) => (q.state.data?.scan_ends_at ? 2_000 : false),
  });
  const now = useNow(1_000);
  const [showAll, setShowAll] = useState(false);
  const [adopting, setAdopting] = useState<DiscoveredDevice | null>(null);
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.discovery });

  const scan = useMutation({
    mutationFn: api.startDiscoveryScan,
    onSuccess: refresh,
    onError: (e) => push({ title: 'Recherche impossible', message: errorMessage(e), tone: 'error' }),
  });
  const ignore = useMutation({
    mutationFn: ({ key, ignored }: { key: string; ignored: boolean }) => api.setDiscoveryIgnored(key, ignored),
    onSuccess: refresh,
    onError: (e) => push({ title: 'Modification impossible', message: errorMessage(e), tone: 'error' }),
  });

  const data = discovery.data;
  const all = data?.devices ?? [];
  const fresh = all.filter((d) => !d.configured && !d.ignored);
  const list = showAll ? all : fresh;
  const endsAt = data?.scan_ends_at ? Date.parse(data.scan_ends_at) : null;
  const remaining = endsAt ? Math.max(0, Math.ceil((endsAt - now) / 1000)) : 0;

  return (
    <Card className="mb-4">
      <CardHeader
        title="Capteurs découverts"
        icon={<Radar className="size-4" aria-hidden />}
        description="Annonces Home Assistant (Zigbee2MQTT, Tasmota, ESPHome…), capteurs et volets Shelly, topics MQTT reconnus. Rien n'est ajouté sans votre accord."
        actions={
          <Button size="sm" onClick={() => scan.mutate()} loading={scan.isPending || remaining > 0}>
            {remaining > 0 ? `Recherche… ${remaining} s` : 'Rechercher (30 s)'}
          </Button>
        }
      />
      <CardBody className="flex flex-col gap-3">
        {data && !data.auto_discovery && (
          <p className="text-sm text-ink-2">Découverte permanente désactivée (Configuration › MQTT) : seule la recherche ponctuelle est disponible.</p>
        )}
        {discovery.error && <FormError message={errorMessage(discovery.error)} />}
        {data && list.length === 0 && (
          <p className="text-sm text-muted">
            Aucun nouveau capteur. Les annonces Home Assistant sont détectées en permanence ; lancez une recherche pour repérer les autres capteurs (Shelly, JSON, topics numériques). Un capteur sur batterie peut n'émettre que toutes les quelques minutes ; les modules Shelly Gen2/Gen3 connectés sont interrogés directement, volets immobiles compris.
          </p>
        )}
        {list.length > 0 && (
          <ul className="flex flex-col divide-y divide-line rounded-xl border border-line">
            {list.map((d) => (
              <li key={d.key} className="flex flex-col gap-2 px-3 py-3 sm:flex-row sm:items-start sm:justify-between">
                <div className="flex min-w-0 flex-col gap-1">
                  <p className="flex flex-wrap items-center gap-2 text-sm font-medium text-ink">
                    {d.name}
                    <Badge>{sourceLabels[d.source]}</Badge>
                    {d.shutter && <Badge>Volet</Badge>}
                    {d.configured && <Badge tone="good">Déjà configuré</Badge>}
                    {d.ignored && <Badge tone="neutral">Ignoré</Badge>}
                  </p>
                  {(d.manufacturer || d.model) && <p className="text-xs text-muted">{[d.manufacturer, d.model].filter(Boolean).join(' · ')}</p>}
                  <p className="flex flex-wrap gap-1.5 text-xs text-ink-2">
                    {kindsOf(d).map((kind) => {
                      const sample = d.samples.find((s) => s.kind === kind);
                      return (
                        <span key={kind} className="rounded-md bg-surface-2 px-1.5 py-0.5">
                          {sample ? `${kindLabel(kind)} ${formatReading(sample)}` : kindLabel(kind)}
                        </span>
                      );
                    })}
                    {d.shutter &&
                      shutterFacts(d.shutter).map((fact) => (
                        <span key={fact} className="rounded-md bg-surface-2 px-1.5 py-0.5">
                          {fact}
                        </span>
                      ))}
                  </p>
                  {d.shutter?.config.command_topic && <code className="truncate text-xs text-muted">{d.shutter.config.command_topic}</code>}
                  {d.bindings.map((b) => (
                    <code key={b.topic} className="truncate text-xs text-muted">
                      {b.topic}
                      {b.include_subtopics ? '/#' : ''}
                    </code>
                  ))}
                  {d.bindings.some((b) => b.offline_after_seconds !== null) && (
                    <p className="text-xs text-muted">
                      Appareil sur batterie, réveillé périodiquement : hors ligne présumé après{' '}
                      {formatDuration(Math.max(...d.bindings.map((b) => b.offline_after_seconds ?? 0)))} sans message.
                    </p>
                  )}
                  {d.issues.map((issue) => (
                    <p key={issue} className="text-xs text-warning">
                      {issue}
                    </p>
                  ))}
                </div>
                <div className="flex shrink-0 gap-2">
                  {!d.configured && (d.bindings.length > 0 || d.shutter) && (
                    <Button size="sm" variant="primary" onClick={() => setAdopting(d)}>
                      <Plus className="size-4" aria-hidden /> Ajouter
                    </Button>
                  )}
                  {!d.configured && (
                    <Button size="sm" variant="ghost" onClick={() => ignore.mutate({ key: d.key, ignored: !d.ignored })}>
                      {d.ignored ? 'Ne plus ignorer' : 'Ignorer'}
                    </Button>
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
        {all.length > fresh.length && (
          <Button size="sm" variant="ghost" className="self-start" onClick={() => setShowAll((v) => !v)}>
            {showAll ? 'Masquer les capteurs déjà configurés ou ignorés' : `Afficher aussi les capteurs déjà configurés ou ignorés (${all.length - fresh.length})`}
          </Button>
        )}
      </CardBody>
      {adopting && <AdoptDialog device={adopting} rooms={rooms} onClose={() => setAdopting(null)} />}
    </Card>
  );
}

function kindsOf(d: DiscoveredDevice): string[] {
  return [...new Set(d.bindings.flatMap((b) => b.kinds))].sort();
}

/** État et position rapportés par le volet. */
function shutterFacts(s: ProposedShutter): string[] {
  const facts: string[] = [];
  if (s.state) facts.push(s.state === 'calibrating' ? 'En calibration' : (shutterStateLabels[s.state as PhysicalState] ?? s.state));
  if (s.position !== null) facts.push(`Position ${formatReading({ kind: 'position', value: s.position, unit: '%' })}`);
  return facts;
}

/** Commandes disponibles d'après les capacités proposées. */
function shutterCommands(s: ProposedShutter): string {
  const c = s.capabilities;
  return [c.open && 'ouvrir', c.close && 'fermer', c.stop && 'arrêter', c.position && 'positionner (%)'].filter(Boolean).join(', ');
}

function AdoptDialog({ device, rooms, onClose }: { device: DiscoveredDevice; rooms: Room[]; onClose: () => void }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const [name, setName] = useState(device.name);
  const [roomId, setRoomId] = useState<string | null>(null);
  const shutter = device.shutter;
  const adopt = useMutation({
    mutationFn: () => api.adoptDiscovered(device.key, { name: name.trim(), room_id: roomId }),
    onSuccess: (created) => {
      push(
        shutter
          ? { title: 'Volet ajouté', message: `« ${created.name} » est commandé via ${shutter.config.command_topic}.`, tone: 'success' }
          : { title: 'Capteur ajouté', message: `« ${created.name} » est relié à ${device.bindings.length} topic(s) MQTT.`, tone: 'success' },
      );
      for (const k of [keys.discovery, keys.devices, keys.sensors, keys.shutters, keys.bindings]) void qc.invalidateQueries({ queryKey: k });
      onClose();
    },
  });
  const error = adopt.error instanceof ApiError ? adopt.error : null;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={shutter ? 'Ajouter le volet' : 'Ajouter le capteur'}
      description={
        shutter
          ? 'Le volet est créé avec les topics et payloads Shelly ; ils restent modifiables ensuite. Les commandes doivent être autorisées dans Configuration › Sécurité.'
          : "L'équipement et ses liaisons MQTT sont créés ; ils restent modifiables ensuite."
      }
      footer={
        <>
          <Button onClick={onClose}>Annuler</Button>
          <Button variant="primary" loading={adopt.isPending} disabled={!name.trim()} onClick={() => adopt.mutate()}>
            Ajouter
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <Field label="Nom" error={error?.fieldMessage('name')}>
          {(p) => <Input {...p} value={name} onChange={(e) => setName(e.target.value)} maxLength={80} />}
        </Field>
        <Field label="Pièce">
          {(p) => (
            <Select {...p} value={roomId ?? ''} onChange={(e) => setRoomId(e.target.value || null)}>
              <option value="">Sans pièce</option>
              {rooms.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <div className="text-sm text-ink-2">
          {shutter
            ? `Commandes : ${shutterCommands(shutter)}`
            : kindsOf(device).length > 0
              ? `Mesures : ${kindsOf(device).map(kindLabel).join(', ')}`
              : 'Mesures : détectées dès que le module sera en ligne (tous ses topics sont suivis).'}
        </div>
        <FormError message={adopt.error && !error?.fields.length ? errorMessage(adopt.error) : null} />
      </div>
    </Dialog>
  );
}
