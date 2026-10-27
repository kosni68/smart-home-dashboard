import { useQuery } from '@tanstack/react-query';
import { Battery, Home, PlugZap, Sun, UtilityPole } from 'lucide-react';
import { useState } from 'react';
import { Bar, BarChart, CartesianGrid, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';
import { api, keys } from '@/api/endpoints';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Select } from '@/components/ui/form';
import { colorForIndex, useChartTheme } from '@/features/charts/useChartTheme';
import { formatEnergy, formatNumber, formatPower } from '@/lib/format';
import type { EnergyRole, EnergySummary } from '@/types/api';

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
    </>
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
                  <span className="text-xs text-muted">{value?.ts ? <TimeAgo iso={value.ts} /> : 'aucune mesure reçue'}</span>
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
    <div className="h-64" role="img" aria-label="Énergie par période en kWh">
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
