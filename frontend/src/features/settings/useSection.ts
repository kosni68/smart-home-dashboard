import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { ApiError } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { useToast } from '@/hooks/useToast';
import type { Settings } from '@/types/api';

/** Édition locale d'une section de paramètres puis enregistrement atomique. */
export function useSection<K extends keyof Settings>(section: K) {
  const qc = useQueryClient();
  const { push } = useToast();
  const query = useQuery({ queryKey: keys.settings, queryFn: api.settings });
  const remote = query.data?.[section] as Settings[K] | undefined;
  const [draft, setDraft] = useState<Settings[K] | undefined>(remote);
  const [dirty, setDirty] = useState(false);

  useEffect(() => {
    if (!dirty && remote) setDraft(remote);
  }, [remote, dirty]);

  const save = useMutation({
    mutationFn: (value: Settings[K]) => api.updateSettings(section, value),
    onSuccess: () => {
      setDirty(false);
      push({ title: 'Paramètres enregistrés', tone: 'success' });
      void qc.invalidateQueries({ queryKey: keys.settings });
    },
  });

  const update = (patch: Partial<Settings[K]>) => {
    setDraft((d) => (d ? { ...d, ...patch } : d));
    setDirty(true);
  };

  const reset = () => {
    setDraft(remote);
    setDirty(false);
    save.reset();
  };

  const error = save.error instanceof ApiError ? save.error : null;
  return {
    query,
    meta: query.data?.meta,
    draft,
    update,
    dirty,
    reset,
    save: () => draft && save.mutate(draft),
    saving: save.isPending,
    error,
    rawError: save.error,
    fieldError: (field: string) => error?.fieldMessage(field),
  };
}
