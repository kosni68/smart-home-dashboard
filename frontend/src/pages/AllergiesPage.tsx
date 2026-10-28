import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { CalendarHeart, ChevronLeft, ChevronRight, NotebookPen, TrendingUp } from 'lucide-react';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { AllergyCalendar, CalendarLegend } from '@/features/allergies/AllergyCalendar';
import { JournalDialog } from '@/features/allergies/JournalDialog';
import { PollenCard } from '@/features/allergies/Pollen';
import { useAuth } from '@/hooks/useAuth';
import { formatNumber } from '@/lib/format';
import { addDays, correlate, isoDay } from '@/lib/pollen';

export function AllergiesPage() {
  const { user } = useAuth();
  const weather = useQuery({ queryKey: keys.weather, queryFn: api.weather, refetchInterval: 5 * 60_000 });
  const today = isoDay(new Date());
  const [selected, setSelected] = useState<string | null>(null);

  return (
    <>
      <PageHeader
        title="Pollens et allergies"
        description="Pollens prévus et journal de votre ressenti au quotidien"
        actions={
          user ? (
            <Button size="sm" variant="primary" onClick={() => setSelected(today)}>
              <NotebookPen className="size-4" aria-hidden /> Noter aujourd’hui
            </Button>
          ) : undefined
        }
      />
      <div className="flex flex-col gap-5">
        {weather.isLoading && <LoadingState rows={2} />}
        {weather.isError && <ErrorState error={weather.error} onRetry={() => void weather.refetch()} />}
        {weather.data && <PollenCard weather={weather.data} />}
        {user ? (
          <Journal today={today} selected={selected} onSelect={setSelected} />
        ) : (
          <EmptyState
            icon={<CalendarHeart className="size-6" aria-hidden />}
            title="Journal réservé aux comptes"
            description="Connectez-vous pour noter votre ressenti : chaque compte tient son propre journal."
          />
        )}
      </div>
    </>
  );
}

function Journal({ today, selected, onSelect }: { today: string; selected: string | null; onSelect: (day: string | null) => void }) {
  const [view, setView] = useState(() => ({ year: Number(today.slice(0, 4)), month: Number(today.slice(5, 7)) - 1 }));
  const from = isoDay(new Date(view.year, view.month, 1));
  const to = isoDay(new Date(view.year, view.month + 1, 0));
  const journal = useQuery({ queryKey: keys.allergies(from, to), queryFn: () => api.allergies(from, to) });
  const yearFrom = addDays(today, -364);
  const year = useQuery({ queryKey: keys.allergies(yearFrom, today), queryFn: () => api.allergies(yearFrom, today), staleTime: 60_000 });

  const isCurrentMonth = to >= today;
  const shift = (n: number) => setView(({ year, month }) => ({ year: month + n < 0 ? year - 1 : month + n > 11 ? year + 1 : year, month: (month + n + 12) % 12 }));
  const entries = journal.data?.entries ?? [];
  const entry = entries.find((e) => e.day === selected) ?? year.data?.entries.find((e) => e.day === selected);
  const pollen = journal.data?.pollen.find((p) => p.date === selected) ?? year.data?.pollen.find((p) => p.date === selected);
  const treated = entries.filter((e) => e.medication).length;
  const trends = year.data ? correlate(year.data.entries, year.data.pollen) : [];

  return (
    <>
      <div className="grid grid-cols-1 gap-5 lg:grid-cols-3">
        <Card className="lg:col-span-2">
          <CardHeader
            title="Journal des allergies"
            icon={<CalendarHeart className="size-4" aria-hidden />}
            description={
              journal.data
                ? `${entries.length} jour${entries.length > 1 ? 's' : ''} noté${entries.length > 1 ? 's' : ''} ce mois-ci${treated ? ` · traitement pris ${treated} jour${treated > 1 ? 's' : ''}` : ''}`
                : undefined
            }
            actions={
              <div className="flex items-center gap-1">
                <Button size="icon" variant="ghost" aria-label="Mois précédent" onClick={() => shift(-1)}>
                  <ChevronLeft className="size-4" />
                </Button>
                <span className="min-w-32 text-center text-sm font-medium text-ink capitalize" aria-live="polite">
                  {new Date(view.year, view.month, 1).toLocaleDateString('fr-FR', { month: 'long', year: 'numeric' })}
                </span>
                <Button size="icon" variant="ghost" aria-label="Mois suivant" onClick={() => shift(1)} disabled={isCurrentMonth}>
                  <ChevronRight className="size-4" />
                </Button>
              </div>
            }
          />
          <CardBody className="flex flex-col gap-4">
            {journal.isError ? (
              <ErrorState error={journal.error} onRetry={() => void journal.refetch()} />
            ) : (
              <AllergyCalendar year={view.year} month={view.month} entries={entries} pollen={journal.data?.pollen ?? []} today={today} onSelect={onSelect} />
            )}
            <CalendarLegend />
          </CardBody>
        </Card>

        <Card>
          <CardHeader title="Ce qui semble vous gêner" icon={<TrendingUp className="size-4" aria-hidden />} description="Sur les 12 derniers mois" />
          <CardBody className="flex flex-col gap-3 text-sm">
            {year.isLoading ? (
              <LoadingState rows={2} />
            ) : trends.length === 0 ? (
              <p className="text-ink-2">
                Notez votre ressenti régulièrement, les jours avec et sans pollens : dès 3 jours de chaque, le ressenti moyen apparaît ici pour chaque pollen.
              </p>
            ) : (
              <ul className="flex flex-col gap-3" aria-label="Ressenti moyen selon les pollens">
                {trends.map((t) => (
                  <li key={t.taxon.id}>
                    <p className="font-medium text-ink">{t.taxon.label}</p>
                    <p className="text-ink-2">
                      Ressenti moyen <strong className="text-ink tabular">{formatNumber(t.highAvg, 1)}</strong>/4 quand il est modéré ou plus ({t.highDays} j), contre{' '}
                      <span className="tabular">{formatNumber(t.lowAvg, 1)}</span>/4 sinon ({t.lowDays} j)
                    </p>
                  </li>
                ))}
              </ul>
            )}
            <p className="text-xs text-muted">Simple rapprochement indicatif : il ne remplace pas l’avis d’un allergologue.</p>
          </CardBody>
        </Card>
      </div>

      <JournalDialog key={`${selected ?? ''}-${entry?.updated_at ?? ''}`} day={selected} entry={entry} pollen={pollen?.levels} onClose={() => onSelect(null)} />
    </>
  );
}
