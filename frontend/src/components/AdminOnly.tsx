import type { ReactNode } from 'react';
import { useAuth } from '@/hooks/useAuth';

/** Affiche son contenu uniquement pour les administrateurs. */
export function AdminOnly({ children, fallback = null }: { children: ReactNode; fallback?: ReactNode }) {
  const { isAdmin } = useAuth();
  return <>{isAdmin ? children : fallback}</>;
}

export function AdminNotice() {
  return (
    <p className="rounded-lg border border-line bg-surface-2 px-3 py-2 text-sm text-ink-2">
      Consultation seule : la modification est réservée aux administrateurs.
    </p>
  );
}
