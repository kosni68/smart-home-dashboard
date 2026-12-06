import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { Field, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import type { ClimateConfig } from '@/types/api';
import { faikinHostname, faikinTopics } from './climate';

const nullable = (v: string) => (v.trim() === '' ? null : v.trim());

const topicFields: { key: keyof Pick<ClimateConfig, 'command_topic' | 'state_topic' | 'report_topic' | 'availability_topic' | 'error_topic'>; label: string; hint: string }[] = [
  { key: 'command_topic', label: 'Topic de commande', hint: 'Réglages envoyés en JSON (command/<nom>)' },
  { key: 'state_topic', label: 'État complet', hint: 'Publié à chaque changement de réglage ; sans lui, une commande ne peut pas être confirmée (state/<nom>/status)' },
  { key: 'report_topic', label: 'Relevé périodique', hint: 'Températures chaque minute (Faikin/<nom>)' },
  { key: 'availability_topic', label: 'Présence du module', hint: 'En ligne ou hors ligne (state/<nom>)' },
  { key: 'error_topic', label: 'Réglages refusés', hint: 'Fonction non prise en charge par le climatiseur (error/<nom>/control)' },
];

/**
 * Configuration d'un climatiseur piloté par un module Faikin : le nom du
 * module suffit à remplir les topics, modifiables ensuite.
 */
export function ClimateConfigForm({ config, onChange }: { config: ClimateConfig; onChange: (config: ClimateConfig) => void }) {
  const set = (patch: Partial<ClimateConfig>) => onChange({ ...config, ...patch });
  const setTopic = (key: (typeof topicFields)[number]['key'], value: string) => {
    const next = { ...config };
    next[key] = nullable(value);
    onChange(next);
  };
  const [hostname, setHostname] = useState(() => faikinHostname(config) ?? '');
  const [showTopics, setShowTopics] = useState(() => config.command_topic !== null && faikinHostname(config) === null);
  const host = hostname.trim();
  const hostValid = /^[^\s/#+]+$/.test(host);

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-2 rounded-lg bg-surface-2 p-3">
        <legend className="sr-only">Module Faikin</legend>
        <p className="text-xs text-ink-2">
          Module <strong>Faikin</strong> (ESP32-Faikin) branché sur le connecteur S21 ou X50A d’une unité Daikin, relié au même broker MQTT que le tableau de bord.
        </p>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-[1fr_auto]">
          <Input
            aria-label="Nom du module Faikin"
            placeholder="Nom du module (hostname), ex. : ClimSalon"
            value={hostname}
            onChange={(e) => setHostname(e.target.value)}
          />
          <Button disabled={!hostValid} onClick={() => set(faikinTopics(host))}>
            Remplir les topics
          </Button>
        </div>
        <p className="text-xs text-muted">
          Nom choisi lors de la configuration Wi-Fi du module (page <span className="font-mono">http://&lt;nom&gt;.local</span>). Le réglage « prefixapp » de la
          bibliothèque RevK doit rester désactivé, sinon ajustez les topics.
        </p>
      </fieldset>

      <div className="flex flex-col gap-2">
        <button type="button" className="self-start text-sm text-accent hover:underline" aria-expanded={showTopics} onClick={() => setShowTopics((v) => !v)}>
          {showTopics ? 'Masquer les topics MQTT' : 'Afficher les topics MQTT'}
        </button>
        {!showTopics && (
          <p className="font-mono text-xs break-all text-muted">{config.command_topic ? topicFields.map((f) => config[f.key]).filter(Boolean).join(' · ') : 'Aucun topic renseigné'}</p>
        )}
        {showTopics &&
          topicFields.map((f) => (
            <Field key={f.key} label={f.label} hint={f.hint}>
              {(p) => <Input {...p} value={config[f.key] ?? ''} onChange={(e) => setTopic(f.key, e.target.value)} />}
            </Field>
          ))}
      </div>

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Consigne minimale (°C)">
          {(p) => <Input {...p} type="number" min={5} max={30} step={0.5} value={config.min_temperature} onChange={(e) => set({ min_temperature: Number(e.target.value) })} />}
        </Field>
        <Field label="Consigne maximale (°C)">
          {(p) => <Input {...p} type="number" min={15} max={40} step={0.5} value={config.max_temperature} onChange={(e) => set({ max_temperature: Number(e.target.value) })} />}
        </Field>
        <Field label="Pas de la consigne">
          {(p) => (
            <Select {...p} value={config.temperature_step} onChange={(e) => set({ temperature_step: Number(e.target.value) })}>
              <option value={0.5}>0,5 °C</option>
              <option value={1}>1 °C</option>
              <option value={0.1}>0,1 °C</option>
            </Select>
          )}
        </Field>
      </div>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Délai de confirmation (s)" hint="Le climatiseur applique un réglage en quelques secondes">
          {(p) => (
            <Input {...p} type="number" min={5} max={600} value={config.confirmation_timeout_seconds} onChange={(e) => set({ confirmation_timeout_seconds: Number(e.target.value) })} />
          )}
        </Field>
        <Field label="Intervalle minimal (ms)" hint="Anti-répétition involontaire">
          {(p) => <Input {...p} type="number" min={100} max={60000} value={config.min_command_interval_ms} onChange={(e) => set({ min_command_interval_ms: Number(e.target.value) })} />}
        </Field>
      </div>
      <Switch
        checked={config.record_measurements}
        onCheckedChange={(record_measurements) => set({ record_measurements })}
        label="Historique des températures"
        description="Température de la pièce et extérieure, consigne et fréquence du compresseur, une mesure par minute"
      />
    </div>
  );
}
