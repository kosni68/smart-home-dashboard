import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { DoorClosed, Home, TreePalm, type LucideIcon } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { TimeAgo } from '@/components/status';
import { Dialog } from '@/components/ui/dialog';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import type { HouseMode, HouseState } from '@/types/api';

export const houseModes: Record<HouseMode, { label: string; icon: LucideIcon; description: string }> = {
  home: { label: 'Présent', icon: Home, description: 'Quelqu’un est à la maison' },
  away: { label: 'Absent', icon: DoorClosed, description: 'Maison inoccupée pour la journée' },
  vacation: { label: 'Vacances', icon: TreePalm, description: 'Absence prolongée' },
};

export const houseModeOrder: HouseMode[] = ['home', 'away', 'vacation'];

/** Origine lisible d'un changement de mode. */
export function describeChange(changedBy: string): string {
  if (changedBy.startsWith('user:')) return `par ${changedBy.slice(5)}`;
  if (changedBy.startsWith('automation')) return 'par un scénario';
  if (changedBy === 'matter') return 'par commande vocale';
  return 'au démarrage';
}

/** Mode courant et changement de mode (réservé aux administrateurs). */
export function useHouseMode() {
  const qc = useQueryClient();
  const { canView } = useAuth();
  const { push } = useToast();
  const house = useQuery({ queryKey: keys.house, queryFn: api.house, enabled: canView, staleTime: 60_000 });
  const set = useMutation({
    mutationFn: (mode: HouseMode) => api.setHouseMode(mode),
    onSuccess: (state) => {
      qc.setQueryData(keys.house, state);
      qc.setQueryData(keys.overview, (old: { house: HouseState } | undefined) => (old ? { ...old, house: state } : old));
    },
    onError: (e) => push({ title: 'Changement de mode refusé', message: errorMessage(e), tone: 'error' }),
  });
  return { house: house.data, set };
}

/** Choix du mode : trois boutons exclusifs, désactivés pour les lecteurs. */
export function HouseModeSelector({ large = false, onChanged }: { large?: boolean; onChanged?: () => void }) {
  const { isAdmin } = useAuth();
  const { house, set } = useHouseMode();
  return (
    <div role="radiogroup" aria-label="Mode de la maison" className={cn('grid grid-cols-3 gap-2', large && 'gap-3')}>
      {houseModeOrder.map((mode) => {
        const { label, icon: Icon, description } = houseModes[mode];
        const active = house?.mode === mode;
        return (
          <button
            key={mode}
            type="button"
            role="radio"
            aria-checked={active}
            disabled={!isAdmin || set.isPending || !house}
            title={isAdmin ? description : 'Réservé aux administrateurs'}
            onClick={() => !active && set.mutate(mode, { onSuccess: onChanged })}
            className={cn(
              'flex flex-col items-center gap-1 rounded-xl border px-2 text-sm font-medium transition-colors disabled:cursor-not-allowed',
              large ? 'py-4 text-base' : 'py-3',
              active ? 'border-accent bg-accent-soft text-accent-ink' : 'border-line bg-surface text-ink-2 enabled:hover:bg-surface-2 enabled:hover:text-ink',
              !isAdmin && !active && 'opacity-60',
            )}
          >
            <Icon className={large ? 'size-7' : 'size-5'} aria-hidden />
            {label}
          </button>
        );
      })}
    </div>
  );
}

/** Indicateur compact de l'en-tête ; ouvre le choix du mode. */
export function HouseModeButton() {
  const { house } = useHouseMode();
  const [open, setOpen] = useState(false);
  if (!house) return null;
  const { label, icon: Icon } = houseModes[house.mode];
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className={cn(
          'inline-flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-sm hover:bg-surface-2',
          house.mode === 'home' ? 'text-ink-2' : 'font-medium text-accent-ink',
        )}
        aria-label={`Mode de la maison : ${label} (changer)`}
        title={`Mode de la maison : ${label}`}
      >
        <Icon className="size-4.5" aria-hidden />
        <span className="hidden sm:inline">{label}</span>
      </button>
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title="Mode de la maison"
        description="Utilisé par les scénarios : par exemple, n'être prévenu des mouvements filmés qu'en mode Absent ou Vacances."
      >
        <div className="flex flex-col gap-3">
          <HouseModeSelector onChanged={() => setOpen(false)} />
          <p className="text-xs text-muted">
            Mode « {houseModes[house.mode].label} » choisi {describeChange(house.changed_by)} <TimeAgo iso={house.since} />.
          </p>
        </div>
      </Dialog>
    </>
  );
}
