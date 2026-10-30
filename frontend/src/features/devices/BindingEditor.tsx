import { useMutation, useQuery } from '@tanstack/react-query';
import { FlaskConical, Plus, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { Button } from '@/components/ui/button';
import { Field, FormError, Input, Select, Textarea } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { formatNumber, kindLabel } from '@/lib/format';
import type { Binding, BindingInput, DecoderConfig, FieldMapping, PreviewResult } from '@/types/api';

export function defaultBinding(): BindingInput {
  return {
    topic: '',
    include_subtopics: false,
    enabled: true,
    decoder: { format: 'auto' },
    stale_after_seconds: 7200,
    offline_after_seconds: 21600,
  };
}

export function bindingToInput(b: Binding): BindingInput {
  return {
    topic: b.topic,
    include_subtopics: b.include_subtopics,
    enabled: b.enabled,
    decoder: b.decoder,
    stale_after_seconds: b.stale_after_seconds,
    offline_after_seconds: b.offline_after_seconds,
  };
}

/** Validation locale (le serveur revalide systématiquement). */
export function validateBinding(input: BindingInput): Record<string, string> {
  const errors: Record<string, string> = {};
  const topic = input.topic.trim();
  if (!topic) errors.topic = 'Le topic est obligatoire';
  else if (topic.split('/').some((level, i, all) => (level.includes('#') && (level !== '#' || i !== all.length - 1)) || (level.includes('+') && level !== '+')))
    errors.topic = 'Joker MQTT mal placé (+ seul sur un niveau, # uniquement en dernier)';
  if (input.stale_after_seconds < 30) errors.stale_after_seconds = '30 secondes minimum';
  if (input.offline_after_seconds < input.stale_after_seconds) errors.offline_after_seconds = 'Doit être supérieur ou égal au délai de fraîcheur';
  if (input.decoder.format === 'number' && !input.decoder.kind) errors['decoder.kind'] = 'Type de mesure requis';
  if (input.decoder.format === 'json') {
    if (input.decoder.fields.length === 0) errors['decoder.fields'] = 'Ajoutez au moins un champ';
    input.decoder.fields.forEach((f, i) => {
      if (!f.path.trim()) errors[`decoder.fields.${i}.path`] = 'Chemin requis';
      if (!f.kind.trim()) errors[`decoder.fields.${i}.kind`] = 'Type requis';
    });
  }
  return errors;
}

function KindInput({ value, onChange, id, ...rest }: { value: string; onChange: (v: string) => void; id?: string; 'aria-invalid'?: boolean }) {
  return (
    <>
      <Input id={id} list="measurement-kinds" value={value} onChange={(e) => onChange(e.target.value)} placeholder="temperature" {...rest} />
    </>
  );
}

export function KindsDatalist() {
  const kinds = useQuery({ queryKey: keys.kinds, queryFn: api.kinds, staleTime: Infinity });
  return (
    <datalist id="measurement-kinds">
      {(kinds.data ?? []).map((k) => (
        <option key={k.key} value={k.key}>
          {k.label} ({k.unit})
        </option>
      ))}
    </datalist>
  );
}

export function BindingEditor({
  value,
  onChange,
  serverError,
  samplePayload,
}: {
  value: BindingInput;
  onChange: (v: BindingInput) => void;
  serverError?: unknown;
  samplePayload?: string;
}) {
  const [payload, setPayload] = useState(samplePayload ?? '');
  const [preview, setPreview] = useState<PreviewResult | null>(null);
  const local = validateBinding(value);
  const server = serverError instanceof ApiError ? serverError : null;
  const err = (field: string) => local[field] ?? server?.fieldMessage(field);
  const decoder = value.decoder;
  const setDecoder = (d: DecoderConfig) => onChange({ ...value, decoder: d });

  const test = useMutation({
    mutationFn: () => api.previewDecoder(decoder, payload),
    onSuccess: setPreview,
  });

  const setFormat = (format: DecoderConfig['format']) => {
    if (format === 'auto') setDecoder({ format: 'auto' });
    if (format === 'number') setDecoder({ format: 'number', kind: 'temperature' });
    if (format === 'json') setDecoder({ format: 'json', fields: [{ path: '', kind: 'temperature' }] });
    if (format === 'ignore') setDecoder({ format: 'ignore' });
  };

  const updateField = (i: number, patch: Partial<FieldMapping>) => {
    if (decoder.format !== 'json') return;
    setDecoder({ ...decoder, fields: decoder.fields.map((f, j) => (j === i ? { ...f, ...patch } : f)) });
  };

  const addSuggestion = (path: string, kind: string | null) => {
    const fields = decoder.format === 'json' ? decoder.fields.filter((f) => f.path) : [];
    if (fields.some((f) => f.path === path)) return;
    setDecoder({ format: 'json', fields: [...fields, { path, kind: kind ?? '' }], timestamp_path: decoder.format === 'json' ? decoder.timestamp_path : null });
  };

  return (
    <div className="flex flex-col gap-4">
      <KindsDatalist />
      <Field label="Topic MQTT" hint="Topic exact ou filtre avec jokers (+, #)" error={err('topic')}>
        {(p) => <Input {...p} value={value.topic} onChange={(e) => onChange({ ...value, topic: e.target.value })} placeholder="ShellyHTG3/salon" />}
      </Field>
      <Switch
        checked={value.include_subtopics}
        onCheckedChange={(v) => onChange({ ...value, include_subtopics: v })}
        label="Inclure les sous-topics (/#)"
        description="Utile lorsque le topic indiqué est un préfixe (ex. : ShellyHTG3/salon/status/temperature:0)."
      />
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Données anciennes après (minutes)" hint="Selon la fréquence d'émission du capteur" error={err('stale_after_seconds')}>
          {(p) => (
            <Input
              {...p}
              type="number"
              min={1}
              value={Math.round(value.stale_after_seconds / 60)}
              onChange={(e) => onChange({ ...value, stale_after_seconds: Math.max(0, Number(e.target.value)) * 60 })}
            />
          )}
        </Field>
        <Field label="Hors ligne présumé après (minutes)" error={err('offline_after_seconds')}>
          {(p) => (
            <Input
              {...p}
              type="number"
              min={1}
              value={Math.round(value.offline_after_seconds / 60)}
              onChange={(e) => onChange({ ...value, offline_after_seconds: Math.max(0, Number(e.target.value)) * 60 })}
            />
          )}
        </Field>
      </div>

      <Field label="Interprétation du payload" hint={formatHints[decoder.format]}>
        {(p) => (
          <Select {...p} value={decoder.format} onChange={(e) => setFormat(e.target.value as DecoderConfig['format'])}>
            <option value="auto">Automatique (formats non ambigus uniquement)</option>
            <option value="number">Valeur numérique simple</option>
            <option value="json">Champs d'un objet JSON</option>
            <option value="ignore">Ignorer (visible dans l'explorateur MQTT uniquement)</option>
          </Select>
        )}
      </Field>

      {decoder.format === 'auto' && (
        <Field label="Type pour une valeur numérique seule (facultatif)" hint="Sans type, un nombre seul est considéré comme ambigu et ignoré.">
          {(p) => <KindInput {...p} value={decoder.kind ?? ''} onChange={(v) => setDecoder({ format: 'auto', kind: v || null })} />}
        </Field>
      )}

      {decoder.format === 'number' && (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
          <Field label="Type de mesure" error={err('decoder.kind')}>
            {(p) => <KindInput {...p} value={decoder.kind} onChange={(v) => setDecoder({ ...decoder, kind: v })} />}
          </Field>
          <Field label="Unité source" hint="ex. : °C, °F, kW">
            {(p) => <Input {...p} value={decoder.unit ?? ''} onChange={(e) => setDecoder({ ...decoder, unit: e.target.value || null })} />}
          </Field>
          <Field label="Facteur">
            {(p) => (
              <Input {...p} type="number" step="any" value={decoder.scale ?? ''} onChange={(e) => setDecoder({ ...decoder, scale: e.target.value === '' ? null : Number(e.target.value) })} />
            )}
          </Field>
        </div>
      )}

      {decoder.format === 'json' && (
        <div className="flex flex-col gap-2">
          <p className="text-sm font-medium text-ink">Champs extraits</p>
          {err('decoder.fields') && <p className="text-xs text-critical">{err('decoder.fields')}</p>}
          {decoder.fields.map((f, i) => (
            <div key={i} className="grid grid-cols-[1fr_1fr_5rem_auto] items-end gap-2">
              <Field label={i === 0 ? 'Chemin (points)' : <span className="sr-only">Chemin</span>} error={err(`decoder.fields.${i}.path`)}>
                {(p) => <Input {...p} value={f.path} onChange={(e) => updateField(i, { path: e.target.value })} placeholder="params.temperature:0.tC" />}
              </Field>
              <Field label={i === 0 ? 'Type' : <span className="sr-only">Type</span>} error={err(`decoder.fields.${i}.kind`)}>
                {(p) => <KindInput {...p} value={f.kind} onChange={(v) => updateField(i, { kind: v })} />}
              </Field>
              <Field label={i === 0 ? 'Unité' : <span className="sr-only">Unité</span>}>
                {(p) => <Input {...p} value={f.unit ?? ''} onChange={(e) => updateField(i, { unit: e.target.value || null })} placeholder="auto" />}
              </Field>
              <Button
                variant="ghost"
                size="icon"
                aria-label="Retirer ce champ"
                onClick={() => setDecoder({ ...decoder, fields: decoder.fields.filter((_, j) => j !== i) })}
              >
                <Trash2 className="size-4" />
              </Button>
            </div>
          ))}
          <div className="flex flex-wrap gap-2">
            <Button size="sm" onClick={() => setDecoder({ ...decoder, fields: [...decoder.fields, { path: '', kind: '' }] })}>
              <Plus className="size-4" aria-hidden /> Ajouter un champ
            </Button>
          </div>
          <Field label="Chemin de l'horodatage (facultatif)" hint="Époque en secondes/millisecondes ou date ISO 8601">
            {(p) => <Input {...p} value={decoder.timestamp_path ?? ''} onChange={(e) => setDecoder({ ...decoder, timestamp_path: e.target.value || null })} placeholder="params.ts" />}
          </Field>
        </div>
      )}

      <div className="flex flex-col gap-2 rounded-xl border border-line bg-surface-2 p-3">
        <Field label="Tester avec un payload réel" hint="Copiez un message depuis l'explorateur MQTT. Rien n'est enregistré.">
          {(p) => <Textarea {...p} value={payload} onChange={(e) => setPayload(e.target.value)} placeholder='{"id":0,"tC":21.6,"tF":70.9}' />}
        </Field>
        <div>
          <Button size="sm" onClick={() => test.mutate()} loading={test.isPending} disabled={!payload.trim()}>
            <FlaskConical className="size-4" aria-hidden /> Tester le décodage
          </Button>
        </div>
        {test.isError && <FormError message={errorMessage(test.error)} />}
        {preview && <PreviewView preview={preview} onSuggestion={addSuggestion} />}
      </div>
      {server && server.fields.length === 0 && <FormError message={server.message} />}
    </div>
  );
}

const formatHints: Record<DecoderConfig['format'], string> = {
  auto: 'Reconnaît temperature/humidity, tC/rh (Shelly) et un nombre seul si un type est défini ; ignore tout format ambigu.',
  number: 'Le payload complet est un nombre, ex. : 21.7',
  json: 'Extrait un ou plusieurs champs, ex. : {"temperature":21.7,"humidity":48}',
  ignore: "Les messages restent visibles dans l'explorateur MQTT mais ne produisent aucune mesure.",
};

function PreviewView({ preview, onSuggestion }: { preview: PreviewResult; onSuggestion: (path: string, kind: string | null) => void }) {
  return (
    <div className="flex flex-col gap-2 text-sm" aria-live="polite">
      <p className="text-ink-2">Type de payload détecté : {preview.payload_kind}</p>
      {preview.config_errors.length > 0 && <FormError message={preview.config_errors.map((e) => `${e.field} : ${e.message}`).join(' ; ')} />}
      {preview.error && <FormError message={`Message rejeté : ${preview.error}`} />}
      {preview.outcome?.ignored_reason && <p className="text-ink-2">Ignoré : {preview.outcome.ignored_reason}</p>}
      {preview.outcome && preview.outcome.values.length > 0 && (
        <ul className="flex flex-col gap-1">
          {preview.outcome.values.map((v) => (
            <li key={v.kind} className="text-good">
              ✓ {kindLabel(v.kind)} = <strong className="text-ink">{formatNumber(v.value, 2)} {v.unit}</strong>
              {v.source_path && <span className="text-muted"> (champ {v.source_path})</span>}
            </li>
          ))}
        </ul>
      )}
      {preview.outcome?.warnings.map((w) => (
        <p key={w} className="text-ink-2">
          ⚠ {w}
        </p>
      ))}
      {preview.suggestions.length > 0 && (
        <div>
          <p className="mb-1 text-ink-2">Champs numériques détectés (cliquer pour les ajouter) :</p>
          <div className="flex flex-wrap gap-1.5">
            {preview.suggestions.map((s) => (
              <button
                key={s.path}
                type="button"
                onClick={() => onSuggestion(s.path, s.suggested_kind)}
                className="rounded-md border border-line bg-surface px-2 py-1 font-mono text-xs text-ink hover:border-accent"
              >
                {s.path} = {s.value}
                {s.suggested_kind ? ` → ${s.suggested_kind}` : ''}
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
