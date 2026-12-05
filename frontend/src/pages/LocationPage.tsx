import { useQuery } from '@tanstack/react-query';
import { BatteryMedium, ExternalLink, Gauge, MapPin, Mountain, Settings2, Smartphone, Target } from 'lucide-react';
import { useMemo, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Card } from '@/components/ui/card';
import { dayBounds, formatDistance, formatMeters, formatSpeed, localDay, osmLink, trackDistance, trackerColors } from '@/features/location/geo';
import { LocationMap } from '@/features/location/LocationMap';
import { useAuth } from '@/hooks/useAuth';
import { cn } from '@/lib/cn';
import type { LocationTracker } from '@/types/api';

/** Au-delà, le téléphone est signalé comme silencieux (application arrêtée, hors réseau...). */
const SILENT_AFTER_MS = 60 * 60 * 1000;

const settingsLink = 'inline-flex items-center gap-1.5 text-sm font-medium text-accent-ink hover:underline';

export function LocationPage() {
  const { isAdmin } = useAuth();
  const trackers = useQuery({ queryKey: keys.locationTrackers, queryFn: api.locationTrackers });
  const [chosen, setChosen] = useState<string | null>(null);
  const [day, setDay] = useState(() => localDay());

  const list = useMemo(() => trackers.data ?? [], [trackers.data]);
  const colors = useMemo(() => trackerColors(list), [list]);
  // Par défaut, le premier téléphone qui a déjà envoyé une position.
  const selectedId = list.some((t) => t.id === chosen) ? chosen : (list.find((t) => t.last_point)?.id ?? list[0]?.id ?? null);
  const bounds = useMemo(() => dayBounds(day), [day]);
  const track = useQuery({
    queryKey: keys.locationTrack(selectedId ?? '', bounds.from, bounds.to),
    queryFn: () => api.locationTrack(selectedId!, bounds.from, bounds.to),
    enabled: selectedId !== null,
  });
  const points = useMemo(() => track.data?.points ?? [], [track.data]);
  const selected = list.find((t) => t.id === selectedId) ?? null;

  const manage = isAdmin ? (
    <Link to="/settings?tab=location" className={settingsLink}>
      <Settings2 className="size-4" aria-hidden />
      Gérer les téléphones
    </Link>
  ) : undefined;

  return (
    <>
      <PageHeader title="Localisation" description="Dernière position des téléphones suivis et trajet de la journée." actions={list.length > 0 ? manage : undefined} />
      {trackers.isLoading ? (
        <LoadingState rows={2} />
      ) : trackers.isError ? (
        <ErrorState error={trackers.error} onRetry={() => void trackers.refetch()} />
      ) : list.length === 0 ? (
        <EmptyState
          icon={<Smartphone className="size-6" aria-hidden />}
          title="Aucun téléphone suivi"
          description="Installez l'application Android « Localisation Maison » sur le téléphone, puis ajoutez-le dans Configuration › Localisation pour obtenir son QR code de configuration."
          action={manage}
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-[minmax(16rem,20rem)_1fr]">
          <ul className="flex flex-col gap-3" aria-label="Téléphones suivis">
            {list.map((t) => (
              <li key={t.id}>
                <TrackerCard tracker={t} color={colors.get(t.id)!} selected={t.id === selectedId} onSelect={() => setChosen(t.id)} />
              </li>
            ))}
          </ul>
          <Card className="flex min-w-0 flex-col overflow-hidden">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-4 py-3">
              <label className="flex items-center gap-2 text-sm text-ink-2">
                Trajet {selected ? `de ${selected.name}` : ''} le
                <input
                  type="date"
                  value={day}
                  max={localDay()}
                  onChange={(e) => e.target.value && setDay(e.target.value)}
                  className="h-8 rounded-lg border border-line bg-surface px-2 text-sm text-ink"
                />
              </label>
              <p className="text-sm text-ink-2" aria-live="polite">
                {track.isLoading
                  ? 'Chargement du trajet…'
                  : track.isError
                    ? 'Trajet indisponible'
                    : points.length === 0
                      ? 'Aucun relevé ce jour-là'
                      : `${points.length.toLocaleString('fr-FR')} relevé${points.length > 1 ? 's' : ''} · ${formatDistance(trackDistance(points))} parcourus`}
              </p>
              {track.data?.truncated && <Badge tone="warning">Seuls les relevés les plus récents sont affichés</Badge>}
            </div>
            <div className="h-[60vh] min-h-80">
              <LocationMap
                trackers={list}
                colors={colors}
                selectedId={selectedId}
                track={points}
                fitKey={`${selectedId}:${day}:${track.data ? 'trajet' : 'attente'}`}
                onSelect={setChosen}
              />
            </div>
          </Card>
        </div>
      )}
    </>
  );
}

function TrackerCard({ tracker: t, color, selected, onSelect }: { tracker: LocationTracker; color: string; selected: boolean; onSelect: () => void }) {
  const p = t.last_point;
  const silent = t.enabled && (!t.last_seen_at || Date.now() - Date.parse(t.last_seen_at) > SILENT_AFTER_MS);
  return (
    <Card className={cn('overflow-hidden transition-shadow', selected && 'ring-2 ring-accent')}>
      <button type="button" onClick={onSelect} aria-pressed={selected} className="flex w-full flex-col gap-2 p-4 text-left">
        <span className="flex items-center gap-2">
          <span className="size-3 shrink-0 rounded-full ring-2 ring-surface" style={{ backgroundColor: color }} aria-hidden />
          <span className="min-w-0 flex-1 truncate font-medium text-ink">{t.name}</span>
          {!t.enabled ? <Badge>Suivi désactivé</Badge> : silent && <Badge tone="warning">Silencieux</Badge>}
        </span>
        {p ? (
          <span className="text-sm text-ink-2">
            Position <TimeAgo iso={p.recorded_at} />
          </span>
        ) : (
          <span className="text-sm text-ink-2">Aucune position reçue</span>
        )}
        {p && (
          <span className="grid grid-cols-2 gap-x-3 gap-y-1 text-xs text-ink-2">
            <Detail icon={<Target className="size-3.5" aria-hidden />} label="Précision" value={formatMeters(p.accuracy, '± ')} />
            <Detail icon={<Gauge className="size-3.5" aria-hidden />} label="Vitesse" value={formatSpeed(p.speed)} />
            <Detail icon={<Mountain className="size-3.5" aria-hidden />} label="Altitude" value={formatMeters(p.altitude)} />
            <Detail icon={<BatteryMedium className="size-3.5" aria-hidden />} label="Batterie" value={p.battery === null ? '—' : `${p.battery} %`} />
          </span>
        )}
      </button>
      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-line px-4 py-2 text-xs text-muted">
        <span>{t.last_seen_at ? <TimeAgo iso={t.last_seen_at} prefix="Dernier envoi " /> : 'Jamais connecté'}</span>
        {p && (
          <a href={osmLink(p)} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 text-accent-ink hover:underline">
            <MapPin className="size-3.5" aria-hidden />
            OpenStreetMap
            <ExternalLink className="size-3" aria-hidden />
            <span className="sr-only">(nouvel onglet)</span>
          </a>
        )}
      </div>
    </Card>
  );
}

function Detail({ icon, label, value }: { icon: ReactNode; label: string; value: string }) {
  return (
    <span className="flex items-center gap-1.5" title={label}>
      {icon}
      <span className="sr-only">{label} :</span>
      <span className="tabular text-ink">{value}</span>
    </span>
  );
}
