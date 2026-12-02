import { useQuery } from '@tanstack/react-query';
import { Battery, Euro, Home, PlugZap, Sun, SunMedium, UtilityPole } from 'lucide-react';
import { useState } from 'react';
import { Link } from 'react-router';
import { Area, AreaChart, Bar, BarChart, CartesianGrid, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Select } from '@/components/ui/form';
import { colorForIndex, useChartTheme } from '@/features/charts/useChartTheme';
import { formatEnergy, formatEuro, formatNumber, formatPower } from '@/lib/format';
import type { EnergyRole, EnergySummary, PvForecast } from '@/types/api';

const powerRoles: { role: EnergyRole; label: string; icon: typeof Sun }[] = [
  { role: 'pv_power', label: 'Production photovoltaïque', icon: Sun },
  { role: 'consumption_power', label: 'Consommation', icon: Home },
  { role: 'grid_import_power', label: 'Import réseau', icon: UtilityPole },
  { role: 'grid_export_power', label: 'Injection réseau', icon: PlugZap },
];

const energyRoles: { role: EnergyRole; label: string }[] = [
  { role: 'pv_energy_total', label: 'Production' },
  { role: 'consumption_energy_total', label: 'Consommation' },
  { role: 'grid_import_energy_total', label: 'Import réseau' },
  { role: 'grid_export_energy_total', label: 'Injection réseau' },
];

export function EnergyPage() {
  const summary = useQuery({ queryKey: keys.energy, queryFn: api.energySummary, refetchInterval: 60_000 });
  return (
    <>
      <PageHeader title="Photovoltaïque et énergie" description="Puissances instantanées (W, kW) et énergies cumulées (Wh, kWh)" />
      {summary.isLoading && <LoadingState />}
      {summary.isError && <ErrorState error={summary.error} onRetry={() => void summary.refetch()} />}
      {summary.data && !summary.data.configured && (
        <NotConfigured
          title="En attente de configuration"
          description="Aucune source énergétique n'est encore raccordée. Aucune valeur n'est affichée tant qu'une source réelle n'est pas configurée."
          steps={[
            'Ajoutez l’onduleur, le compteur ou le système de supervision comme équipement « Compteur / onduleur ».',
            'Associez ses topics MQTT et décodez les grandeurs (puissance en W/kW, énergie cumulée en Wh/kWh).',
            'Dans Configuration › Énergie, associez chaque rôle (production, consommation, import, injection) à une mesure.',
          ]}
          link={{ to: '/settings?tab=energy', label: 'Configurer les sources' }}
        />
      )}
      {summary.data?.configured && <EnergyContent summary={summary.data} />}
      {summary.data && (
        <div className="mt-5 grid grid-cols-1 gap-5 lg:grid-cols-3">
          <CostCard summary={summary.data} />
          <div className="lg:col-span-2">
            <PvForecastCard forecast={summary.data.pv_forecast ?? null} />
          </div>
        </div>
      )}
    </>
  );
}

function CostCard({ summary }: { summary: EnergySummary }) {
  const cost = summary.cost;
  const hpHc = cost?.mode === 'peak_offpeak';
  return (
    <Card>
      <CardHeader title="Coût de l'électricité" icon={<Euro className="size-4" aria-hidden />} />
      <CardBody className="flex flex-col gap-2 text-sm">
        {!summary.tariff_mode || summary.tariff_mode === 'none' ? (
          <p className="text-ink-2">
            Renseignez votre tarif (base ou heures pleines / creuses) pour estimer le coût.{' '}
            <Link to="/settings?tab=energy" className="text-accent hover:underline">
              Configurer
            </Link>
          </p>
        ) : !cost ? (
          <p className="text-ink-2">Coût non calculable : {summary.cost_reason ?? 'données insuffisantes'}.</p>
        ) : (
          <>
            <Row label="Aujourd'hui" value={formatEuro(cost.today.cost)} />
            <p className="-mt-1 text-xs text-muted">
              {formatEnergy(cost.today.energy_wh)}
              {hpHc && ` (HP ${formatEnergy(cost.today.peak_wh)}, HC ${formatEnergy(cost.today.offpeak_wh)})`}
            </p>
            <Row label="Depuis le début du mois" value={formatEuro(cost.month.cost)} />
            <p className="-mt-1 text-xs text-muted">
              {formatEnergy(cost.month.energy_wh)}
              {hpHc && ` (HP ${formatEnergy(cost.month.peak_wh)}, HC ${formatEnergy(cost.month.offpeak_wh)})`}
            </p>
            {cost.export_month !== null && (
              <div className="mt-1 border-t border-line pt-2">
                <Row label="Revente du surplus (mois)" value={formatEuro(cost.export_month)} />
              </div>
            )}
            <p className="mt-1 text-xs text-muted">
              Estimation TTC hors abonnement, sur le compteur {cost.basis === 'grid_import' ? "d'import réseau" : 'de consommation'}
              {hpHc ? ' ; heures creuses réparties à l’heure près' : ''}.
            </p>
          </>
        )}
      </CardBody>
    </Card>
  );
}

function PvForecastCard({ forecast }: { forecast: PvForecast | null }) {
  const theme = useChartTheme();
  if (!forecast) {
    return (
      <Card>
        <CardHeader title="Prévision photovoltaïque" icon={<SunMedium className="size-4" aria-hidden />} />
        <CardBody>
          <p className="text-sm text-ink-2">
            Indiquez la puissance crête, l'inclinaison et l'orientation des panneaux (module météo requis) pour estimer la production des prochains jours.{' '}
            <Link to="/settings?tab=energy" className="text-accent hover:underline">
              Configurer
            </Link>
          </p>
        </CardBody>
      </Card>
    );
  }
  const now = new Date();
  // Dates des prévisions : heure locale du lieu (identique au navigateur à la maison).
  const today = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`;
  const dayLabel = (d: string) =>
    d === today ? "Aujourd'hui" : new Date(`${d}T12:00:00`).toLocaleDateString('fr-FR', { weekday: 'short', day: 'numeric' });
  const days = forecast.days.filter((d) => d.date >= today);
  const hourly = forecast.hourly.map((h) => ({ label: h.time.slice(11, 16), day: h.time.slice(0, 10), kw: h.power_w / 1000 }));
  return (
    <Card>
      <CardHeader
        title="Prévision photovoltaïque"
        description={`Estimation pour ${formatNumber(forecast.peak_power_kw)} kWc d'après l'irradiance prévue (Open-Meteo).`}
        icon={<SunMedium className="size-4" aria-hidden />}
      />
      <CardBody className="flex flex-col gap-4">
        <ul className="grid grid-cols-3 gap-2 sm:grid-cols-4 lg:grid-cols-7" aria-label="Production estimée par jour">
          {days.map((d) => (
            <li key={d.date} className="flex flex-col rounded-lg border border-line px-2 py-1.5 text-center">
              <span className="text-xs text-ink-2 capitalize">{dayLabel(d.date)}</span>
              <span className="text-sm font-semibold text-ink tabular">{formatEnergy(d.energy_wh)}</span>
            </li>
          ))}
        </ul>
        {hourly.length > 0 && (
          <div className="chart-reveal h-48" role="img" aria-label="Puissance estimée heure par heure sur 48 heures (kW)">
            <ResponsiveContainer width="100%" height="100%">
              <AreaChart data={hourly} margin={{ top: 8, right: 12, bottom: 0, left: 0 }}>
                <CartesianGrid stroke={theme.grid} vertical={false} />
                <XAxis dataKey="label" stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} minTickGap={24} />
                <YAxis width={48} stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} axisLine={false} unit=" kW" />
                <Tooltip
                  formatter={(v) => [`${formatNumber(Number(v), 2)} kW`, 'Puissance estimée']}
                  labelFormatter={(_, p) => {
                    const row = p?.[0]?.payload as { day: string; label: string } | undefined;
                    return row ? `${dayLabel(row.day)} ${row.label}` : '';
                  }}
                />
                <Area type="monotone" dataKey="kw" stroke={colorForIndex(theme, 1)} fill={colorForIndex(theme, 1)} fillOpacity={0.2} isAnimationActive={false} />
              </AreaChart>
            </ResponsiveContainer>
          </div>
        )}
        <p className="text-xs text-muted">Estimation indicative (ombrages, salissure et température des panneaux non modélisés finement).</p>
      </CardBody>
    </Card>
  );
}

function EnergyContent({ summary }: { summary: EnergySummary }) {
  const configuredTotals = energyRoles.filter((r) => summary.roles[r.role]);
  const [role, setRole] = useState<EnergyRole | null>(configuredTotals[0]?.role ?? null);
  const [period, setPeriod] = useState<'day' | 'month' | 'year'>('day');

  return (
    <div className="flex flex-col gap-5">
      <section className="grid grid-cols-2 gap-3 lg:grid-cols-4" aria-label="Puissances instantanées">
        {powerRoles.map(({ role: r, label, icon: Icon }) => {
          const value = summary.current.find((c) => c.role === r);
          return (
            <Card key={r} className="flex flex-col gap-1 p-4">
              <span className="flex items-center gap-1.5 text-xs font-medium text-ink-2">
                <Icon className="size-4" aria-hidden /> {label}
              </span>
              {summary.roles[r] ? (
                <>
                  <span className="text-2xl font-semibold text-ink">{formatPower(value?.value)}</span>
                  <span className="text-xs text-muted">
                    {value?.ts ? <TimeAgo iso={value.ts} /> : 'aucune mesure reçue'}
                    {value?.topic ? ` · ${value.topic}` : ''}
                  </span>
                </>
              ) : (
                <span className="text-sm text-muted">Non configuré</span>
              )}
            </Card>
          );
        })}
      </section>

      <div className="grid grid-cols-1 gap-5 lg:grid-cols-3">
        <Card>
          <CardHeader title="Bilan du jour" icon={<Battery className="size-4" aria-hidden />} />
          <CardBody className="flex flex-col gap-2 text-sm">
            <Row label="Production" value={summary.roles.pv_energy_total ? formatEnergy(summary.today.pv_wh) : 'non configuré'} />
            <Row label="Consommation" value={summary.roles.consumption_energy_total ? formatEnergy(summary.today.consumption_wh) : 'non configuré'} />
            <Row label="Import réseau" value={summary.roles.grid_import_energy_total ? formatEnergy(summary.today.grid_import_wh) : 'non configuré'} />
            <Row label="Injection réseau" value={summary.roles.grid_export_energy_total ? formatEnergy(summary.today.grid_export_wh) : 'non configuré'} />
            <div className="mt-2 border-t border-line pt-2">
              <Row
                label="Taux d'autoconsommation"
                value={summary.self_consumption.rate !== null ? `${formatNumber(summary.self_consumption.rate * 100, 0)} %` : 'non calculable'}
              />
              {summary.self_consumption.reason && <p className="mt-1 text-xs text-muted">{summary.self_consumption.reason}</p>}
            </div>
          </CardBody>
        </Card>

        <Card className="lg:col-span-2">
          <CardHeader
            title="Historique énergétique"
            actions={
              configuredTotals.length > 0 && (
                <div className="flex gap-2">
                  <Select aria-label="Compteur" value={role ?? ''} onChange={(e) => setRole(e.target.value as EnergyRole)} className="h-9 w-44">
                    {configuredTotals.map((r) => (
                      <option key={r.role} value={r.role}>
                        {r.label}
                      </option>
                    ))}
                  </Select>
                  <Select aria-label="Période" value={period} onChange={(e) => setPeriod(e.target.value as typeof period)} className="h-9 w-36">
                    <option value="day">Par jour</option>
                    <option value="month">Par mois</option>
                    <option value="year">Par année</option>
                  </Select>
                </div>
              )
            }
          />
          <CardBody>
            {role ? (
              <EnergyHistoryChart role={role} period={period} />
            ) : (
              <EmptyState title="Aucun compteur d'énergie cumulée configuré" description="L'historique journalier, mensuel et annuel nécessite un compteur cumulé (Wh ou kWh)." />
            )}
          </CardBody>
        </Card>
      </div>
    </div>
  );
}

function EnergyHistoryChart({ role, period }: { role: EnergyRole; period: 'day' | 'month' | 'year' }) {
  const theme = useChartTheme();
  const history = useQuery({ queryKey: keys.energyHistory(role, period), queryFn: () => api.energyHistory(role, period) });
  if (history.isLoading) return <LoadingState rows={1} />;
  if (history.isError) return <ErrorState error={history.error} />;
  const rows = (history.data?.series ?? []).map((p) => ({
    label:
      period === 'day'
        ? new Date(p.period).toLocaleDateString('fr-FR', { day: '2-digit', month: '2-digit' })
        : period === 'month'
          ? new Date(p.period).toLocaleDateString('fr-FR', { month: 'short', year: '2-digit' })
          : p.period.slice(0, 4),
    kwh: p.energy_wh === null ? null : p.energy_wh / 1000,
  }));
  if (rows.length === 0) return <EmptyState title="Pas encore de données sur cette période" />;
  return (
    <div className="chart-reveal h-64" role="img" aria-label="Énergie par période en kWh">
      <ResponsiveContainer width="100%" height="100%">
        <BarChart data={rows} margin={{ top: 8, right: 12, bottom: 0, left: 0 }}>
          <CartesianGrid stroke={theme.grid} vertical={false} />
          <XAxis dataKey="label" stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} minTickGap={16} />
          <YAxis width={48} stroke={theme.axis} tick={{ fill: theme.ink2, fontSize: 12 }} tickLine={false} axisLine={false} unit=" kWh" />
          <Tooltip formatter={(v) => [v === null ? 'donnée absente' : `${formatNumber(Number(v), 2)} kWh`, 'Énergie']} />
          <Bar dataKey="kwh" fill={colorForIndex(theme, 0)} radius={[4, 4, 0, 0]} isAnimationActive={false} />
        </BarChart>
      </ResponsiveContainer>
    </div>
  );
}

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-center justify-between gap-3">
      <span className="text-ink-2">{label}</span>
      <span className="font-medium text-ink tabular">{value}</span>
    </div>
  );
}
