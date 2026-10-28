import { Flower2 } from 'lucide-react';
import { Link } from 'react-router';
import { EmptyState, NotConfigured } from '@/components/states';
import { Badge } from '@/components/ui/badge';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { formatDay, formatGrains, hasPollenData, isoDay, levelOf, pollenLevels, taxa } from '@/lib/pollen';
import type { PollenDay, PollenLevels, PollenTaxon, WeatherResponse } from '@/types/api';

export function PollenBadge({ taxon, value }: { taxon: PollenTaxon; value: number | null }) {
  const level = levelOf(taxon, value);
  if (level === null) return <Badge title="Donnée indisponible">n. d.</Badge>;
  const { label, tone } = pollenLevels[level];
  return (
    <Badge tone={tone} title={formatGrains(value)}>
      {label}
    </Badge>
  );
}

/** Concentration et niveau de chaque taxon. */
export function PollenNow({ levels, compact = false }: { levels: PollenLevels; compact?: boolean }) {
  return (
    <ul className={compact ? 'grid grid-cols-2 gap-2' : 'grid grid-cols-2 gap-2 md:grid-cols-3'} aria-label="Pollens actuels">
      {taxa.map((t) => (
        <li key={t.id} className="flex items-center justify-between gap-2 rounded-lg border border-line px-3 py-2">
          <div className="min-w-0">
            <p className="truncate text-sm font-medium text-ink">{t.label}</p>
            {!compact && <p className="text-xs text-ink-2 tabular">{formatGrains(levels[t.id])}</p>}
          </div>
          <PollenBadge taxon={t.id} value={levels[t.id]} />
        </li>
      ))}
    </ul>
  );
}

/** Pic prévu de chaque taxon, jour par jour. */
export function PollenForecast({ days }: { days: PollenDay[] }) {
  return (
    <div className="overflow-x-auto">
      <table className="w-full min-w-[28rem] text-sm">
        <caption className="sr-only">Pic de pollens prévu par jour</caption>
        <thead className="text-xs text-ink-2">
          <tr>
            <th className="pb-2 text-left font-medium">Pollen</th>
            {days.map((d) => (
              <th key={d.date} className="pb-2 text-center font-medium capitalize">
                {formatDay(d.date, { weekday: 'short', day: 'numeric' })}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {taxa.map((t) => (
            <tr key={t.id} className="border-t border-line">
              <th scope="row" className="py-2 text-left font-normal text-ink">
                {t.label}
              </th>
              {days.map((d) => (
                <td key={d.date} className="py-2 text-center">
                  <PollenBadge taxon={t.id} value={d.levels[t.id]} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** Pollens actuels et prévus pour la localisation du module météo. */
export function PollenCard({ weather, journalLink = false }: { weather: WeatherResponse; journalLink?: boolean }) {
  const pollen = weather.snapshot?.data.pollen;
  const today = isoDay(new Date());
  const forecast = pollen?.daily.filter((d) => d.date >= today) ?? [];
  return (
    <Card>
      <CardHeader
        title="Pollens"
        icon={<Flower2 className="size-4" aria-hidden />}
        description={weather.location_name ?? undefined}
        actions={
          journalLink ? (
            <Link to="/allergies" className="text-sm text-accent hover:underline">
              Journal des allergies →
            </Link>
          ) : undefined
        }
      />
      <CardBody className="flex flex-col gap-5">
        {!weather.configured || !weather.enabled ? (
          <NotConfigured
            description="Les pollens sont prévus pour la localisation du module météo."
            link={{ to: '/settings?tab=weather', label: 'Configurer la météo' }}
          />
        ) : !pollen ? (
          <EmptyState title="Pollens indisponibles" description={weather.status.pollen_error ?? 'Première récupération en cours.'} />
        ) : !hasPollenData(pollen.current) && forecast.length === 0 ? (
          <EmptyState title="Aucune donnée pollinique" description="Les prévisions de pollens ne couvrent que l'Europe." />
        ) : (
          <>
            <PollenNow levels={pollen.current} />
            {forecast.length > 0 && (
              <div>
                <h3 className="mb-2 text-sm font-medium text-ink">Pics prévus</h3>
                <PollenForecast days={forecast} />
              </div>
            )}
            <p className="text-xs text-muted">
              {pollen.attribution} · seuils indicatifs, la sensibilité varie d’une personne à l’autre
            </p>
          </>
        )}
      </CardBody>
    </Card>
  );
}
