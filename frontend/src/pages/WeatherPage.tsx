import type { ReactNode } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import { Droplets, RefreshCw, Sunrise, Sunset, Thermometer, Wind } from 'lucide-react';
import { Bar, BarChart, CartesianGrid, Line, LineChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminOnly } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { PollenCard } from '@/features/allergies/Pollen';
import { colorForIndex, useChartTheme } from '@/features/charts/useChartTheme';
import { useToast } from '@/hooks/useToast';
import { formatNumber, formatTemperature } from '@/lib/format';
import { WeatherIcon } from '@/components/WeatherIcon';
import { describeWeather, windDirection } from '@/lib/weather';
import type { WeatherSnapshot } from '@/types/api';

export function WeatherPage() {
  const weather = useQuery({ queryKey: keys.weather, queryFn: api.weather, refetchInterval: 5 * 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const { push } = useToast();
  const refresh = useMutation({
    mutationFn: api.refreshWeather,
    onSuccess: () => push({ title: 'Actualisation demandée', tone: 'info' }),
    onError: (e) => push({ title: 'Actualisation impossible', message: errorMessage(e), tone: 'error' }),
  });
  const unit = settings.data?.general?.temperature_unit ?? 'celsius';
  const data = weather.data;

  return (
    <>
      <PageHeader
        title="Météo"
        description={data?.location_name ?? undefined}
        actions={
          data?.configured && data.enabled ? (
            <AdminOnly>
              <Button size="sm" onClick={() => refresh.mutate()} loading={refresh.isPending}>
                <RefreshCw className="size-4" aria-hidden /> Actualiser
              </Button>
            </AdminOnly>
          ) : undefined
        }
      />
      {weather.isLoading && <LoadingState />}
      {weather.isError && <ErrorState error={weather.error} onRetry={() => void weather.refetch()} />}
      {data && (!data.configured || !data.enabled) && (
        <NotConfigured
          description="Le module météo fonctionne indépendamment des capteurs. Il nécessite une localisation."
          steps={['Ouvrez Configuration › Météo.', 'Recherchez votre commune ou saisissez ses coordonnées.', 'Activez le module.']}
          link={{ to: '/settings?tab=weather', label: 'Configurer la météo' }}
        />
      )}
      {data?.configured && data.enabled && (
        <div className="flex flex-col gap-5">
          {data.status.last_error && (
            <div role="alert" className="rounded-xl border border-critical/30 bg-critical-soft px-4 py-3 text-sm text-ink">
              Dernière récupération en échec (<TimeAgo iso={data.status.last_error_at} />) : {data.status.last_error}
              {data.snapshot && ' — les données ci-dessous sont celles de la dernière récupération réussie.'}
            </div>
          )}
          {!data.snapshot ? (
            <EmptyState title="Aucune donnée météo pour le moment" description="La première récupération est en cours ou a échoué." />
          ) : (
            <>
              <WeatherContent snapshot={data.snapshot} unit={unit} stale={data.stale} />
              <PollenCard weather={data} journalLink />
            </>
          )}
        </div>
      )}
    </>
  );
}

function WeatherContent({ snapshot, unit, stale }: { snapshot: WeatherSnapshot; unit: 'celsius' | 'fahrenheit'; stale: boolean }) {
  const theme = useChartTheme();
  const c = snapshot.data.current;
  const { label } = describeWeather(c.weather_code, c.is_day ?? true);
  const hourly = snapshot.data.hourly.slice(0, 24).map((h) => ({
    time: h.time,
    hour: h.time.slice(11, 16),
    temperature: h.temperature,
    precipitation: h.precipitation_probability,
  }));

  return (
    <>
      <Card>
        <CardBody className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
          <div className="flex items-center gap-4">
            <WeatherIcon code={c.weather_code} isDay={c.is_day ?? true} className="size-16 text-ink-2" />
            <div>
              <p className="text-4xl font-semibold tracking-tight text-ink">{formatTemperature(c.temperature, unit)}</p>
              <p className="text-ink-2">{label}</p>
            </div>
          </div>
          <dl className="grid grid-cols-2 gap-x-6 gap-y-2 text-sm sm:grid-cols-3">
            <Metric icon={<Thermometer className="size-4" />} label="Ressenti" value={formatTemperature(c.apparent_temperature, unit)} />
            <Metric icon={<Droplets className="size-4" />} label="Humidité" value={`${formatNumber(c.humidity, 0)} %`} />
            <Metric icon={<Droplets className="size-4" />} label="Précipitations" value={`${formatNumber(c.precipitation, 1)} mm`} />
            <Metric icon={<Wind className="size-4" />} label="Vent" value={`${formatNumber(c.wind_speed, 0)} km/h ${windDirection(c.wind_direction)}`} />
            <Metric icon={<Wind className="size-4" />} label="Rafales" value={`${formatNumber(c.wind_gusts, 0)} km/h`} />
          </dl>
        </CardBody>
        <p className="border-t border-line px-5 py-2 text-xs text-muted">
          Source : {snapshot.attribution} · mise à jour <TimeAgo iso={snapshot.fetched_at} />
          {stale && ' · données anciennes'} · prévisions, pas des mesures locales
        </p>
      </Card>

      <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
        <Card>
          <CardHeader title="Température — 24 prochaines heures" />
          <CardBody>
            <div className="chart-reveal h-56" role="img" aria-label="Prévision de température horaire">
              <ResponsiveContainer width="100%" height="100%">
                <LineChart data={hourly} margin={{ top: 8, right: 12, bottom: 0, left: 0 }}>
                  <CartesianGrid stroke={theme.grid} vertical={false} />
                  <XAxis dataKey="hour" stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} minTickGap={24} />
                  <YAxis width={40} stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} axisLine={false} unit="°" />
                  <Tooltip formatter={(v) => [`${formatNumber(Number(v))} °C`, 'Température']} labelFormatter={(l) => `${l}`} />
                  <Line type="monotone" dataKey="temperature" stroke={colorForIndex(theme, 0)} strokeWidth={2} dot={false} isAnimationActive={false} />
                </LineChart>
              </ResponsiveContainer>
            </div>
          </CardBody>
        </Card>
        <Card>
          <CardHeader title="Probabilité de précipitations — 24 h" />
          <CardBody>
            <div className="chart-reveal h-56" role="img" aria-label="Probabilité de précipitations horaire">
              <ResponsiveContainer width="100%" height="100%">
                <BarChart data={hourly} margin={{ top: 8, right: 12, bottom: 0, left: 0 }}>
                  <CartesianGrid stroke={theme.grid} vertical={false} />
                  <XAxis dataKey="hour" stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} minTickGap={24} />
                  <YAxis width={40} domain={[0, 100]} stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} axisLine={false} unit="%" />
                  <Tooltip formatter={(v) => [`${formatNumber(Number(v), 0)} %`, 'Probabilité']} />
                  <Bar dataKey="precipitation" fill={colorForIndex(theme, 0)} radius={[4, 4, 0, 0]} isAnimationActive={false} />
                </BarChart>
              </ResponsiveContainer>
            </div>
          </CardBody>
        </Card>
      </div>

      <Card>
        <CardHeader title="Prévisions sur 7 jours" />
        <CardBody className="overflow-x-auto">
          <table className="w-full min-w-[36rem] text-sm">
            <thead className="text-left text-xs text-ink-2">
              <tr>
                <th className="pb-2 font-medium">Jour</th>
                <th className="pb-2 font-medium">Conditions</th>
                <th className="pb-2 text-right font-medium">Min / Max</th>
                <th className="pb-2 text-right font-medium">Pluie</th>
                <th className="pb-2 text-right font-medium">Vent max</th>
                <th className="pb-2 text-right font-medium">Soleil</th>
              </tr>
            </thead>
            <tbody>
              {snapshot.data.daily.map((d) => {
                const w = describeWeather(d.weather_code, true);
                return (
                  <tr key={d.date} className="border-t border-line">
                    <td className="py-2 text-ink">{new Date(`${d.date}T12:00:00`).toLocaleDateString('fr-FR', { weekday: 'long', day: 'numeric', month: 'short' })}</td>
                    <td className="py-2 text-ink-2">
                      <span className="inline-flex items-center gap-1.5">
                        <WeatherIcon code={d.weather_code} animated={false} className="size-5" /> {w.label}
                      </span>
                    </td>
                    <td className="py-2 text-right text-ink tabular">
                      {formatTemperature(d.temperature_min, unit)} / {formatTemperature(d.temperature_max, unit)}
                    </td>
                    <td className="py-2 text-right text-ink-2 tabular">
                      {formatNumber(d.precipitation_sum, 1)} mm · {formatNumber(d.precipitation_probability_max, 0)} %
                    </td>
                    <td className="py-2 text-right text-ink-2 tabular">
                      {formatNumber(d.wind_speed_max, 0)} km/h (raf. {formatNumber(d.wind_gusts_max, 0)})
                    </td>
                    <td className="py-2 text-right text-xs text-ink-2 tabular">
                      <span className="inline-flex items-center gap-1">
                        <Sunrise className="size-3.5" aria-hidden /> {d.sunrise?.slice(11, 16) ?? '—'}
                      </span>{' '}
                      <span className="inline-flex items-center gap-1">
                        <Sunset className="size-3.5" aria-hidden /> {d.sunset?.slice(11, 16) ?? '—'}
                      </span>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </CardBody>
      </Card>
    </>
  );
}

function Metric({ icon, label, value }: { icon: ReactNode; label: string; value: string }) {
  return (
    <div>
      <dt className="flex items-center gap-1 text-xs text-ink-2">
        {icon}
        {label}
      </dt>
      <dd className="font-medium text-ink tabular">{value}</dd>
    </div>
  );
}
