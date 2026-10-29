import { useQuery } from '@tanstack/react-query';
import { Mic } from 'lucide-react';
import { api, keys } from '@/api/endpoints';
import { NotConfigured } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Switch } from '@/components/ui/switch';
import { svgDataUri } from '@/features/account/TwoFactorCard';
import { formatNumber } from '@/lib/format';
import type { MatterStatus, Uuid } from '@/types/api';
import { SectionCard } from './SectionCard';
import { useSection } from './useSection';

/** Code d'appairage Matter par groupes (4-3-4, ou 4-3-4-5-5 pour 21 chiffres). */
export function formatPairingCode(code: string): string {
  const digits = code.replace(/\D/g, '');
  const groups = digits.length === 21 ? [4, 3, 4, 5, 5] : [4, 3, 4];
  const parts: string[] = [];
  let i = 0;
  for (const size of groups) {
    if (i >= digits.length) break;
    parts.push(digits.slice(i, i + size));
    i += size;
  }
  if (i < digits.length) parts.push(digits.slice(i));
  return parts.join('-');
}

interface Candidate {
  id: Uuid;
  name: string;
  room: string | null;
  detail?: string;
  /** Raison pour laquelle l'équipement ne peut pas être exposé. */
  unavailable?: string;
}

export function VoiceSettings() {
  const status = useQuery({ queryKey: keys.matter, queryFn: api.matterStatus, refetchInterval: 15_000 });
  const section = useSection('matter');
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const switches = useQuery({ queryKey: keys.switches, queryFn: api.switches });
  const shutters = useQuery({ queryKey: keys.shutters, queryFn: api.shutters });
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors });
  const commandsEnabled = section.query.data?.security?.device_commands_enabled;

  const roomName = (id: Uuid | null) => rooms.data?.find((r) => r.id === id)?.name ?? null;
  const groups: { title: string; items: Candidate[] }[] = [
    {
      title: 'Prises et interrupteurs',
      items: (switches.data ?? []).map((s) => ({
        id: s.id,
        name: s.name,
        room: roomName(s.room_id),
        unavailable: !s.enabled ? 'désactivée' : !s.configured ? 'configuration incomplète' : undefined,
      })),
    },
    {
      title: 'Volets',
      items: (shutters.data ?? []).map((s) => ({
        id: s.id,
        name: s.name,
        room: roomName(s.room_id),
        detail: s.capabilities.position ? 'position réglable' : 'ouverture et fermeture',
        unavailable: !s.enabled ? 'désactivé' : !s.configured ? 'configuration incomplète' : undefined,
      })),
    },
    {
      title: 'Capteurs (température, humidité)',
      items: (sensors.data ?? [])
        .filter((s) => !['switch', 'shutter', 'energy_meter'].includes(s.device_kind))
        .map((s) => {
          const value = (kind: string) => s.readings.find((r) => r.kind === kind)?.value;
          const temperature = value('temperature');
          const humidity = value('humidity');
          const measured = [
            temperature !== undefined ? `${formatNumber(temperature, 1)} °C` : null,
            humidity !== undefined ? `${formatNumber(humidity, 0)} %` : null,
          ].filter(Boolean);
          return {
            id: s.device_id,
            name: s.name,
            room: s.room_name,
            detail: measured.join(' · ') || undefined,
            unavailable: !s.enabled ? 'désactivé' : measured.length === 0 ? 'ni température ni humidité reçue' : undefined,
          };
        }),
    },
  ];
  const known = new Set(groups.flatMap((g) => g.items.map((i) => i.id)));
  const d = section.draft;
  // Un équipement supprimé entre-temps est retiré de la liste à l'enregistrement.
  const setDevices = (devices: Uuid[]) => section.update({ devices: devices.filter((id) => known.has(id)) });

  return (
    <div className="flex flex-col gap-4">
      <BridgeStatusCard status={status.data} loading={status.isLoading} commandsEnabled={commandsEnabled} />

      <SectionCard
        title="Équipements exposés"
        description="Seuls les équipements cochés sont présentés aux assistants vocaux. Les commandes passent par le tableau de bord, avec les mêmes protections que depuis l'interface, et sont inscrites au journal (origine « matter »)."
        loading={section.query.isLoading}
        loadError={section.query.error}
        dirty={section.dirty}
        saving={section.saving}
        error={section.rawError}
        onSave={section.save}
        onReset={section.reset}
      >
        {d && (
          <>
            <Switch
              checked={d.expose_house_modes}
              onCheckedChange={(expose_house_modes) => {
                section.update({ expose_house_modes });
                setDevices(d.devices);
              }}
              label="Modes de la maison"
              description="Interrupteurs « Mode présent », « Mode absent » et « Mode vacances » : un changement de mode déclenche les scénarios associés."
            />
            {groups.map((g) => (
              <fieldset key={g.title} className="flex flex-col gap-2">
                <legend className="mb-1 text-sm font-medium text-ink">{g.title}</legend>
                {g.items.length === 0 ? (
                  <p className="text-sm text-muted">Aucun équipement de ce type.</p>
                ) : (
                  g.items.map((item) => {
                    const checked = d.devices.includes(item.id);
                    return (
                      <label key={item.id} className="flex items-start gap-2 text-sm">
                        <input
                          type="checkbox"
                          className="mt-0.5 size-4 accent-accent"
                          checked={checked}
                          disabled={!!item.unavailable && !checked}
                          onChange={(e) => setDevices(e.target.checked ? [...d.devices, item.id] : d.devices.filter((id) => id !== item.id))}
                        />
                        <span className="min-w-0">
                          <span className="text-ink">{item.name}</span>
                          {item.room && <span className="text-ink-2"> · {item.room}</span>}
                          {(item.detail || item.unavailable) && (
                            <span className="block text-xs text-muted">{item.unavailable ? `Non disponible : ${item.unavailable}` : item.detail}</span>
                          )}
                        </span>
                      </label>
                    );
                  })
                )}
              </fieldset>
            ))}
          </>
        )}
      </SectionCard>
    </div>
  );
}

function BridgeStatusCard({ status, loading, commandsEnabled }: { status?: MatterStatus; loading: boolean; commandsEnabled?: boolean }) {
  if (loading || !status) {
    return null;
  }
  if (!status.configured) {
    return (
      <NotConfigured
        title="Commande vocale non activée"
        description="Le pont Matter présente les équipements choisis à Alexa, Google Home ou Apple Maison sur le réseau local, sans accès depuis Internet. Il fonctionne sur une machine Linux (réseau hôte Docker)."
        steps={[
          <>
            Générez un jeton avec <code>openssl rand -hex 32</code> et renseignez-le dans <code>MATTER_BRIDGE_TOKEN</code> (fichier <code>.env</code>).
          </>,
          <>
            Ajoutez <code>matter</code> à <code>COMPOSE_PROFILES</code> (par exemple <code>COMPOSE_PROFILES=matter</code>).
          </>,
          <>
            Relancez : <code>docker compose up -d</code>, puis revenez sur cette page pour l'appairage.
          </>,
        ]}
      />
    );
  }
  const report = status.report;
  return (
    <Card>
      <CardHeader
        title="Pont Matter"
        icon={<Mic className="size-4" aria-hidden />}
        description="Commande vocale locale par Alexa, Google Home ou Apple Maison."
        actions={
          status.online ? (
            <Badge tone="good">En service</Badge>
          ) : (
            <Badge tone="warning">{status.last_seen ? 'Arrêté' : 'Jamais connecté'}</Badge>
          )
        }
      />
      <CardBody className="flex flex-col gap-4 text-sm">
        {!status.online && (
          <p className="rounded-lg bg-warning-soft p-3 text-ink">
            {status.last_seen ? (
              <>
                Dernier signe de vie <TimeAgo iso={status.last_seen} />.{' '}
              </>
            ) : null}
            Vérifiez que le service est lancé (<code>docker compose ps matter-bridge</code>) et consultez ses journaux (
            <code>docker compose logs matter-bridge</code>).
          </p>
        )}
        {commandsEnabled === false && (
          <p className="rounded-lg bg-warning-soft p-3 text-ink">
            L'envoi de commandes aux équipements est désactivé (onglet Sécurité) : les assistants afficheront les états mais leurs commandes seront refusées.
          </p>
        )}
        {report && (
          <p className="text-ink-2">
            Version {report.version} · {report.endpoints} appareil{report.endpoints > 1 ? 's' : ''} présenté{report.endpoints > 1 ? 's' : ''}
            {status.ecosystems.length > 0 && <> · associé à {status.ecosystems.join(', ')}</>}
          </p>
        )}
        {status.online && status.qr_svg && report?.pairing && (
          <div className="flex flex-col gap-4 sm:flex-row sm:items-start">
            <img src={svgDataUri(status.qr_svg)} alt="QR code d'appairage Matter du pont" className="size-44 shrink-0 rounded-lg bg-white p-2" />
            <div className="flex flex-col gap-2 text-ink-2">
              <p>
                Code d'appairage : <span className="font-mono text-base text-ink tabular">{formatPairingCode(report.pairing.manual)}</span>
              </p>
              <ul className="list-disc space-y-1 pl-5">
                <li>
                  <strong className="text-ink">Alexa</strong> : application Alexa › Appareils › « + » › Ajouter un appareil › Matter, puis scannez le QR code.
                </li>
                <li>
                  <strong className="text-ink">Apple Maison</strong> : « Ajouter un accessoire », puis acceptez l'avertissement « accessoire non certifié ».
                </li>
                <li>
                  <strong className="text-ink">Google Home</strong> : déclarez d'abord le pont comme appareil de test dans la Google Home Developer Console (voir le
                  README).
                </li>
              </ul>
            </div>
          </div>
        )}
        {report?.commissioned && (
          <p className="text-ink-2">
            Pour ajouter un autre assistant, utilisez la fonction de partage Matter de l'application déjà associée (« Autres assistants », « Associer à une autre
            application »…), qui fournit un nouveau code.
          </p>
        )}
        {report?.commissioned && (
          <div className="text-ink-2">
            <p className="font-medium text-ink">Exemples de phrases</p>
            <ul className="mt-1 list-disc space-y-0.5 pl-5">
              <li>« Alexa, allume Prise salon »</li>
              <li>« Alexa, mets Volet chambre à 50 % »</li>
              <li>« Alexa, quelle est la température de Salon ? »</li>
              <li>« Alexa, allume Mode absent »</li>
            </ul>
          </div>
        )}
      </CardBody>
    </Card>
  );
}
