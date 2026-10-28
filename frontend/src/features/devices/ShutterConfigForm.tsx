import { Field, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import type { PhysicalState, ShutterCapabilities, ShutterConfig } from '@/types/api';

export const emptyShutterConfig: ShutterConfig = {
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

  return (
    <div className="flex flex-col gap-4">
      <p className="rounded-lg bg-surface-2 p-3 text-xs text-ink-2">
        Renseignez les valeurs exactes de votre matériel (documentation du module). Tant qu'un topic ou un payload manque, les commandes
        correspondantes sont refusées. Sans topic de retour d'état, une commande ne peut jamais être confirmée.
      </p>
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1 text-sm font-medium text-ink">Capacités déclarées</legend>
        <div className="grid grid-cols-2 gap-2">
          <Switch checked={capabilities.open} onCheckedChange={(v) => setCap({ open: v })} label="Ouverture" />
          <Switch checked={capabilities.close} onCheckedChange={(v) => setCap({ close: v })} label="Fermeture" />
          <Switch checked={capabilities.stop} onCheckedChange={(v) => setCap({ stop: v })} label="Arrêt" />
          <Switch checked={capabilities.position} onCheckedChange={(v) => setCap({ position: v })} label="Position (%)" description="Seulement si le matériel le permet" />
        </div>
      </fieldset>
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
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Délai de confirmation (s)">
          {(p) => <Input {...p} type="number" min={5} max={600} value={config.confirmation_timeout_seconds} onChange={(e) => set({ confirmation_timeout_seconds: Number(e.target.value) })} />}
        </Field>
        <Field label="Intervalle minimal (ms)" hint="Anti-répétition involontaire">
          {(p) => <Input {...p} type="number" min={200} max={60000} value={config.min_command_interval_ms} onChange={(e) => set({ min_command_interval_ms: Number(e.target.value) })} />}
        </Field>
        <Field label="QoS">
          {(p) => (
            <Select {...p} value={config.qos} onChange={(e) => set({ qos: Number(e.target.value) })}>
              <option value={0}>0</option>
              <option value={1}>1</option>
            </Select>
          )}
        </Field>
      </div>
      <Switch checked={config.invert_position} onCheckedChange={(v) => set({ invert_position: v })} label="Inverser l'échelle de position" description="Pour les modules où 0 % signifie ouvert" />
    </div>
  );
}
