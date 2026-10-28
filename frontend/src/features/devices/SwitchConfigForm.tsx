import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { Field, Input, Select } from '@/components/ui/form';
import type { SwitchConfig } from '@/types/api';

export const emptySwitchConfig: SwitchConfig = {
  command_topic: null,
  payload_on: null,
  payload_off: null,
  state_topic: null,
  state_format: 'text',
  state_path: null,
  state_on: [],
  state_off: [],
  confirmation_timeout_seconds: 10,
  min_command_interval_ms: 500,
  qos: 1,
  retain: false,
};

export function normalizeSwitchConfig(raw: Record<string, unknown>): SwitchConfig {
  return { ...emptySwitchConfig, ...(raw as Partial<SwitchConfig>) };
}

/** Préréglages des modules courants : `id` est le préfixe ou le nom MQTT du module. */
export const switchPresets: { id: string; label: string; hint: string; build: (id: string) => Partial<SwitchConfig> }[] = [
  {
    id: 'shelly-gen2',
    label: 'Shelly Plus / Pro / Gen3 (prise ou relais)',
    hint: 'Préfixe MQTT du module (ex. : shellyplusplugs-a8032ab12345) ; activez « Generic status update over MQTT ».',
    build: (id) => ({
      command_topic: `${id}/command/switch:0`,
      payload_on: 'on',
      payload_off: 'off',
      state_topic: `${id}/status/switch:0`,
      state_format: 'json',
      state_path: 'output',
      state_on: ['true'],
      state_off: ['false'],
    }),
  },
  {
    id: 'shelly-gen1',
    label: 'Shelly Gen1 (Plug S, 1, 2.5…)',
    hint: 'Identifiant du module (ex. : shellyplug-s-ABC123).',
    build: (id) => ({
      command_topic: `shellies/${id}/relay/0/command`,
      payload_on: 'on',
      payload_off: 'off',
      state_topic: `shellies/${id}/relay/0`,
      state_format: 'text',
      state_path: null,
      state_on: ['on'],
      state_off: ['off'],
    }),
  },
  {
    id: 'tasmota',
    label: 'Tasmota',
    hint: 'Topic du module (ex. : tasmota_123ABC).',
    build: (id) => ({
      command_topic: `cmnd/${id}/POWER`,
      payload_on: 'ON',
      payload_off: 'OFF',
      state_topic: `stat/${id}/POWER`,
      state_format: 'text',
      state_path: null,
      state_on: ['ON'],
      state_off: ['OFF'],
    }),
  },
  {
    id: 'zigbee2mqtt',
    label: 'Zigbee2MQTT',
    hint: 'Nom convivial de l’appareil (ex. : prise_salon).',
    build: (id) => ({
      command_topic: `zigbee2mqtt/${id}/set`,
      payload_on: '{"state":"ON"}',
      payload_off: '{"state":"OFF"}',
      state_topic: `zigbee2mqtt/${id}`,
      state_format: 'json',
      state_path: 'state',
      state_on: ['ON'],
      state_off: ['OFF'],
    }),
  },
];

const nullable = (v: string) => (v.trim() === '' ? null : v);
const list = (v: string) =>
  v
    .split(',')
    .map((x) => x.trim())
    .filter(Boolean);

/**
 * Configuration MQTT d'une prise ou d'un interrupteur. Les préréglages ne
 * remplissent les champs que sur demande ; tout reste modifiable.
 */
export function SwitchConfigForm({ config, onChange }: { config: SwitchConfig; onChange: (config: SwitchConfig) => void }) {
  const set = (patch: Partial<SwitchConfig>) => onChange({ ...config, ...patch });
  const [presetId, setPresetId] = useState(switchPresets[0]!.id);
  const [moduleId, setModuleId] = useState('');
  const preset = switchPresets.find((p) => p.id === presetId)!;

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-2 rounded-lg bg-surface-2 p-3">
        <legend className="sr-only">Préréglage</legend>
        <p className="text-xs text-ink-2">Préremplir d'après un module courant (vérifiez ensuite les valeurs dans la documentation de votre module) :</p>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-[1fr_1fr_auto]">
          <Select aria-label="Type de module" value={presetId} onChange={(e) => setPresetId(e.target.value)}>
            {switchPresets.map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
              </option>
            ))}
          </Select>
          <Input aria-label="Identifiant du module" placeholder="Identifiant ou préfixe MQTT" value={moduleId} onChange={(e) => setModuleId(e.target.value)} />
          <Button disabled={!moduleId.trim()} onClick={() => set(preset.build(moduleId.trim()))}>
            Appliquer
          </Button>
        </div>
        <p className="text-xs text-muted">{preset.hint}</p>
      </fieldset>
      <Field label="Topic de commande">
        {(p) => <Input {...p} value={config.command_topic ?? ''} onChange={(e) => set({ command_topic: nullable(e.target.value) })} />}
      </Field>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Payload « allumer »">{(p) => <Input {...p} value={config.payload_on ?? ''} onChange={(e) => set({ payload_on: nullable(e.target.value) })} />}</Field>
        <Field label="Payload « éteindre »">{(p) => <Input {...p} value={config.payload_off ?? ''} onChange={(e) => set({ payload_off: nullable(e.target.value) })} />}</Field>
      </div>
      <Field label="Topic de retour d'état" hint="Sans retour d'état, une commande ne peut pas être confirmée.">
        {(p) => <Input {...p} value={config.state_topic ?? ''} onChange={(e) => set({ state_topic: nullable(e.target.value) })} />}
      </Field>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Format de l'état">
          {(p) => (
            <Select {...p} value={config.state_format} onChange={(e) => set({ state_format: e.target.value as SwitchConfig['state_format'] })}>
              <option value="text">Texte</option>
              <option value="json">JSON</option>
            </Select>
          )}
        </Field>
        {config.state_format === 'json' && (
          <Field label="Chemin de l'état (JSON)">{(p) => <Input {...p} value={config.state_path ?? ''} onChange={(e) => set({ state_path: nullable(e.target.value) })} />}</Field>
        )}
      </div>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Valeurs « allumé »" hint="Séparées par des virgules">
          {(p) => <Input {...p} value={config.state_on.join(', ')} onChange={(e) => set({ state_on: list(e.target.value) })} />}
        </Field>
        <Field label="Valeurs « éteint »" hint="Séparées par des virgules">
          {(p) => <Input {...p} value={config.state_off.join(', ')} onChange={(e) => set({ state_off: list(e.target.value) })} />}
        </Field>
      </div>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Délai de confirmation (s)">
          {(p) => <Input {...p} type="number" min={2} max={600} value={config.confirmation_timeout_seconds} onChange={(e) => set({ confirmation_timeout_seconds: Number(e.target.value) })} />}
        </Field>
        <Field label="Intervalle minimal (ms)" hint="Anti-répétition involontaire">
          {(p) => <Input {...p} type="number" min={100} max={60000} value={config.min_command_interval_ms} onChange={(e) => set({ min_command_interval_ms: Number(e.target.value) })} />}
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
    </div>
  );
}
