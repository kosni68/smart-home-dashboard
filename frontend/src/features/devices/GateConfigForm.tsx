import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { Field, Input, Select } from '@/components/ui/form';
import type { GateConfig, GateKind, PhysicalState } from '@/types/api';

export const emptyGateConfig: GateConfig = {
  control: 'pulse',
  command_topic: null,
  payloads: { pulse: null, open: null, close: null, stop: null, pedestrian: null },
  pedestrian_topic: null,
  state_topic: null,
  state_format: 'json',
  state_path: null,
  state_values: { open: [], closed: [], opening: [], closing: [], stopped: [] },
  confirmation_timeout_seconds: 60,
  min_command_interval_ms: 2000,
  qos: 1,
  retain: false,
};

export function normalizeGateConfig(raw: Record<string, unknown>): GateConfig {
  const c = raw as Partial<GateConfig>;
  return {
    ...emptyGateConfig,
    ...c,
    payloads: { ...emptyGateConfig.payloads, ...(c.payloads ?? {}) },
    state_values: { ...emptyGateConfig.state_values, ...(c.state_values ?? {}) },
  };
}

const contactValues = (closed: string, open: string): GateConfig['state_values'] => ({ open: [open], closed: [closed], opening: [], closing: [], stopped: [] });

/**
 * Préréglages des modules courants : `id` est le préfixe ou le nom MQTT du
 * module. Un préréglage « retour d'état » ne touche pas à la commande.
 */
export const gatePresets: { id: string; label: string; hint: string; build: (id: string) => Partial<GateConfig> }[] = [
  {
    id: 'shelly-gen2-pulse',
    label: 'Shelly Plus 1 / 1 Gen3 / 1 Mini (relais en impulsion)',
    hint: 'Préfixe MQTT du module. Le relais se coupe seul après 1 s. Contact de fin de course « fermé » sur l’entrée SW, réglée en mode « détaché » (sinon le contact actionnerait le relais). Activez « Generic status update over MQTT ».',
    build: (id) => ({
      control: 'pulse',
      command_topic: `${id}/rpc`,
      payloads: {
        ...emptyGateConfig.payloads,
        pulse: '{"id":1,"src":"smart-home-dashboard","method":"Switch.Set","params":{"id":0,"on":true,"toggle_after":1}}',
      },
      state_topic: `${id}/status/input:0`,
      state_format: 'json',
      state_path: 'state',
      state_values: contactValues('true', 'false'),
    }),
  },
  {
    id: 'shelly-gen1-pulse',
    label: 'Shelly 1 / 1PM Gen1 (relais en impulsion)',
    hint: 'Identifiant du module (ex. : shelly1-ABC123). Réglez « Auto OFF » à 1 s et le bouton en mode « détaché » dans le module.',
    build: (id) => ({
      control: 'pulse',
      command_topic: `shellies/${id}/relay/0/command`,
      payloads: { ...emptyGateConfig.payloads, pulse: 'on' },
      state_topic: `shellies/${id}/input/0`,
      state_format: 'text',
      state_path: null,
      state_values: contactValues('1', '0'),
    }),
  },
  {
    id: 'shelly-cover',
    label: 'Shelly Plus 2PM / 2PM Gen3 en mode volet',
    hint: 'Préfixe MQTT du module ; activez « Generic status update over MQTT ».',
    build: (id) => ({
      control: 'separate',
      command_topic: `${id}/command/cover:0`,
      payloads: { ...emptyGateConfig.payloads, open: 'open', close: 'close', stop: 'stop' },
      state_topic: `${id}/status/cover:0`,
      state_format: 'json',
      state_path: 'state',
      state_values: { open: ['open'], closed: ['closed'], opening: ['opening'], closing: ['closing'], stopped: ['stopped'] },
    }),
  },
  {
    id: 'zigbee2mqtt-contact',
    label: 'Retour d’état seul : capteur d’ouverture Zigbee2MQTT',
    hint: 'Nom convivial du capteur (ex. : contact_garage). Ne modifie pas la commande.',
    build: (id) => ({
      state_topic: `zigbee2mqtt/${id}`,
      state_format: 'json',
      state_path: 'contact',
      state_values: contactValues('true', 'false'),
    }),
  },
];

const stateFields: { state: PhysicalState; label: string; hint?: string }[] = [
  { state: 'open', label: 'Ouvert' },
  { state: 'closed', label: 'Fermé' },
  { state: 'opening', label: 'En ouverture', hint: 'Vide pour un simple contact' },
  { state: 'closing', label: 'En fermeture', hint: 'Vide pour un simple contact' },
  { state: 'stopped', label: 'Arrêté', hint: 'Vide pour un simple contact' },
];

const nullable = (v: string) => (v.trim() === '' ? null : v);
const list = (v: string) =>
  v
    .split(',')
    .map((x) => x.trim())
    .filter(Boolean);

/**
 * Configuration MQTT d'une porte de garage ou d'un portail. Aucune valeur
 * n'est présumée : les préréglages ne remplissent les champs que sur demande.
 */
export function GateConfigForm({ kind, config, onChange }: { kind: GateKind; config: GateConfig; onChange: (config: GateConfig) => void }) {
  const set = (patch: Partial<GateConfig>) => onChange({ ...config, ...patch });
  const setPayload = (patch: Partial<GateConfig['payloads']>) => set({ payloads: { ...config.payloads, ...patch } });
  const [presetId, setPresetId] = useState(gatePresets[0]!.id);
  const [moduleId, setModuleId] = useState('');
  const preset = gatePresets.find((p) => p.id === presetId)!;

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-2 rounded-lg bg-surface-2 p-3">
        <legend className="sr-only">Préréglage</legend>
        <p className="text-xs text-ink-2">Préremplir d'après un module courant (vérifiez ensuite les valeurs dans la documentation de votre module) :</p>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-[1fr_1fr_auto]">
          <Select aria-label="Type de module" value={presetId} onChange={(e) => setPresetId(e.target.value)}>
            {gatePresets.map((p) => (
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

      <Field
        label="Mode de commande"
        hint={
          config.control === 'pulse'
            ? '« Ouvrir » n’est envoyé que si l’ouvrant est rapporté fermé, « Fermer » que s’il est rapporté ouvert. Sans retour d’état, seul « Actionner » est disponible.'
            : undefined
        }
      >
        {(p) => (
          <Select {...p} value={config.control} onChange={(e) => set({ control: e.target.value as GateConfig['control'] })}>
            <option value="pulse">Impulsion sur contact sec (bouton « pas à pas »)</option>
            <option value="separate">Commandes séparées (ouvrir, fermer, arrêter)</option>
          </Select>
        )}
      </Field>
      <Field label="Topic de commande">
        {(p) => <Input {...p} value={config.command_topic ?? ''} onChange={(e) => set({ command_topic: nullable(e.target.value) })} />}
      </Field>
      {config.control === 'pulse' ? (
        <Field label="Payload « impulsion »" hint="Le relais doit se couper seul (minuterie du module ou payload adapté).">
          {(p) => <Input {...p} value={config.payloads.pulse ?? ''} onChange={(e) => setPayload({ pulse: nullable(e.target.value) })} />}
        </Field>
      ) : (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <Field label="Payload « ouvrir »">{(p) => <Input {...p} value={config.payloads.open ?? ''} onChange={(e) => setPayload({ open: nullable(e.target.value) })} />}</Field>
          <Field label="Payload « fermer »">{(p) => <Input {...p} value={config.payloads.close ?? ''} onChange={(e) => setPayload({ close: nullable(e.target.value) })} />}</Field>
          <Field label="Payload « arrêter »" hint="Facultatif">
            {(p) => <Input {...p} value={config.payloads.stop ?? ''} onChange={(e) => setPayload({ stop: nullable(e.target.value) })} />}
          </Field>
        </div>
      )}
      {kind === 'gate' && (
        <fieldset className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <legend className="mb-1 text-sm font-medium text-ink">Ouverture piéton (facultatif)</legend>
          <Field label="Topic" hint="Vide : topic de commande">
            {(p) => <Input {...p} value={config.pedestrian_topic ?? ''} onChange={(e) => set({ pedestrian_topic: nullable(e.target.value) })} />}
          </Field>
          <Field label="Payload">{(p) => <Input {...p} value={config.payloads.pedestrian ?? ''} onChange={(e) => setPayload({ pedestrian: nullable(e.target.value) })} />}</Field>
        </fieldset>
      )}

      <Field label="Topic de retour d'état" hint="Contact d'ouverture ou état de la motorisation. Sans retour d'état, une commande ne peut pas être confirmée.">
        {(p) => <Input {...p} value={config.state_topic ?? ''} onChange={(e) => set({ state_topic: nullable(e.target.value) })} />}
      </Field>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Format de l'état">
          {(p) => (
            <Select {...p} value={config.state_format} onChange={(e) => set({ state_format: e.target.value as GateConfig['state_format'] })}>
              <option value="json">JSON</option>
              <option value="text">Texte</option>
            </Select>
          )}
        </Field>
        {config.state_format === 'json' && (
          <Field label="Chemin de l'état (JSON)">{(p) => <Input {...p} value={config.state_path ?? ''} onChange={(e) => set({ state_path: nullable(e.target.value) })} />}</Field>
        )}
      </div>
      <fieldset className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <legend className="mb-1 text-sm font-medium text-ink">Valeurs d'état rapportées (séparées par des virgules)</legend>
        {stateFields.map(({ state, label, hint }) => (
          <Field key={state} label={label} hint={hint}>
            {(p) => <Input {...p} value={config.state_values[state].join(', ')} onChange={(e) => set({ state_values: { ...config.state_values, [state]: list(e.target.value) } })} />}
          </Field>
        ))}
      </fieldset>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Délai de confirmation (s)" hint="Durée d'une course complète">
          {(p) => <Input {...p} type="number" min={5} max={600} value={config.confirmation_timeout_seconds} onChange={(e) => set({ confirmation_timeout_seconds: Number(e.target.value) })} />}
        </Field>
        <Field label="Intervalle minimal (ms)" hint="Deux impulsions rapprochées arrêtent la motorisation">
          {(p) => <Input {...p} type="number" min={500} max={60000} value={config.min_command_interval_ms} onChange={(e) => set({ min_command_interval_ms: Number(e.target.value) })} />}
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
