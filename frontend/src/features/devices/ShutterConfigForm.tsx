import { useMutation } from '@tanstack/react-query';
import { Search } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api } from '@/api/endpoints';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Field, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import type { PhysicalState, ShellyHttpConfig, ShellyProbe, ShutterCapabilities, ShutterConfig, ShutterTransport } from '@/types/api';

export const emptyShellyHttpConfig: ShellyHttpConfig = { host: null, mac: null, channel: 0, poll_interval_seconds: 5 };

export const emptyShutterConfig: ShutterConfig = {
  transport: 'mqtt',
  shelly: emptyShellyHttpConfig,
  command_topic: null,
  payloads: { open: null, close: null, stop: null, position: null },
  state_topic: null,
  state_format: 'json',
  state_path: null,
  position_path: null,
  state_values: { open: [], closed: [], opening: [], closing: [], stopped: [] },
  invert_position: false,
  confirmation_timeout_seconds: 60,
  min_command_interval_ms: 1500,
  qos: 1,
  retain: false,
};

export function normalizeShutterConfig(raw: Record<string, unknown>): ShutterConfig {
  const c = raw as Partial<ShutterConfig>;
  return {
    ...emptyShutterConfig,
    ...c,
    transport: c.transport ?? 'mqtt',
    shelly: { ...emptyShellyHttpConfig, ...(c.shelly ?? {}) },
    payloads: { ...emptyShutterConfig.payloads, ...(c.payloads ?? {}) },
    state_values: { ...emptyShutterConfig.state_values, ...(c.state_values ?? {}) },
  };
}

export const shutterStateLabels: Record<PhysicalState, string> = {
  open: 'Ouvert',
  closed: 'Fermé',
  opening: 'En ouverture',
  closing: 'En fermeture',
  stopped: 'Arrêté',
};

export const transportLabels: Record<ShutterTransport, string> = {
  mqtt: 'MQTT (topics et payloads)',
  shelly_http: 'HTTP — module Shelly 1re génération (Shelly 2.5)',
};

/** Modèles Shelly à volet de 1re génération. */
const shellyModels: Record<string, string> = { 'SHSW-25': 'Shelly 2.5', 'SHSW-21': 'Shelly 2' };

/** `8CAAB5617FA0` → `8C:AA:B5:61:7F:A0`. */
export function formatMac(mac: string): string {
  return mac.match(/.{1,2}/g)?.join(':') ?? mac;
}

const nullable = (v: string) => (v.trim() === '' ? null : v);

/**
 * Configuration matérielle d'un volet. Aucune valeur n'est présumée : les
 * topics, payloads et valeurs d'état doivent correspondre au matériel installé.
 */
export function ShutterConfigForm({
  config,
  capabilities,
  onChange,
}: {
  config: ShutterConfig;
  capabilities: ShutterCapabilities;
  onChange: (config: ShutterConfig, capabilities: ShutterCapabilities) => void;
}) {
  const set = (patch: Partial<ShutterConfig>) => onChange({ ...config, ...patch }, capabilities);
  const setCap = (patch: Partial<ShutterCapabilities>) => onChange(config, { ...capabilities, ...patch });
  const http = config.transport === 'shelly_http';

  return (
    <div className="flex flex-col gap-4">
      <Field label="Pilotage" hint={http ? 'Sans broker MQTT : le cloud et l’application Shelly restent utilisables.' : undefined}>
        {(p) => (
          <Select {...p} value={config.transport} onChange={(e) => set({ transport: e.target.value as ShutterTransport })}>
            {(Object.keys(transportLabels) as ShutterTransport[]).map((t) => (
              <option key={t} value={t}>
                {transportLabels[t]}
              </option>
            ))}
          </Select>
        )}
      </Field>
      {http ? (
        <ShellyHttpFields config={config} capabilities={capabilities} onChange={onChange} />
      ) : (
        <p className="rounded-lg bg-surface-2 p-3 text-xs text-ink-2">
          Renseignez les valeurs exactes de votre matériel (documentation du module). Tant qu'un topic ou un payload manque, les commandes
          correspondantes sont refusées. Sans topic de retour d'état, une commande ne peut jamais être confirmée.
        </p>
      )}
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1 text-sm font-medium text-ink">Capacités déclarées</legend>
        <div className="grid grid-cols-2 gap-2">
          <Switch checked={capabilities.open} onCheckedChange={(v) => setCap({ open: v })} label="Ouverture" />
          <Switch checked={capabilities.close} onCheckedChange={(v) => setCap({ close: v })} label="Fermeture" />
          <Switch checked={capabilities.stop} onCheckedChange={(v) => setCap({ stop: v })} label="Arrêt" />
          <Switch
            checked={capabilities.position}
            onCheckedChange={(v) => setCap({ position: v })}
            label="Position (%)"
            description={http ? 'Seulement si le volet est calibré sur le module' : 'Seulement si le matériel le permet'}
          />
        </div>
      </fieldset>
      {!http && <MqttFields config={config} set={set} />}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Délai de confirmation (s)">
          {(p) => <Input {...p} type="number" min={5} max={600} value={config.confirmation_timeout_seconds} onChange={(e) => set({ confirmation_timeout_seconds: Number(e.target.value) })} />}
        </Field>
        <Field label="Intervalle minimal (ms)" hint="Anti-répétition involontaire">
          {(p) => <Input {...p} type="number" min={200} max={60000} value={config.min_command_interval_ms} onChange={(e) => set({ min_command_interval_ms: Number(e.target.value) })} />}
        </Field>
        {http ? (
          <Field label="Relevé de l'état (s)" hint="À l'arrêt ; chaque seconde pendant une course">
            {(p) => (
              <Input
                {...p}
                type="number"
                min={2}
                max={60}
                value={config.shelly.poll_interval_seconds}
                onChange={(e) => set({ shelly: { ...config.shelly, poll_interval_seconds: Number(e.target.value) } })}
              />
            )}
          </Field>
        ) : (
          <Field label="QoS">
            {(p) => (
              <Select {...p} value={config.qos} onChange={(e) => set({ qos: Number(e.target.value) })}>
                <option value={0}>0</option>
                <option value={1}>1</option>
              </Select>
            )}
          </Field>
        )}
      </div>
      {!http && (
        <Switch checked={config.invert_position} onCheckedChange={(v) => set({ invert_position: v })} label="Inverser l'échelle de position" description="Pour les modules où 0 % signifie ouvert" />
      )}
    </div>
  );
}

/** Module Shelly piloté en HTTP : adresse, interrogation du module, MAC. */
function ShellyHttpFields({
  config,
  capabilities,
  onChange,
}: {
  config: ShutterConfig;
  capabilities: ShutterCapabilities;
  onChange: (config: ShutterConfig, capabilities: ShutterCapabilities) => void;
}) {
  const shelly = config.shelly;
  const setShelly = (patch: Partial<ShellyHttpConfig>) => onChange({ ...config, shelly: { ...shelly, ...patch } }, capabilities);
  const [probe, setProbe] = useState<ShellyProbe | null>(null);
  const check = useMutation({
    mutationFn: () => api.probeShelly((shelly.host ?? '').trim()),
    onSuccess: (result) => {
      setProbe(result);
      const roller = result.rollers.find((r) => r.channel === shelly.channel);
      if (result.problems.length === 0 && result.mac && roller) {
        // Module reconnu : MAC retenue, capacités d'un volet Shelly.
        onChange(
          { ...config, shelly: { ...shelly, host: (shelly.host ?? '').trim(), mac: result.mac } },
          { open: true, close: true, stop: true, position: roller.calibrated },
        );
      }
    },
    onError: () => setProbe(null),
  });
  const roller = probe?.rollers.find((r) => r.channel === shelly.channel);

  return (
    <div className="flex flex-col gap-3">
      <p className="rounded-lg bg-surface-2 p-3 text-xs text-ink-2">
        Saisissez l'adresse du module puis interrogez-le : son adresse MAC est retenue. Une commande n'est envoyée que si le module répond
        avec cette adresse MAC ; s'il change d'adresse IP, il est recherché par sa MAC sur le réseau local. L'état est relevé sur le
        module : pas de topic à configurer.
      </p>
      <div className="flex flex-col gap-2 sm:flex-row sm:items-end">
        <Field label="Adresse du module" hint="Adresse IP ou nom, sans « http:// »" className="flex-1">
          {(p) => <Input {...p} value={shelly.host ?? ''} placeholder="192.168.1.22" onChange={(e) => setShelly({ host: nullable(e.target.value) })} />}
        </Field>
        <Button className="sm:mb-5" loading={check.isPending} disabled={!shelly.host?.trim()} onClick={() => check.mutate()}>
          <Search className="size-4" aria-hidden />
          Interroger le module
        </Button>
      </div>
      {check.isError && (
        <p className="text-xs text-critical" role="alert">
          {errorMessage(check.error)}
        </p>
      )}
      {probe && (
        <div className="flex flex-col gap-1.5 rounded-lg border border-line p-3 text-sm" aria-live="polite">
          <p className="font-medium text-ink">
            {probe.name ? `${probe.name} — ` : ''}
            {(probe.model && shellyModels[probe.model]) ?? probe.model ?? 'Modèle inconnu'}
            {probe.model && shellyModels[probe.model] ? ` (${probe.model})` : ''}
          </p>
          <p className="text-xs text-ink-2">
            {probe.mac ? `MAC ${formatMac(probe.mac)}` : 'MAC inconnue'} · {probe.address}
            {roller && (
              <>
                {' · '}
                {roller.state ? shutterStateLabels[roller.state] : 'état inconnu'}
                {roller.position != null ? ` à ${Math.round(roller.position)} %` : ''}
              </>
            )}
          </p>
          {roller && (
            <div className="flex flex-wrap gap-1.5">
              {roller.calibrated ? <Badge tone="good">Calibré : position en %</Badge> : <Badge tone="warning">Non calibré : ouvrir, fermer et arrêter seulement</Badge>}
            </div>
          )}
          {probe.problems.length > 0 && (
            <ul className="list-disc pl-5 text-xs text-critical" role="alert">
              {probe.problems.map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
          )}
          {probe.problems.length === 0 && !roller && <p className="text-xs text-critical">Volet n° {shelly.channel} absent du module.</p>}
        </div>
      )}
      <Field label="Adresse MAC du module" hint="Remplie par « Interroger le module »">
        {(p) => <Input {...p} value={shelly.mac ?? ''} placeholder="8C:AA:B5:61:7F:A0" onChange={(e) => setShelly({ mac: nullable(e.target.value) })} />}
      </Field>
    </div>
  );
}

function MqttFields({ config, set }: { config: ShutterConfig; set: (patch: Partial<ShutterConfig>) => void }) {
  return (
    <>
      <Field label="Topic de commande">
        {(p) => <Input {...p} value={config.command_topic ?? ''} onChange={(e) => set({ command_topic: nullable(e.target.value) })} />}
      </Field>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        {(['open', 'close', 'stop'] as const).map((k) => (
          <Field key={k} label={`Payload « ${k === 'open' ? 'ouvrir' : k === 'close' ? 'fermer' : 'arrêter'} »`}>
            {(p) => <Input {...p} value={config.payloads[k] ?? ''} onChange={(e) => set({ payloads: { ...config.payloads, [k]: nullable(e.target.value) } })} />}
          </Field>
        ))}
        <Field label="Modèle de position" hint="Doit contenir {{position}}">
          {(p) => (
            <Input {...p} value={config.payloads.position ?? ''} onChange={(e) => set({ payloads: { ...config.payloads, position: nullable(e.target.value) } })} />
          )}
        </Field>
      </div>
      <Field label="Topic de retour d'état">
        {(p) => <Input {...p} value={config.state_topic ?? ''} onChange={(e) => set({ state_topic: nullable(e.target.value) })} />}
      </Field>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Format de l'état">
          {(p) => (
            <Select {...p} value={config.state_format} onChange={(e) => set({ state_format: e.target.value as ShutterConfig['state_format'] })}>
              <option value="json">JSON</option>
              <option value="text">Texte</option>
            </Select>
          )}
        </Field>
        <Field label="Chemin de l'état (JSON)">
          {(p) => <Input {...p} value={config.state_path ?? ''} onChange={(e) => set({ state_path: nullable(e.target.value) })} />}
        </Field>
        <Field label="Chemin de la position (JSON)">
          {(p) => <Input {...p} value={config.position_path ?? ''} onChange={(e) => set({ position_path: nullable(e.target.value) })} />}
        </Field>
      </div>
      <fieldset className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <legend className="mb-1 text-sm font-medium text-ink">Valeurs d'état rapportées (séparées par des virgules)</legend>
        {(Object.keys(shutterStateLabels) as PhysicalState[]).map((s) => (
          <Field key={s} label={shutterStateLabels[s]}>
            {(p) => (
              <Input
                {...p}
                value={config.state_values[s].join(', ')}
                onChange={(e) =>
                  set({
                    state_values: {
                      ...config.state_values,
                      [s]: e.target.value
                        .split(',')
                        .map((x) => x.trim())
                        .filter(Boolean),
                    },
                  })
                }
              />
            )}
          </Field>
        ))}
      </fieldset>
    </>
  );
}
