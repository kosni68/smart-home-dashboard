import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Braces, Send } from 'lucide-react';
import { useState, type Ref } from 'react';
import { Link } from 'react-router';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Field, FormError, Input, Select, Textarea } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { useToast } from '@/hooks/useToast';

export interface PublishDraft {
  topic: string;
  payload: string;
}

/** Publication manuelle d'un message ; le topic et le payload sont tenus par la page. */
export function PublishCard({
  draft,
  onChange,
  enabled,
  payloadRef,
}: {
  draft: PublishDraft;
  onChange: (draft: PublishDraft) => void;
  enabled: boolean;
  payloadRef?: Ref<HTMLTextAreaElement>;
}) {
  const qc = useQueryClient();
  const { push } = useToast();
  const [qos, setQos] = useState(0);
  const [retain, setRetain] = useState(false);
  const [jsonError, setJsonError] = useState<string | null>(null);
  const send = useMutation({
    mutationFn: () => api.publishMqtt({ topic: draft.topic.trim(), payload: draft.payload, qos, retain }),
    onSuccess: () => {
      push({ title: 'Message publié', message: draft.topic.trim(), tone: 'success' });
      void qc.invalidateQueries({ queryKey: keys.explorerTopics });
    },
  });
  const fieldError = (field: string) => (send.error instanceof ApiError ? send.error.fieldMessage(field) : undefined);
  const generalError = send.error && !(send.error instanceof ApiError && send.error.fields.length > 0) ? errorMessage(send.error) : null;

  const formatJson = () => {
    try {
      onChange({ ...draft, payload: JSON.stringify(JSON.parse(draft.payload), null, 2) });
      setJsonError(null);
    } catch {
      setJsonError("Le payload n'est pas un JSON valide.");
    }
  };

  return (
    <Card>
      <CardHeader title="Publier un message" icon={<Send className="size-4" aria-hidden />} />
      <CardBody>
        {!enabled && (
          <p className="mb-4 rounded-lg bg-warning-soft p-3 text-sm text-ink">
            Publication désactivée : activez « Autoriser l'envoi de commandes MQTT aux équipements » dans{' '}
            <Link to="/settings?tab=security" className="text-accent hover:underline">
              Configuration › Sécurité
            </Link>
            .
          </p>
        )}
        <form
          className="flex flex-col gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            send.mutate();
          }}
        >
          <Field label="Topic" error={fieldError('topic')} hint="Sans joker (+ ou #). Le topic sélectionné dans l'arbre est repris automatiquement.">
            {(props) => <Input {...props} value={draft.topic} onChange={(e) => onChange({ ...draft, topic: e.target.value })} className="font-mono" autoComplete="off" spellCheck={false} />}
          </Field>
          <Field
            label="Payload"
            error={fieldError('payload') ?? jsonError ?? undefined}
            hint={retain && draft.payload === '' ? 'Un message vide et retenu efface le message retenu du topic.' : 'Texte, nombre ou JSON (32 Ko maximum).'}
          >
            {(props) => (
              <Textarea
                {...props}
                ref={payloadRef}
                value={draft.payload}
                onChange={(e) => {
                  setJsonError(null);
                  onChange({ ...draft, payload: e.target.value });
                }}
                spellCheck={false}
                rows={5}
              />
            )}
          </Field>
          <div className="flex flex-wrap items-end gap-4">
            <Field label="QoS" error={fieldError('qos')} className="w-28">
              {(props) => (
                <Select {...props} value={qos} onChange={(e) => setQos(Number(e.target.value))}>
                  <option value={0}>0</option>
                  <option value={1}>1</option>
                  <option value={2}>2</option>
                </Select>
              )}
            </Field>
            <div className="pb-2">
              <Switch checked={retain} onCheckedChange={setRetain} label="Retenu (retain)" />
            </div>
          </div>
          <FormError message={generalError} />
          <div className="flex flex-wrap justify-end gap-2">
            <Button variant="ghost" onClick={formatJson} disabled={draft.payload.trim() === ''}>
              <Braces className="size-4" aria-hidden /> Formater le JSON
            </Button>
            <Button type="submit" variant="primary" loading={send.isPending} disabled={!enabled || draft.topic.trim() === ''}>
              <Send className="size-4" aria-hidden /> Publier
            </Button>
          </div>
        </form>
      </CardBody>
    </Card>
  );
}
