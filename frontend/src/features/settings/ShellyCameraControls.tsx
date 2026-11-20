import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { RefreshCw } from 'lucide-react';
import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { Button } from '@/components/ui/button';
import { Field, FormError, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { useToast } from '@/hooks/useToast';
import type { CameraTuning, MotionSensitivity, NightVisionMode } from '@/types/api';

const modeLabels: Record<NightVisionMode, string> = {
  auto: 'Automatique (selon la luminosité)',
  day: 'Jour forcé (couleur, LED infrarouges éteintes)',
  night: 'Nuit forcée (noir et blanc)',
};

const motionLabels: Record<MotionSensitivity, string> = {
  low: 'Faible',
  medium: 'Moyenne',
  high: 'Élevée',
};

const fields = ['night_vision_mode', 'ir_leds', 'light_threshold', 'day_night_sensitivity', 'motion_sensitivity'] as const;

/** Réglages modifiés par rapport à ceux lus sur la caméra. */
export function tuningChanges(current: CameraTuning, draft: CameraTuning): Partial<CameraTuning> {
  const changes: Partial<CameraTuning> = {};
  for (const f of fields) {
    if (draft[f] !== null && draft[f] !== current[f]) Object.assign(changes, { [f]: draft[f] });
  }
  return changes;
}

/**
 * Vision de nuit et sensibilité du mouvement d'une caméra Shelly, lues et
 * appliquées en direct par RPC MQTT (indépendamment du bouton « Enregistrer »
 * des réglages du babyphone).
 */
export function ShellyCameraControls({ prefix, commandsEnabled }: { prefix: string; commandsEnabled: boolean }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const current = useQuery({
    queryKey: [...keys.babyphoneCamera, prefix],
    queryFn: api.babyphoneCameraSettings,
    retry: false,
    refetchOnWindowFocus: false,
    staleTime: 60_000,
  });
  const [draft, setDraft] = useState<CameraTuning | null>(null);
  useEffect(() => {
    if (current.data) setDraft(current.data.settings);
  }, [current.data]);

  const changes = current.data && draft ? tuningChanges(current.data.settings, draft) : {};
  const dirty = Object.keys(changes).length > 0;
  const apply = useMutation({
    mutationFn: () => api.setBabyphoneCameraSettings(changes),
    onSuccess: (view) => {
      qc.setQueryData([...keys.babyphoneCamera, prefix], view);
      push({
        title: 'Réglages appliqués à la caméra',
        message: view.restart_required ? 'La caméra demande un redémarrage pour les prendre en compte.' : undefined,
        tone: 'success',
      });
    },
  });
  const set = (patch: Partial<CameraTuning>) => {
    setDraft((d) => (d ? { ...d, ...patch } : d));
    apply.reset();
  };

  const reload = (
    <Button size="sm" variant="ghost" onClick={() => void current.refetch()} loading={current.isFetching} aria-label="Relire les réglages de la caméra">
      <RefreshCw className="size-4" aria-hidden />
      Relire
    </Button>
  );

  if (current.isLoading) return <p className="text-sm text-ink-2">Lecture des réglages de la caméra « {prefix} »…</p>;
  if (current.error || !current.data || !draft) {
    return (
      <div className="flex flex-col items-start gap-2">
        <FormError message={`Réglages de la caméra illisibles : ${errorMessage(current.error)}`} />
        {reload}
      </div>
    );
  }

  const view = current.data;
  const auto = draft.night_vision_mode === 'auto';
  return (
    <div className="flex flex-col gap-3">
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        {draft.night_vision_mode !== null && (
          <Field label="Vision de nuit">
            {(p) => (
              <Select {...p} value={draft.night_vision_mode ?? ''} onChange={(e) => set({ night_vision_mode: e.target.value as NightVisionMode })}>
                {(Object.keys(modeLabels) as NightVisionMode[]).map((m) => (
                  <option key={m} value={m}>
                    {modeLabels[m]}
                  </option>
                ))}
              </Select>
            )}
          </Field>
        )}
        {draft.motion_sensitivity !== null && (
          <Field label="Sensibilité du mouvement" hint="Détection de la caméra elle-même">
            {(p) => (
              <Select {...p} value={draft.motion_sensitivity ?? ''} onChange={(e) => set({ motion_sensitivity: e.target.value as MotionSensitivity })}>
                {(Object.keys(motionLabels) as MotionSensitivity[]).map((m) => (
                  <option key={m} value={m}>
                    {motionLabels[m]}
                  </option>
                ))}
              </Select>
            )}
          </Field>
        )}
      </div>
      {draft.ir_leds !== null && (
        <Switch
          checked={draft.ir_leds}
          onCheckedChange={(ir_leds) => set({ ir_leds })}
          label="LED infrarouges en mode nuit"
          description="Éteintes : image de nuit bien plus sombre, mais aucun reflet sur une vitre. La caméra ne permet pas de régler leur intensité."
        />
      )}
      {auto && draft.light_threshold !== null && (
        <Field label={`Seuil de luminosité jour/nuit : ${draft.light_threshold}`} hint="Plus bas : la caméra passe en mode nuit plus tard, quand la pièce est plus sombre.">
          {(p) => (
            <input {...p} type="range" min={0} max={100} step={1} value={draft.light_threshold ?? 0} onChange={(e) => set({ light_threshold: Number(e.target.value) })} className="w-full accent-[var(--accent)]" />
          )}
        </Field>
      )}
      {auto && draft.day_night_sensitivity !== null && (
        <Field label={`Sensibilité de la bascule jour/nuit : ${draft.day_night_sensitivity}`} hint="0 : la plus stable (évite les allers-retours, par exemple à la lueur d'une veilleuse) ; 100 : la plus réactive.">
          {(p) => (
            <input
              {...p}
              type="range"
              min={0}
              max={100}
              step={1}
              value={draft.day_night_sensitivity ?? 0}
              onChange={(e) => set({ day_night_sensitivity: Number(e.target.value) })}
              className="w-full accent-[var(--accent)]"
            />
          )}
        </Field>
      )}
      {view.unsupported.length > 0 && <p className="text-xs text-muted">Non annoncés par la caméra : {view.unsupported.join(', ')}.</p>}
      {view.restart_required && <p className="text-xs text-warning">La caméra demande un redémarrage pour appliquer les derniers changements.</p>}
      {!commandsEnabled && (
        <p className="text-xs text-ink-2">
          Lecture seule : l'envoi de commandes MQTT est désactivé dans l'onglet{' '}
          <Link to="/settings?tab=security" className="text-accent hover:underline">
            Sécurité
          </Link>
          .
        </p>
      )}
      <FormError message={apply.error ? errorMessage(apply.error) : null} />
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" size="sm" onClick={() => apply.mutate()} disabled={!dirty || !commandsEnabled} loading={apply.isPending}>
          Appliquer à la caméra
        </Button>
        {dirty && (
          <Button size="sm" variant="ghost" onClick={() => set(view.settings)}>
            Annuler
          </Button>
        )}
        {reload}
      </div>
    </div>
  );
}
