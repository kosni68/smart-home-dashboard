import { useId, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Trash2 } from 'lucide-react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { Button } from '@/components/ui/button';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, FormError, Textarea } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { formatDay, formatGrains, levelOf, pollenLevels, severities, severityCellClass, symptomLabels, taxa } from '@/lib/pollen';
import type { AllergyEntry, PollenLevels, Symptom } from '@/types/api';

const chip =
  'inline-flex cursor-pointer items-center rounded-full border border-line px-3 py-1.5 text-sm text-ink-2 transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-accent hover:bg-surface-2';

/** Saisie ou modification du ressenti d'un jour. */
export function JournalDialog({
  day,
  entry,
  pollen,
  onClose,
}: {
  day: string | null;
  entry?: AllergyEntry;
  pollen?: PollenLevels;
  onClose: () => void;
}) {
  const formId = useId();
  const qc = useQueryClient();
  const { push } = useToast();
  const [severity, setSeverity] = useState<number | null>(entry?.severity ?? null);
  const [symptoms, setSymptoms] = useState<Symptom[]>(entry?.symptoms ?? []);
  const [medication, setMedication] = useState(entry?.medication ?? false);
  const [note, setNote] = useState(entry?.note ?? '');
  const [confirmDelete, setConfirmDelete] = useState(false);

  const done = (title: string) => {
    void qc.invalidateQueries({ queryKey: keys.allergiesAll });
    push({ title, tone: 'success' });
    onClose();
  };
  const save = useMutation({
    mutationFn: () => api.saveAllergy(day!, { severity: severity!, symptoms, medication, note: note.trim() || null }),
    onSuccess: () => done('Ressenti enregistré'),
  });
  const remove = useMutation({
    mutationFn: () => api.deleteAllergy(day!),
    onSuccess: () => {
      setConfirmDelete(false);
      done('Ressenti supprimé');
    },
    onError: () => setConfirmDelete(false),
  });

  const toggle = (s: Symptom) => setSymptoms((list) => (list.includes(s) ? list.filter((x) => x !== s) : [...list, s]));
  const present = taxa.filter((t) => (levelOf(t.id, pollen?.[t.id]) ?? 0) > 0);

  return (
    <Dialog
      open={day !== null}
      onOpenChange={(open) => !open && onClose()}
      title={day ? `Ressenti du ${formatDay(day)}` : ''}
      description="Notez votre gêne pour la rapprocher des pollens du jour."
      footer={
        <>
          {entry && (
            <Button variant="ghost" className="mr-auto text-critical" onClick={() => setConfirmDelete(true)}>
              <Trash2 className="size-4" aria-hidden /> Supprimer
            </Button>
          )}
          <Button onClick={onClose}>Annuler</Button>
          <Button variant="primary" type="submit" form={formId} disabled={severity === null} loading={save.isPending}>
            Enregistrer
          </Button>
        </>
      }
    >
      <form
        id={formId}
        className="flex flex-col gap-5"
        onSubmit={(e) => {
          e.preventDefault();
          if (severity !== null) save.mutate();
        }}
      >
        <FormError message={save.error ? errorMessage(save.error) : remove.error ? errorMessage(remove.error) : null} />

        <fieldset className="flex flex-col gap-2">
          <legend className="mb-2 text-sm font-medium text-ink">Intensité de la gêne</legend>
          <div className="grid grid-cols-5 gap-1.5">
            {severities.map((s, i) => (
              <label key={s.label} className="block">
                <input type="radio" name="severity" className="peer sr-only" checked={severity === i} onChange={() => setSeverity(i)} />
                <span
                  className={cn(
                    'flex h-full cursor-pointer flex-col items-center gap-0.5 rounded-lg border border-line px-1 py-2 text-center text-xs text-ink-2 transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-accent hover:bg-surface-2',
                    severity === i && cn(severityCellClass[i], 'border-transparent font-medium'),
                  )}
                >
                  <span className="text-base font-semibold tabular">{i}</span>
                  {s.label}
                </span>
              </label>
            ))}
          </div>
        </fieldset>

        <fieldset>
          <legend className="mb-2 text-sm font-medium text-ink">Symptômes</legend>
          <div className="flex flex-wrap gap-1.5">
            {(Object.keys(symptomLabels) as Symptom[]).map((s) => (
              <label key={s}>
                <input type="checkbox" className="peer sr-only" checked={symptoms.includes(s)} onChange={() => toggle(s)} />
                <span className={cn(chip, symptoms.includes(s) && 'border-transparent bg-accent-soft font-medium text-accent-ink')}>{symptomLabels[s]}</span>
              </label>
            ))}
          </div>
        </fieldset>

        <Switch checked={medication} onCheckedChange={setMedication} label="Traitement pris" description="Antihistaminique, collyre, spray nasal…" />

        <Field label="Note" hint="Activités, lieux, ménage, sorties… (1 000 caractères au plus)">
          {(props) => (
            <Textarea {...props} className="font-sans text-sm" maxLength={1000} value={note} onChange={(e) => setNote(e.target.value)} />
          )}
        </Field>

        <div className="rounded-lg bg-surface-2 px-3 py-2 text-sm text-ink-2">
          {!pollen ? (
            'Pollens non enregistrés pour ce jour.'
          ) : present.length === 0 ? (
            'Pollens ce jour-là : niveau nul.'
          ) : (
            <>
              Pollens ce jour-là :{' '}
              {present
                .map((t) => `${t.label.toLowerCase()} ${pollenLevels[levelOf(t.id, pollen[t.id])!].label.toLowerCase()} (${formatGrains(pollen[t.id])})`)
                .join(', ')}
            </>
          )}
        </div>
      </form>

      <ConfirmDialog
        open={confirmDelete}
        onOpenChange={setConfirmDelete}
        title="Supprimer ce ressenti ?"
        description={day ? `Le ressenti du ${formatDay(day)} sera effacé du journal.` : ''}
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => remove.mutate()}
      />
    </Dialog>
  );
}
