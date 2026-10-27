import { AlertCircle, Inbox, PlugZap, RefreshCw } from 'lucide-react';
import type { ReactNode } from 'react';
import { Link } from 'react-router';
import { errorMessage } from '@/api/client';
import { cn } from '@/lib/cn';
import { Button } from './ui/button';

export function Skeleton({ className }: { className?: string }) {
  return <div className={cn('animate-pulse rounded-lg bg-surface-2', className)} aria-hidden />;
}

export function LoadingState({ label = 'Chargement…', rows = 3 }: { label?: string; rows?: number }) {
  return (
    <div role="status" aria-live="polite" className="flex flex-col gap-3">
      <span className="sr-only">{label}</span>
      {Array.from({ length: rows }, (_, i) => (
        <Skeleton key={i} className="h-16 w-full" />
      ))}
    </div>
  );
}

export function ErrorState({ error, onRetry, title = 'Impossible de charger les données' }: { error: unknown; onRetry?: () => void; title?: string }) {
  return (
    <div role="alert" className="flex flex-col items-start gap-3 rounded-xl border border-critical/30 bg-critical-soft p-4 sm:flex-row sm:items-center">
      <AlertCircle className="size-5 shrink-0 text-critical" aria-hidden />
      <div className="min-w-0 flex-1">
        <p className="text-sm font-medium text-ink">{title}</p>
        <p className="text-sm break-words text-ink-2">{errorMessage(error)}</p>
      </div>
      {onRetry && (
        <Button size="sm" onClick={onRetry}>
          <RefreshCw className="size-4" aria-hidden />
          Réessayer
        </Button>
      )}
    </div>
  );
}

export function EmptyState({ title, description, action, icon }: { title: string; description?: ReactNode; action?: ReactNode; icon?: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-2 rounded-xl border border-dashed border-line-strong px-4 py-8 text-center">
      <span className="text-muted">{icon ?? <Inbox className="size-6" aria-hidden />}</span>
      <p className="text-sm font-medium text-ink">{title}</p>
      {description && <div className="max-w-md text-sm text-ink-2">{description}</div>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

/** Module en attente de matériel ou de configuration : aucune donnée fictive. */
export function NotConfigured({
  title = 'Non configuré',
  description,
  steps,
  link,
}: {
  title?: string;
  description: ReactNode;
  steps?: ReactNode[];
  link?: { to: string; label: string };
}) {
  return (
    <div className="flex flex-col gap-3 rounded-2xl border border-dashed border-line-strong bg-surface p-5 sm:p-6">
      <div className="flex items-center gap-2">
        <PlugZap className="size-5 text-muted" aria-hidden />
        <h2 className="text-base font-semibold text-ink">{title}</h2>
      </div>
      <div className="text-sm text-ink-2">{description}</div>
      {steps && steps.length > 0 && (
        <ol className="list-decimal space-y-1 pl-5 text-sm text-ink-2">
          {steps.map((s, i) => (
            <li key={i}>{s}</li>
          ))}
        </ol>
      )}
      {link && (
        <div>
          <Link to={link.to} className="text-sm font-medium text-accent hover:underline">
            {link.label} →
          </Link>
        </div>
      )}
    </div>
  );
}
