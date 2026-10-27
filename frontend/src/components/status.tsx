import { AlertOctagon, AlertTriangle, CheckCircle2, CircleDashed, CircleOff, Clock, HelpCircle, Loader2, XCircle, type LucideIcon } from 'lucide-react';
import { useNow } from '@/hooks/useNow';
import { formatAgo, formatDateTime, healthLabels } from '@/lib/format';
import type { CameraState, CommandRecord, MqttState, SensorHealth, Severity } from '@/types/api';
import { Badge, type Tone } from './ui/badge';

interface StatusDef {
  tone: Tone;
  icon: LucideIcon;
  label: string;
}

/** Badge d'état : toujours une icône et un libellé, jamais la couleur seule. */
export function StatusBadge({ def, className }: { def: StatusDef; className?: string }) {
  const Icon = def.icon;
  return (
    <Badge tone={def.tone} className={className}>
      <Icon className={`size-3.5 ${iconColor[def.tone]}`} aria-hidden />
      {def.label}
    </Badge>
  );
}

const iconColor: Record<Tone, string> = {
  neutral: 'text-muted',
  accent: 'text-accent',
  good: 'text-good',
  warning: 'text-warning',
  serious: 'text-serious',
  critical: 'text-critical',
};

export const sensorHealthStatus = (h: SensorHealth): StatusDef =>
  ({
    ok: { tone: 'good', icon: CheckCircle2, label: healthLabels.ok },
    stale: { tone: 'warning', icon: Clock, label: healthLabels.stale },
    offline: { tone: 'critical', icon: XCircle, label: healthLabels.offline },
    no_data: { tone: 'neutral', icon: CircleDashed, label: healthLabels.no_data },
    invalid: { tone: 'serious', icon: AlertTriangle, label: healthLabels.invalid },
    disabled: { tone: 'neutral', icon: CircleOff, label: healthLabels.disabled },
  })[h] as StatusDef;

export const mqttStatus = (s: MqttState): StatusDef =>
  ({
    connected: { tone: 'good', icon: CheckCircle2, label: 'Connecté' },
    connecting: { tone: 'accent', icon: Loader2, label: 'Connexion…' },
    disconnected: { tone: 'critical', icon: XCircle, label: 'Déconnecté' },
    auth_failed: { tone: 'critical', icon: AlertOctagon, label: 'Identifiants refusés' },
    not_configured: { tone: 'warning', icon: AlertTriangle, label: 'Non configuré' },
    disabled: { tone: 'neutral', icon: CircleOff, label: 'Désactivé' },
  })[s] as StatusDef;

export const cameraStatus = (s: CameraState): StatusDef =>
  ({
    online: { tone: 'good', icon: CheckCircle2, label: 'Joignable' },
    unreachable: { tone: 'critical', icon: XCircle, label: 'Injoignable' },
    disabled: { tone: 'neutral', icon: CircleOff, label: 'Désactivée' },
    unknown: { tone: 'neutral', icon: HelpCircle, label: 'Vérification…' },
  })[s] as StatusDef;

export const severityStatus = (s: Severity): StatusDef =>
  ({
    debug: { tone: 'neutral', icon: CircleDashed, label: 'Débogage' },
    info: { tone: 'accent', icon: CheckCircle2, label: 'Info' },
    warning: { tone: 'warning', icon: AlertTriangle, label: 'Avertissement' },
    error: { tone: 'serious', icon: XCircle, label: 'Erreur' },
    critical: { tone: 'critical', icon: AlertOctagon, label: 'Critique' },
  })[s] as StatusDef;

export const commandStatus = (s: CommandRecord['status']): StatusDef =>
  ({
    pending: { tone: 'accent', icon: Loader2, label: 'En préparation' },
    sent: { tone: 'accent', icon: Clock, label: 'Envoyée, en attente de confirmation' },
    confirmed: { tone: 'good', icon: CheckCircle2, label: 'Confirmée' },
    timeout: { tone: 'warning', icon: AlertTriangle, label: 'Non confirmée (délai dépassé)' },
    failed: { tone: 'critical', icon: XCircle, label: 'Échec' },
    rejected: { tone: 'neutral', icon: CircleOff, label: 'Refusée' },
    unconfirmable: { tone: 'warning', icon: HelpCircle, label: 'Envoyée (aucun retour d’état)' },
  })[s] as StatusDef;

/** Durée relative mise à jour automatiquement, date exacte au survol. */
export function TimeAgo({ iso, prefix }: { iso: string | null | undefined; prefix?: string }) {
  const now = useNow();
  return (
    <time dateTime={iso ?? undefined} title={formatDateTime(iso)} className="tabular">
      {prefix}
      {formatAgo(iso, now)}
    </time>
  );
}
