import { renderHook, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import { Dialog } from '@/components/ui/dialog';
import { useTheme } from '@/hooks/useTheme';
import { motionReduced, useFirstReveal, useValueChange } from '@/lib/motion';
import { renderWithProviders } from './utils';

const next = { system: 'reduced', reduced: 'full', full: 'system' } as const;

function MotionToggle() {
  const { motion, setMotion } = useTheme();
  return (
    <button type="button" onClick={() => setMotion(next[motion])}>
      Animations : {motion}
    </button>
  );
}

/** Système qui demande moins d'animations (Windows : « Afficher les animations » décoché). */
function systemReduces(reduce: boolean) {
  const original = window.matchMedia;
  window.matchMedia = ((query: string) => ({ ...original(query), matches: reduce && query.includes('reduce') })) as typeof window.matchMedia;
  return () => {
    window.matchMedia = original;
  };
}

afterEach(() => {
  localStorage.removeItem('shd-motion');
  delete document.documentElement.dataset.motion;
});

describe('choix des animations', () => {
  it("suit le système par défaut, puis coupe ou force les animations de l'appareil", async () => {
    const restore = systemReduces(true);
    try {
      renderWithProviders(<MotionToggle />);
      expect(document.documentElement.dataset.motion).toBe('system');
      expect(motionReduced()).toBe(true);
      await userEvent.click(screen.getByRole('button', { name: 'Animations : system' }));
      expect(document.documentElement.dataset.motion).toBe('reduced');
      expect(localStorage.getItem('shd-motion')).toBe('reduced');
      expect(motionReduced()).toBe(true);
      // « Toujours » : animations malgré le réglage du système.
      await userEvent.click(screen.getByRole('button', { name: 'Animations : reduced' }));
      expect(document.documentElement.dataset.motion).toBe('full');
      expect(motionReduced()).toBe(false);
    } finally {
      restore();
    }
    expect(motionReduced()).toBe(false);
  });

  it('relit le choix enregistré au démarrage', () => {
    localStorage.setItem('shd-motion', 'reduced');
    renderWithProviders(<MotionToggle />);
    expect(screen.getByRole('button', { name: 'Animations : reduced' })).toBeInTheDocument();
    expect(document.documentElement.dataset.motion).toBe('reduced');
  });
});

describe('suivi des valeurs en direct', () => {
  it("ne rejoue rien au premier affichage, puis donne le sens de chaque variation", () => {
    const { result, rerender } = renderHook(({ v }: { v: number | null }) => useValueChange(v), { initialProps: { v: 21.5 as number | null } });
    expect(result.current).toEqual({ key: 0, direction: null });
    rerender({ v: 21.5 });
    expect(result.current.key).toBe(0);
    rerender({ v: 22 });
    expect(result.current).toEqual({ key: 1, direction: 'up' });
    rerender({ v: 21 });
    expect(result.current).toEqual({ key: 2, direction: 'down' });
    // Valeur absente (capteur muet) : pas d'animation, ni à l'arrivée de la suivante.
    rerender({ v: null });
    rerender({ v: 20 });
    expect(result.current.key).toBe(2);
  });

  it("n'anime le premier tracé qu'une fois les données arrivées, puis plus jamais", () => {
    const { result, rerender } = renderHook(({ ready }: { ready: boolean }) => useFirstReveal(ready, 50), { initialProps: { ready: false } });
    expect(result.current).toBe(false);
    rerender({ ready: true });
    expect(result.current).toBe(true);
    return new Promise<void>((resolve) =>
      setTimeout(() => {
        rerender({ ready: true });
        expect(result.current).toBe(false);
        resolve();
      }, 80),
    );
  });

  it('ne joue aucun tracé animé quand les mouvements sont réduits', () => {
    document.documentElement.dataset.motion = 'reduced';
    const { result } = renderHook(() => useFirstReveal(true));
    expect(result.current).toBe(false);
  });
});

describe('fenêtres animées', () => {
  it("garde le rôle dialog et porte l'état d'ouverture lu par les animations", () => {
    renderWithProviders(
      <Dialog open onOpenChange={() => undefined} title="Réglages">
        contenu
      </Dialog>,
    );
    const dialog = screen.getByRole('dialog', { name: 'Réglages' });
    expect(dialog).toHaveClass('dialog-sheet');
    expect(dialog).toHaveAttribute('data-state', 'open');
  });
});
