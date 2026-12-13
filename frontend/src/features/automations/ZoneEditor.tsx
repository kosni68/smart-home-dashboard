import { useQuery } from '@tanstack/react-query';
import { lazy, Suspense } from 'react';
import { api, keys } from '@/api/endpoints';
import { TimeAgo } from '@/components/status';
import { Input, Select } from '@/components/ui/form';
import { distanceMeters, formatDistance } from '@/features/location/geo';
import type { Condition, GeoPoint, LocationTracker, Trigger, ZoneEvent } from '@/types/api';

// Leaflet chargé seulement quand une zone est affichée.
const ZoneMap = lazy(async () => ({ default: (await import('@/features/location/ZoneMap')).ZoneMap }));

/** Rayon proposé pour une nouvelle zone : le temps d'ouvrir un portail en arrivant. */
export const DEFAULT_ZONE_RADIUS = 300;
const MIN_RADIUS = 50;
const MAX_RADIUS = 100_000;

type ZoneTrigger = Extract<Trigger, { type: 'zone' }>;
type ZoneCondition = Extract<Condition, { type: 'zone' }>;

export const zoneEventLabels: Record<ZoneEvent, string> = {
  enter: 'arrive dans la zone',
  leave: 'quitte la zone',
};

/** Position de la maison (Configuration › Météo), si elle est renseignée. */
function useHome(): GeoPoint | null {
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const w = settings.data?.weather;
  return w && w.latitude !== null && w.longitude !== null ? { latitude: w.latitude, longitude: w.longitude } : null;
}

function NoTracker({ trackers }: { trackers: LocationTracker[] }) {
  if (trackers.length > 0) return null;
  return (
    <p className="rounded-lg bg-warning-soft p-2 text-sm text-ink">
      Aucun téléphone suivi : installez l'application Localisation Maison et ajoutez le téléphone dans Configuration › Localisation.
    </p>
  );
}

/** Centre, rayon et carte d'une zone, avec la distance actuelle de chaque téléphone. */
function ZoneArea({
  center,
  radius,
  trackers,
  onChange,
}: {
  center: GeoPoint | null | undefined;
  radius: number;
  trackers: LocationTracker[];
  onChange: (area: { center: GeoPoint | null; radius_meters: number }) => void;
}) {
  const home = useHome();
  const effective = center ?? home;
  const set = (patch: Partial<{ center: GeoPoint | null; radius_meters: number }>) => onChange({ center: center ?? null, radius_meters: radius, ...patch });
  // Autre lieu : départ de la maison ou, à défaut, de la dernière position d'un téléphone.
  const startingPoint = (): GeoPoint => {
    if (home) return home;
    const p = trackers.find((t) => t.last_point)?.last_point;
    return p ? { latitude: p.latitude, longitude: p.longitude } : { latitude: 46.6, longitude: 2.4 };
  };
  const located = trackers.filter((t) => t.last_point);
  return (
    <div className="flex flex-col gap-2">
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <Select aria-label="Centre de la zone" value={center ? 'point' : 'home'} onChange={(e) => set({ center: e.target.value === 'point' ? startingPoint() : null })}>
          <option value="home">Autour de la maison</option>
          <option value="point">Autour d'un autre lieu</option>
        </Select>
        <label className="flex items-center gap-2 text-sm text-ink-2">
          <span className="shrink-0">Rayon</span>
          <Input
            aria-label="Rayon (m)"
            title="Rayon de la zone en mètres"
            type="number"
            min={MIN_RADIUS}
            max={MAX_RADIUS}
            step={50}
            value={radius}
            onChange={(e) => set({ radius_meters: Number(e.target.value) })}
          />
          <span className="shrink-0">m</span>
        </label>
      </div>
      {center && (
        <div className="grid grid-cols-2 gap-2">
          <Input aria-label="Latitude" type="number" step="0.000001" min={-90} max={90} value={center.latitude} onChange={(e) => set({ center: { ...center, latitude: Number(e.target.value) } })} />
          <Input aria-label="Longitude" type="number" step="0.000001" min={-180} max={180} value={center.longitude} onChange={(e) => set({ center: { ...center, longitude: Number(e.target.value) } })} />
        </div>
      )}
      {!center && !home && (
        <p className="rounded-lg bg-warning-soft p-2 text-sm text-ink">Renseignez d'abord la position de la maison (Configuration › Météo), ou choisissez un autre lieu.</p>
      )}
      <Suspense fallback={<div className="h-56 w-full rounded-lg border border-line bg-surface-2" />}>
        <ZoneMap center={effective} radiusMeters={radius} home={home} trackers={located} onPick={center ? (p) => set({ center: p }) : undefined} />
      </Suspense>
      <p className="text-xs text-ink-2">
        Rayon de {MIN_RADIUS} m à {MAX_RADIUS / 1000} km{center ? ' ; cliquez sur la carte pour placer le centre.' : '.'}
      </p>
      {effective && located.length > 0 && (
        <ul className="flex flex-col gap-0.5 text-xs text-ink-2" aria-label="Positions actuelles">
          {located.map((t) => {
            const p = t.last_point!;
            const d = distanceMeters(effective, p);
            return (
              <li key={t.id}>
                « {t.name} » à {formatDistance(d)} — {d <= radius ? 'dans la zone' : 'hors de la zone'} (<TimeAgo iso={p.recorded_at} />)
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

/** Déclencheur : arrivée d'un téléphone dans la zone ou départ. */
export function ZoneTriggerEditor({ value, trackers, onChange }: { value: ZoneTrigger; trackers: LocationTracker[]; onChange: (v: ZoneTrigger) => void }) {
  return (
    <div className="flex flex-col gap-2">
      <NoTracker trackers={trackers} />
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <Select aria-label="Téléphone" value={value.tracker_id ?? ''} onChange={(e) => onChange({ ...value, tracker_id: e.target.value || null })}>
          <option value="">N'importe quel téléphone</option>
          {trackers.map((t) => (
            <option key={t.id} value={t.id}>
              {t.name}
              {t.enabled ? '' : ' (suivi désactivé)'}
            </option>
          ))}
        </Select>
        <Select aria-label="Événement de zone" value={value.event} onChange={(e) => onChange({ ...value, event: e.target.value as ZoneEvent })}>
          {(Object.keys(zoneEventLabels) as ZoneEvent[]).map((ev) => (
            <option key={ev} value={ev}>
              {zoneEventLabels[ev]}
            </option>
          ))}
        </Select>
      </div>
      <ZoneArea center={value.center} radius={value.radius_meters} trackers={trackers} onChange={(area) => onChange({ ...value, ...area })} />
      <p className="text-xs text-ink-2">
        Déclenché au premier relevé reçu après le passage : en mode Automatique, l’application relève sa position toutes les 5 min loin des zones et de plus en plus souvent à leur approche (jusqu’à toutes les 10 s) ; en mode fixe, toutes les 10 s (Précis), 1 min (Normal) ou 5 min (Économe). Prévoyez un rayon de quelques centaines de mètres pour ouvrir un portail en arrivant. Sortie retenue
        au-delà d’une marge (20 % du rayon), relevés trop imprécis ignorés ; rien n’est déclenché par une position vieille de plus de 5 min ni après plus d’une heure sans position.
      </p>
      <p className="text-xs text-ink-2">
        Sécurité : le téléphone (ou son jeton) suffit à déclencher ce scénario. En cas de perte, désactivez son suivi dans Configuration › Localisation ; une condition (plage horaire, mode de la maison) limite aussi les risques.
      </p>
    </div>
  );
}

/** Valeur du sélecteur « qui » d'une condition de zone. */
function whoValue(c: ZoneCondition): string {
  return `${c.tracker_id ?? 'any'}:${c.inside ? 'in' : 'out'}`;
}

/** Condition : téléphone dans la zone ou dehors ; sans téléphone désigné, au moins un ou aucun. */
export function ZoneConditionEditor({ value, trackers, onChange }: { value: ZoneCondition; trackers: LocationTracker[]; onChange: (v: ZoneCondition) => void }) {
  return (
    <div className="flex flex-col gap-2">
      <NoTracker trackers={trackers} />
      <Select
        aria-label="Présence dans la zone"
        value={whoValue(value)}
        onChange={(e) => {
          const [who, where] = e.target.value.split(':');
          onChange({ ...value, tracker_id: !who || who === 'any' ? null : who, inside: where === 'in' });
        }}
      >
        <option value="any:in">Au moins un téléphone dans la zone</option>
        <option value="any:out">Aucun téléphone dans la zone</option>
        {trackers.flatMap((t) => [
          <option key={`${t.id}:in`} value={`${t.id}:in`}>
            « {t.name} » dans la zone
          </option>,
          <option key={`${t.id}:out`} value={`${t.id}:out`}>
            « {t.name} » hors de la zone
          </option>,
        ])}
      </Select>
      <ZoneArea center={value.center} radius={value.radius_meters} trackers={trackers} onChange={(area) => onChange({ ...value, ...area })} />
      <p className="text-xs text-ink-2">D’après la dernière position de chaque téléphone ; une position de plus d’une heure rend la condition non évaluable (téléphones au suivi désactivé ignorés).</p>
    </div>
  );
}
