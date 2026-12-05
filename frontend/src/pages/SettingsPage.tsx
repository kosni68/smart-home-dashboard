import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Check, Plus, Search, Send, Trash2, UserPlus } from 'lucide-react';
import { useId, useState } from 'react';
import { Link, useSearchParams } from 'react-router';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminNotice } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Field, FormError, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { TwoFactorCard } from '@/features/account/TwoFactorCard';
import { BabyphoneSettings } from '@/features/settings/BabyphoneSettings';
import { CameraSettings } from '@/features/settings/CameraSettings';
import { ConfigTransfer } from '@/features/settings/ConfigTransfer';
import { LocationSettings } from '@/features/settings/LocationSettings';
import { ThisDeviceCard } from '@/features/notifications/ThisDeviceCard';
import { DevicePersonalizationCard } from '@/features/personalization/DevicePersonalizationCard';
import { MqttSettings } from '@/features/settings/MqttSettings';
import { SectionCard } from '@/features/settings/SectionCard';
import { useSection } from '@/features/settings/useSection';
import { VoiceSettings } from '@/features/settings/VoiceSettings';
import { useAuth } from '@/hooks/useAuth';
import { themeCategories, themeStyles, useTheme, type NightStyle } from '@/hooks/useTheme';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { kindLabel } from '@/lib/format';
import { useSystemReducedMotion } from '@/lib/motion';
import { formatMinutes, sunSchedule, useHomePositionVersion } from '@/lib/sun';
import type { EnergyRole, GeoResult, MetricRef, PushProvider, PushSettings, PushStatus, Severity, TariffMode, Uuid, WebPushSettings } from '@/types/api';

const adminTabs = [
  ['general', 'Général'],
  ['weather', 'Météo'],
  ['mqtt', 'MQTT'],
  ['cameras', 'Caméras'],
  ['babyphone', 'Babyphone'],
  ['devices', 'Pièces et équipements'],
  ['energy', 'Énergie'],
  ['location', 'Localisation'],
  ['retention', 'Rétention'],
  ['notifications', 'Notifications'],
  ['voice', 'Commande vocale'],
  ['security', 'Sécurité'],
  ['backup', 'Sauvegarde'],
  ['users', 'Utilisateurs'],
  ['account', 'Mon compte'],
] as const;

export function SettingsPage() {
  const { isAdmin, user } = useAuth();
  const [params, setParams] = useSearchParams();
  const tab = params.get('tab') ?? (isAdmin ? 'general' : 'account');

  if (!isAdmin) {
    return (
      <>
        <PageHeader title="Configuration" />
        <div className="flex flex-col gap-4">
          <AdminNotice />
          <ThemeCard />
          {user && <DevicePersonalizationCard />}
          {user && <AccountCard />}
          {user && <TwoFactorCard />}
          {user && <ThisDeviceCard />}
        </div>
      </>
    );
  }

  return (
    <>
      <PageHeader title="Configuration" description="Paramètres enregistrés en base de données ; les secrets restent côté serveur." />
      <Tabs value={tab} onValueChange={(v) => setParams({ tab: v }, { replace: true })}>
        <TabsList>
          {adminTabs.map(([value, label]) => (
            <TabsTrigger key={value} value={value}>
              {label}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabsContent value="general">
          <div className="flex flex-col gap-4">
            <ThemeCard />
            <DevicePersonalizationCard />
            <GeneralSettings />
            <ComfortSettings />
          </div>
        </TabsContent>
        <TabsContent value="weather">
          <WeatherSettings />
        </TabsContent>
        <TabsContent value="mqtt">
          <MqttSettings />
        </TabsContent>
        <TabsContent value="cameras">
          <CameraSettings />
        </TabsContent>
        <TabsContent value="babyphone">
          <BabyphoneSettings />
        </TabsContent>
        <TabsContent value="devices">
          <Card>
            <CardHeader title="Pièces, capteurs et actionneurs" description="Ajout, modification et suppression des pièces, équipements et topics MQTT." />
            <CardBody>
              <Link to="/rooms">
                <Button variant="primary">Ouvrir la gestion des pièces et équipements</Button>
              </Link>
            </CardBody>
          </Card>
        </TabsContent>
        <TabsContent value="energy">
          <EnergySettings />
        </TabsContent>
        <TabsContent value="location">
          <LocationSettings />
        </TabsContent>
        <TabsContent value="retention">
          <RetentionSettings />
        </TabsContent>
        <TabsContent value="notifications">
          <NotificationSettings />
        </TabsContent>
        <TabsContent value="voice">
          <VoiceSettings />
        </TabsContent>
        <TabsContent value="security">
          <SecuritySettings />
        </TabsContent>
        <TabsContent value="backup">
          <ConfigTransfer />
        </TabsContent>
        <TabsContent value="users">
          <UsersSettings />
        </TabsContent>
        <TabsContent value="account">
          <div className="flex flex-col gap-4">
            <AccountCard />
            <TwoFactorCard />
          </div>
        </TabsContent>
      </Tabs>
    </>
  );
}

/** Aperçu d'un style : il porte ses propres attributs, couleurs, polices, formes et effets y sont ceux du style. */
function StylePreview({
  style,
  checked,
  scheme,
  descriptionId,
  onSelect,
}: {
  style: (typeof themeStyles)[number];
  checked: boolean;
  scheme: 'light' | 'dark';
  descriptionId: string;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      aria-label={style.label}
      aria-describedby={descriptionId}
      onClick={onSelect}
      data-style={style.id}
      data-theme={scheme}
      className={cn(
        'style-preview flex flex-col gap-2.5 rounded-xl border p-2.5 text-left transition-colors',
        checked ? 'border-accent ring-1 ring-accent' : 'border-line hover:border-line-strong',
      )}
    >
      <span className="card flex flex-col gap-1 rounded-lg border border-line px-3 py-2.5">
        <span className="heading flex items-center gap-2 text-sm font-semibold text-ink">
          {style.label}
          {checked && <Check className="ml-auto size-4 shrink-0 text-accent" aria-hidden />}
        </span>
        <span id={descriptionId} className="text-xs text-ink-2">
          {style.description}
        </span>
      </span>
      <span className="flex items-center gap-1.5 px-0.5" aria-hidden>
        <span className="h-2 w-8 rounded-full bg-accent" />
        <span className="h-2 w-4 rounded-full bg-line-strong" />
        <span className="h-2 w-4 rounded-full bg-surface-2" />
        {style.scheme && <span className="ml-auto text-xs text-muted">toujours sombre</span>}
      </span>
    </button>
  );
}

/** Style de nuit automatique, du coucher au lever du soleil à la position de la maison. */
function NightStyleField() {
  const { nightStyle, setNightStyle, nightActive } = useTheme();
  useHomePositionVersion();
  const today = sunSchedule();
  return (
    <Field
      label="La nuit"
      hint={
        <>
          Style appliqué en sombre du coucher au lever du soleil, avec un lent fondu au passage.{' '}
          {today.known
            ? `Aujourd'hui : coucher à ${formatMinutes(today.set)}, lever à ${formatMinutes(today.rise)} (position de la météo).`
            : 'Position de la maison inconnue (Configuration › Météo) : de 20:00 à 07:00.'}
          {nightActive && ' Appliqué en ce moment.'}
        </>
      }
    >
      {(p) => (
        <Select {...p} value={nightStyle} onChange={(e) => setNightStyle(e.target.value as NightStyle)} className="sm:max-w-sm">
          <option value="off">Ne pas changer</option>
          <option value="same">Même style, en sombre</option>
          {themeCategories.map((category) => (
            <optgroup key={category.id} label={category.label}>
              {themeStyles
                .filter((s) => s.category === category.id)
                .map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.label}
                  </option>
                ))}
            </optgroup>
          ))}
        </Select>
      )}
    </Field>
  );
}

function ThemeCard() {
  const { preference, setPreference, preferredScheme, style, setStyle, lockedScheme, motion, setMotion } = useTheme();
  const styleId = useId();
  const modeId = useId();
  const motionId = useId();
  const systemReducesMotion = useSystemReducedMotion();
  const current = themeStyles.find((s) => s.id === style);
  return (
    <Card>
      <CardHeader title="Thème de cet appareil" description="Enregistré avec la personnalisation de cet appareil." />
      <CardBody className="flex flex-col gap-5">
        <div className="flex flex-col gap-1.5">
          <span id={styleId} className="text-sm font-medium text-ink">
            Style
          </span>
          {/* Un seul groupe de boutons radio, découpé en catégories (groupes nommés). */}
          <div role="radiogroup" aria-labelledby={styleId} className="flex flex-col gap-5">
            {themeCategories.map((category) => (
              <div key={category.id} role="group" aria-labelledby={`${styleId}-cat-${category.id}`} className="flex flex-col gap-2">
                <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
                  <h3 id={`${styleId}-cat-${category.id}`} className="text-sm font-semibold text-ink">
                    {category.label}
                  </h3>
                  <p className="text-xs text-muted">{category.description}</p>
                </div>
                <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
                  {themeStyles
                    .filter((s) => s.category === category.id)
                    .map((s) => (
                      <StylePreview key={s.id} style={s} checked={style === s.id} scheme={s.scheme ?? preferredScheme} descriptionId={`${styleId}-${s.id}`} onSelect={() => setStyle(s.id)} />
                    ))}
                </div>
              </div>
            ))}
          </div>
        </div>
        <div className="flex flex-col gap-1.5">
          <span id={modeId} className="text-sm font-medium text-ink">
            Mode
          </span>
          <div role="radiogroup" aria-labelledby={modeId} className="flex flex-wrap gap-2">
            {(
              [
                ['system', 'Système'],
                ['light', 'Clair'],
                ['dark', 'Sombre'],
              ] as const
            ).map(([value, label]) => (
              <Button
                key={value}
                role="radio"
                aria-checked={preference === value}
                variant={preference === value ? 'primary' : 'secondary'}
                disabled={lockedScheme !== null}
                onClick={() => setPreference(value)}
              >
                {label}
              </Button>
            ))}
          </div>
          {lockedScheme && (
            <p className="text-xs text-muted">Le style {current?.label} s'affiche toujours en sombre ; ce mode s'appliquera aux autres styles.</p>
          )}
        </div>
        <NightStyleField />
        <div className="flex flex-col gap-1.5">
          <span id={motionId} className="text-sm font-medium text-ink">
            Animations
          </span>
          <div role="radiogroup" aria-labelledby={motionId} className="flex flex-wrap gap-2">
            {(
              [
                ['system', 'Selon le système'],
                ['full', 'Toujours'],
                ['reduced', 'Réduites'],
              ] as const
            ).map(([value, label]) => (
              <Button key={value} role="radio" aria-checked={motion === value} variant={motion === value ? 'primary' : 'secondary'} onClick={() => setMotion(value)}>
                {label}
              </Button>
            ))}
          </div>
          <p className="text-xs text-muted">
            Valeurs qui défilent, icônes météo, ciel du kiosque, équipements animés et transitions. « Selon le système » suit « Afficher les animations
            dans Windows » ou « Réduire les animations » du téléphone : si elles y sont coupées, rien ne bouge ici non plus. « Toujours » anime
            malgré ce réglage ; « Réduites » coupe tout (tablette ancienne).
          </p>
          {motion === 'system' && systemReducesMotion && (
            <p className="text-xs text-ink">Le système de cet appareil demande moins d'animations : choisissez « Toujours » pour les voir.</p>
          )}
        </div>
      </CardBody>
    </Card>
  );
}

function GeneralSettings() {
  const s = useSection('general');
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors });
  const d = s.draft;
  return (
    <SectionCard title="Affichage et unités" loading={s.query.isLoading} dirty={s.dirty} saving={s.saving} error={s.rawError} onSave={s.save} onReset={s.reset}>
      {d && (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <Field label="Unité de température">
            {(p) => (
              <Select {...p} value={d.temperature_unit} onChange={(e) => s.update({ temperature_unit: e.target.value as 'celsius' })}>
                <option value="celsius">Degrés Celsius (°C)</option>
                <option value="fahrenheit">Degrés Fahrenheit (°F)</option>
              </Select>
            )}
          </Field>
          <Field label="Fuseau horaire (scénarios, énergie)" error={s.fieldError('timezone')}>
            {(p) => <Input {...p} value={d.timezone} onChange={(e) => s.update({ timezone: e.target.value })} placeholder="Europe/Paris" />}
          </Field>
          <Field label="Capteur de température extérieure" error={s.fieldError('outdoor_device_id')}>
            {(p) => (
              <Select {...p} value={d.outdoor_device_id ?? ''} onChange={(e) => s.update({ outdoor_device_id: e.target.value || null })}>
                <option value="">Aucun</option>
                {sensors.data?.map((x) => (
                  <option key={x.device_id} value={x.device_id}>
                    {x.room_name ? `${x.room_name} — ${x.name}` : x.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Aperçus caméra sur la vue d'ensemble" error={s.fieldError('dashboard_camera_previews')}>
            {(p) => <Input {...p} type="number" min={0} max={6} value={d.dashboard_camera_previews} onChange={(e) => s.update({ dashboard_camera_previews: Number(e.target.value) })} />}
          </Field>
          <Switch checked={d.show_humidity} onCheckedChange={(show_humidity) => s.update({ show_humidity })} label="Afficher l'humidité" />
        </div>
      )}
    </SectionCard>
  );
}

function WeatherSettings() {
  const s = useSection('weather');
  const [q, setQ] = useState('');
  const [results, setResults] = useState<GeoResult[] | null>(null);
  const search = useMutation({ mutationFn: () => api.geocode(q), onSuccess: (r) => setResults(r.results) });
  const d = s.draft;
  return (
    <SectionCard
      title="Météo"
      description="Fournisseur : Open-Meteo (gratuit, usage non commercial, attribution CC BY 4.0). Les données sont mises en cache côté serveur."
      loading={s.query.isLoading}
      dirty={s.dirty}
      saving={s.saving}
      error={s.rawError}
      onSave={s.save}
      onReset={s.reset}
    >
      {d && (
        <>
          <Switch checked={d.enabled} onCheckedChange={(enabled) => s.update({ enabled })} label="Module météo activé" />
          <div className="flex flex-col gap-2 rounded-xl border border-line p-3">
            <div className="flex gap-2">
              <Input aria-label="Rechercher une commune" value={q} onChange={(e) => setQ(e.target.value)} placeholder="Rechercher une commune…" />
              <Button onClick={() => search.mutate()} loading={search.isPending} disabled={q.trim().length < 2}>
                <Search className="size-4" aria-hidden /> Rechercher
              </Button>
            </div>
            {search.error && <FormError message={errorMessage(search.error)} />}
            {results && results.length === 0 && <p className="text-sm text-muted">Aucun résultat.</p>}
            {results && results.length > 0 && (
              <ul className="flex flex-col gap-1">
                {results.map((r) => (
                  <li key={`${r.latitude},${r.longitude}`}>
                    <button
                      type="button"
                      className="w-full rounded-lg px-2 py-1.5 text-left text-sm hover:bg-surface-2"
                      onClick={() => {
                        s.update({ latitude: r.latitude, longitude: r.longitude, location_name: [r.name, r.admin1, r.country].filter(Boolean).join(', ') });
                        setResults(null);
                      }}
                    >
                      {r.name} <span className="text-muted">{[r.admin1, r.country].filter(Boolean).join(', ')} · {r.latitude.toFixed(3)}, {r.longitude.toFixed(3)}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <Field label="Nom affiché" error={s.fieldError('location_name')}>
              {(p) => <Input {...p} value={d.location_name ?? ''} onChange={(e) => s.update({ location_name: e.target.value || null })} />}
            </Field>
            <Field label="Latitude" error={s.fieldError('latitude')}>
              {(p) => <Input {...p} type="number" step="0.0001" value={d.latitude ?? ''} onChange={(e) => s.update({ latitude: e.target.value === '' ? null : Number(e.target.value) })} />}
            </Field>
            <Field label="Longitude" error={s.fieldError('longitude')}>
              {(p) => <Input {...p} type="number" step="0.0001" value={d.longitude ?? ''} onChange={(e) => s.update({ longitude: e.target.value === '' ? null : Number(e.target.value) })} />}
            </Field>
            <Field label="Actualisation (minutes)" error={s.fieldError('refresh_minutes')}>
              {(p) => <Input {...p} type="number" min={10} max={180} value={d.refresh_minutes} onChange={(e) => s.update({ refresh_minutes: Number(e.target.value) })} />}
            </Field>
          </div>
        </>
      )}
    </SectionCard>
  );
}

const energyRoleLabels: Record<EnergyRole, string> = {
  pv_power: 'Puissance photovoltaïque (W)',
  consumption_power: 'Puissance consommée (W)',
  grid_import_power: 'Puissance importée du réseau (W)',
  grid_export_power: 'Puissance injectée sur le réseau (W)',
  pv_energy_total: 'Production cumulée (Wh)',
  consumption_energy_total: 'Consommation cumulée (Wh)',
  grid_import_energy_total: 'Import cumulé (Wh)',
  grid_export_energy_total: 'Injection cumulée (Wh)',
};

/** Unité attendue pour chaque grandeur : seules les mesures de cette unité sont proposées. */
const energyRoleUnits: Record<EnergyRole, string> = {
  pv_power: 'W',
  consumption_power: 'W',
  grid_import_power: 'W',
  grid_export_power: 'W',
  pv_energy_total: 'Wh',
  consumption_energy_total: 'Wh',
  grid_import_energy_total: 'Wh',
  grid_export_energy_total: 'Wh',
};

function EnergySettings() {
  const s = useSection('energy');
  const sources = useQuery({ queryKey: keys.measurementSources, queryFn: api.measurementSources });
  // Une option par (équipement, type de mesure, topic) reçu : permet de choisir
  // le topic précis quand un même équipement en expose plusieurs pour un type.
  const metrics = (sources.data ?? []).map((m) => ({
    device_id: m.device_id,
    kind: m.kind,
    unit: m.unit,
    topic: m.topic ?? null,
    label: m.topic
      ? `${m.device_name} — ${kindLabel(m.kind)} (${m.unit}) · ${m.topic}`
      : `${m.device_name} — ${kindLabel(m.kind)} (${m.unit})`,
  }));
  const d = s.draft;
  const roleValue = (m: { device_id: Uuid; kind: string; topic?: string | null } | null) =>
    m ? JSON.stringify({ device_id: m.device_id, kind: m.kind, topic: m.topic ?? null }) : '';
  const setRole = (role: EnergyRole, value: string) => {
    if (!d) return;
    const metric: MetricRef | null = value ? (JSON.parse(value) as MetricRef) : null;
    s.update({ roles: { ...d.roles, [role]: metric } });
  };
  const num = (v: string) => (v === '' ? null : Number(v));
  return (
    <SectionCard
      title="Énergie"
      description="Sources de mesure, tarif d'électricité et installation photovoltaïque."
      loading={s.query.isLoading}
      dirty={s.dirty}
      saving={s.saving}
      error={s.rawError}
      onSave={s.save}
      onReset={s.reset}
    >
      {d && (
        <>
          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Sources de mesure</legend>
            <p className="text-xs text-muted">Associez chaque grandeur à une mesure d'un équipement (onduleur, compteur...). Seules les mesures reçues récemment et de la bonne unité sont proposées.</p>
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              {(Object.keys(energyRoleLabels) as EnergyRole[]).map((role) => {
                const current = d.roles[role] ?? null;
                const candidates = metrics.filter((m) => m.unit === energyRoleUnits[role]);
                const matches = (m: (typeof metrics)[number]) =>
                  !!current && m.device_id === current.device_id && m.kind === current.kind && m.topic === (current.topic ?? null);
                const currentReceived = metrics.find(matches);
                return (
                  <Field key={role} label={energyRoleLabels[role]}>
                    {(p) => (
                      <Select {...p} value={roleValue(current)} onChange={(e) => setRole(role, e.target.value)}>
                        <option value="">Non configuré</option>
                        {current && !candidates.some(matches) && (
                          <option value={roleValue(current)}>
                            {currentReceived
                              ? `${currentReceived.label} — unité incompatible`
                              : 'Mesure configurée (aucune donnée reçue)'}
                          </option>
                        )}
                        {candidates.map((m) => (
                          <option key={`${m.device_id}-${m.kind}-${m.topic ?? ''}`} value={roleValue(m)}>
                            {m.label}
                          </option>
                        ))}
                      </Select>
                    )}
                  </Field>
                );
              })}
            </div>
          </fieldset>

          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Tarif d'électricité (TTC)</legend>
            <p className="text-xs text-muted">Coût calculé sur le compteur d'import réseau (à défaut, de consommation). Répartition heures pleines / creuses à l'heure près.</p>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <Field label="Formule">
                {(p) => (
                  <Select {...p} value={d.tariff.mode} onChange={(e) => s.update({ tariff: { ...d.tariff, mode: e.target.value as TariffMode } })}>
                    <option value="none">Non renseignée</option>
                    <option value="base">Base (prix unique)</option>
                    <option value="peak_offpeak">Heures pleines / heures creuses</option>
                  </Select>
                )}
              </Field>
              {d.tariff.mode === 'base' && (
                <Field label="Prix du kWh (€)" error={s.fieldError('tariff.base_price')}>
                  {(p) => <Input {...p} type="number" step="0.0001" min={0} value={d.tariff.base_price ?? ''} onChange={(e) => s.update({ tariff: { ...d.tariff, base_price: num(e.target.value) } })} />}
                </Field>
              )}
              {d.tariff.mode === 'peak_offpeak' && (
                <>
                  <Field label="Heures pleines (€/kWh)" error={s.fieldError('tariff.peak_price')}>
                    {(p) => <Input {...p} type="number" step="0.0001" min={0} value={d.tariff.peak_price ?? ''} onChange={(e) => s.update({ tariff: { ...d.tariff, peak_price: num(e.target.value) } })} />}
                  </Field>
                  <Field label="Heures creuses (€/kWh)" error={s.fieldError('tariff.offpeak_price')}>
                    {(p) => <Input {...p} type="number" step="0.0001" min={0} value={d.tariff.offpeak_price ?? ''} onChange={(e) => s.update({ tariff: { ...d.tariff, offpeak_price: num(e.target.value) } })} />}
                  </Field>
                </>
              )}
              <Field label="Rachat du surplus (€/kWh)" hint="Facultatif" error={s.fieldError('tariff.export_price')}>
                {(p) => <Input {...p} type="number" step="0.0001" min={0} value={d.tariff.export_price ?? ''} onChange={(e) => s.update({ tariff: { ...d.tariff, export_price: num(e.target.value) } })} />}
              </Field>
            </div>
            {d.tariff.mode === 'peak_offpeak' && (
              <div className="flex flex-col gap-2">
                <span className="text-sm font-medium text-ink">Plages d'heures creuses</span>
                {d.tariff.offpeak_hours.map((r, i) => {
                  const setRange = (patch: Partial<typeof r>) =>
                    s.update({ tariff: { ...d.tariff, offpeak_hours: d.tariff.offpeak_hours.map((x, j) => (j === i ? { ...x, ...patch } : x)) } });
                  return (
                    <div key={i} className="flex items-center gap-2">
                      <Input aria-label={`Début de la plage ${i + 1}`} type="time" className="w-32" value={r.start} onChange={(e) => setRange({ start: e.target.value })} />
                      <span className="text-sm text-ink-2">à</span>
                      <Input aria-label={`Fin de la plage ${i + 1}`} type="time" className="w-32" value={r.end} onChange={(e) => setRange({ end: e.target.value })} />
                      <Button size="icon" variant="ghost" aria-label={`Retirer la plage ${i + 1}`} disabled={d.tariff.offpeak_hours.length <= 1} onClick={() => s.update({ tariff: { ...d.tariff, offpeak_hours: d.tariff.offpeak_hours.filter((_, j) => j !== i) } })}>
                        <Trash2 className="size-4" />
                      </Button>
                    </div>
                  );
                })}
                {s.fieldError('tariff.offpeak_hours') && <FormError message={s.fieldError('tariff.offpeak_hours')} />}
                {d.tariff.offpeak_hours.length < 4 && (
                  <div>
                    <Button size="sm" onClick={() => s.update({ tariff: { ...d.tariff, offpeak_hours: [...d.tariff.offpeak_hours, { start: '12:00', end: '14:00' }] } })}>
                      <Plus className="size-4" aria-hidden /> Ajouter une plage
                    </Button>
                  </div>
                )}
              </div>
            )}
          </fieldset>

          <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
            <legend className="px-1 text-sm font-medium text-ink">Installation photovoltaïque (prévision)</legend>
            <p className="text-xs text-muted">Production estimée à partir de l'irradiance prévue par Open-Meteo sur le plan des panneaux. Nécessite le module météo.</p>
            <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
              <Field label="Puissance crête (kWc)" hint="Vide : pas de prévision" error={s.fieldError('pv_system.peak_power_kw')}>
                {(p) => <Input {...p} type="number" step="0.1" min={0} value={d.pv_system.peak_power_kw ?? ''} onChange={(e) => s.update({ pv_system: { ...d.pv_system, peak_power_kw: num(e.target.value) } })} />}
              </Field>
              <Field label="Inclinaison (°)" hint="0 = à plat" error={s.fieldError('pv_system.tilt')}>
                {(p) => <Input {...p} type="number" min={0} max={90} value={d.pv_system.tilt} onChange={(e) => s.update({ pv_system: { ...d.pv_system, tilt: Number(e.target.value) } })} />}
              </Field>
              <Field label="Orientation (°)" hint="0 = sud, -90 = est, 90 = ouest" error={s.fieldError('pv_system.azimuth')}>
                {(p) => <Input {...p} type="number" min={-180} max={180} value={d.pv_system.azimuth} onChange={(e) => s.update({ pv_system: { ...d.pv_system, azimuth: Number(e.target.value) } })} />}
              </Field>
              <Field label="Rendement global" hint="0,75 à 0,85 en général" error={s.fieldError('pv_system.performance_ratio')}>
                {(p) => <Input {...p} type="number" step="0.01" min={0.5} max={1} value={d.pv_system.performance_ratio} onChange={(e) => s.update({ pv_system: { ...d.pv_system, performance_ratio: Number(e.target.value) } })} />}
              </Field>
            </div>
          </fieldset>
        </>
      )}
    </SectionCard>
  );
}

function ComfortSettings() {
  const s = useSection('comfort');
  const d = s.draft;
  const fields: [keyof NonNullable<typeof d>, string, string][] = [
    ['temperature_min', 'Température minimale (°C)', 'En dessous : pièce trop fraîche'],
    ['temperature_max', 'Température maximale (°C)', 'Au-dessus : pièce trop chaude'],
    ['humidity_min', 'Humidité minimale (%)', 'Air trop sec en dessous'],
    ['humidity_max', 'Humidité maximale (%)', 'Risque de condensation au-dessus'],
  ];
  return (
    <SectionCard
      title="Confort et aération"
      description="Plages utilisées par le conseil d'aération (vue d'ensemble, mode kiosque) et le résumé de nuit."
      loading={s.query.isLoading}
      dirty={s.dirty}
      saving={s.saving}
      error={s.rawError}
      onSave={s.save}
      onReset={s.reset}
    >
      {d && (
        <div className="flex flex-col gap-4">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
            {fields.map(([key, label, hint]) => (
              <Field key={key} label={label} hint={hint} error={s.fieldError(key)}>
                {(p) => <Input {...p} type="number" step="0.5" value={d[key]} onChange={(e) => s.update({ [key]: Number(e.target.value) } as Partial<typeof d>)} />}
              </Field>
            ))}
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <Field label="Début de la nuit" hint="Résumé de nuit (heure locale)" error={s.fieldError('night_start')}>
              {(p) => <Input {...p} type="time" value={d.night_start} onChange={(e) => e.target.value && s.update({ night_start: e.target.value })} />}
            </Field>
            <Field label="Fin de la nuit" error={s.fieldError('night_end')}>
              {(p) => <Input {...p} type="time" value={d.night_end} onChange={(e) => e.target.value && s.update({ night_end: e.target.value })} />}
            </Field>
          </div>
        </div>
      )}
    </SectionCard>
  );
}

function RetentionSettings() {
  const s = useSection('retention');
  const d = s.draft;
  const fields: [keyof NonNullable<typeof d>, string, string][] = [
    ['raw_measurements_days', 'Mesures brutes', 'Ensuite agrégées par heure'],
    ['hourly_measurements_days', 'Agrégats horaires', 'Doit couvrir la rétention brute'],
    ['events_days', "Journal d'événements", ''],
    ['alerts_days', 'Alertes résolues', ''],
    ['commands_days', "Commandes d'équipements", ''],
    ['automation_runs_days', 'Exécutions de scénarios', ''],
    ['location_points_days', 'Positions des téléphones', 'Données personnelles : gardez-les peu de temps'],
  ];
  return (
    <SectionCard title="Rétention des historiques (jours)" description="Purge et agrégation automatiques toutes les heures." loading={s.query.isLoading} dirty={s.dirty} saving={s.saving} error={s.rawError} onSave={s.save} onReset={s.reset}>
      {d && (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {fields.map(([key, label, hint]) => (
            <Field key={key} label={label} hint={hint || undefined} error={s.fieldError(key)}>
              {(p) => <Input {...p} type="number" min={1} value={d[key]} onChange={(e) => s.update({ [key]: Number(e.target.value) } as Partial<typeof d>)} />}
            </Field>
          ))}
        </div>
      )}
    </SectionCard>
  );
}

function SeveritySelect({ value, onChange, ...props }: { value: Severity; onChange: (v: Severity) => void; id?: string }) {
  return (
    <Select {...props} value={value} onChange={(e) => onChange(e.target.value as Severity)}>
      <option value="info">Info</option>
      <option value="warning">Avertissement</option>
      <option value="error">Erreur</option>
      <option value="critical">Critique</option>
    </Select>
  );
}

const pushProviders: Record<PushProvider, { label: string; token: string; tokenHint: string }> = {
  ntfy: {
    label: 'ntfy (ntfy.sh ou serveur auto-hébergé)',
    token: "Jeton d'accès (facultatif)",
    tokenHint: 'Jeton « tk_… » ou « utilisateur:mot de passe », uniquement si le sujet est protégé.',
  },
  gotify: { label: 'Gotify (auto-hébergé)', token: "Jeton d'application", tokenHint: 'Créé dans Gotify › Apps.' },
  telegram: { label: 'Telegram (bot)', token: 'Jeton du bot', tokenHint: 'Fourni par @BotFather (format 123456:ABC…).' },
};

function NotificationSettings() {
  const s = useSection('notifications');
  const d = s.draft;
  return (
    <div className="flex flex-col gap-4">
      <SectionCard title="Notifications" loading={s.query.isLoading} dirty={s.dirty} saving={s.saving} error={s.rawError} onSave={s.save} onReset={s.reset}>
        {d && (
          <>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <Switch checked={d.ui_enabled} onCheckedChange={(ui_enabled) => s.update({ ui_enabled })} label="Notifications dans l'interface" />
              <Field label="Gravité minimale (interface)">{(p) => <SeveritySelect {...p} value={d.ui_min_severity} onChange={(ui_min_severity) => s.update({ ui_min_severity })} />}</Field>
            </div>
            <WebPushFields s={s} />
            <PushFields s={s} />
            <Switch checked={false} onCheckedChange={() => undefined} disabled label="Notifications par e-mail" description="Adaptateur prévu, non disponible dans cette version." />
          </>
        )}
      </SectionCard>
      <ThisDeviceCard />
      <PushTokenCard draft={d?.push} />
    </div>
  );
}

function SendStatus({ status }: { status: PushStatus | undefined }) {
  if (!status || (!status.last_error && !status.last_success_at)) return null;
  return (
    <p className={status.last_error ? 'text-sm text-critical' : 'text-sm text-ink-2'}>
      {status.last_error ? (
        <>
          Dernier échec <TimeAgo iso={status.last_error_at} /> : {status.last_error}
        </>
      ) : (
        <>
          Dernier envoi réussi <TimeAgo iso={status.last_success_at} /> ({status.sent} envoyée{status.sent > 1 ? 's' : ''})
        </>
      )}
    </p>
  );
}

function WebPushFields({ s }: { s: ReturnType<typeof useSection<'notifications'>> }) {
  const w = s.draft!.web_push;
  const set = (patch: Partial<WebPushSettings>) => s.update({ web_push: { ...w, ...patch } });
  return (
    <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
      <legend className="px-1 text-sm font-medium text-ink">Notifications Web Push (navigateur, application installée)</legend>
      <Switch
        checked={w.enabled}
        onCheckedChange={(enabled) => set({ enabled })}
        label="Envoyer les alertes aux appareils abonnés"
        description="Chaque utilisateur abonne ses appareils dans « Cet appareil » (connexion HTTPS requise). Aucun service tiers à configurer."
      />
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Gravité minimale (Web Push)" error={s.fieldError('web_push.min_severity')}>
          {(fp) => <SeveritySelect {...fp} value={w.min_severity} onChange={(min_severity) => set({ min_severity })} />}
        </Field>
      </div>
      <Switch checked={w.send_resolved} onCheckedChange={(send_resolved) => set({ send_resolved })} label="Prévenir aussi quand une alerte est résolue" />
      <SendStatus status={s.meta?.web_push_status} />
    </fieldset>
  );
}

function PushFields({ s }: { s: ReturnType<typeof useSection<'notifications'>> }) {
  const d = s.draft!;
  const p = d.push;
  const set = (patch: Partial<PushSettings>) => s.update({ push: { ...p, ...patch } });
  return (
    <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
      <legend className="px-1 text-sm font-medium text-ink">Notifications push par un service (ntfy, Gotify, Telegram)</legend>
      <Switch
        checked={p.enabled}
        onCheckedChange={(enabled) => set({ enabled })}
        label="Envoyer les alertes sur le téléphone"
        description="Alertes, rappels et notifications de scénarios, même quand le tableau de bord est fermé."
      />
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Service">
          {(fp) => (
            <Select {...fp} value={p.provider} onChange={(e) => set({ provider: e.target.value as PushProvider })}>
              {(Object.keys(pushProviders) as PushProvider[]).map((k) => (
                <option key={k} value={k}>
                  {pushProviders[k].label}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Field label="Gravité minimale (push)" error={s.fieldError('push.min_severity')}>
          {(fp) => <SeveritySelect {...fp} value={p.min_severity} onChange={(min_severity) => set({ min_severity })} />}
        </Field>
        {p.provider !== 'telegram' && (
          <Field label="Adresse du serveur" hint={p.provider === 'ntfy' ? 'https://ntfy.sh ou votre serveur' : 'ex. : http://192.168.1.20:8070'} error={s.fieldError('push.server_url')}>
            {(fp) => <Input {...fp} value={p.server_url ?? ''} onChange={(e) => set({ server_url: e.target.value || null })} placeholder={p.provider === 'ntfy' ? 'https://ntfy.sh' : 'http://'} autoComplete="off" />}
          </Field>
        )}
        {p.provider === 'ntfy' && (
          <Field label="Sujet" hint="Choisissez un nom difficile à deviner sur ntfy.sh (sujets publics)." error={s.fieldError('push.topic')}>
            {(fp) => <Input {...fp} value={p.topic ?? ''} onChange={(e) => set({ topic: e.target.value || null })} placeholder="maison-alertes-7f3k" autoComplete="off" />}
          </Field>
        )}
        {p.provider === 'telegram' && (
          <Field label="Destinataire" hint="Identifiant numérique de la conversation, ou @nom_du_canal." error={s.fieldError('push.chat_id')}>
            {(fp) => <Input {...fp} value={p.chat_id ?? ''} onChange={(e) => set({ chat_id: e.target.value || null })} placeholder="123456789" autoComplete="off" />}
          </Field>
        )}
      </div>
      <Switch checked={p.send_resolved} onCheckedChange={(send_resolved) => set({ send_resolved })} label="Prévenir aussi quand une alerte est résolue" />
      <SendStatus status={s.meta?.push_status} />
    </fieldset>
  );
}

function PushTokenCard({ draft }: { draft: PushSettings | undefined }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings });
  const [token, setToken] = useState('');
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);
  const tokenSet = settings.data?.meta.push_token_set ?? false;
  const provider = pushProviders[draft?.provider ?? 'ntfy'];
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.settings });
  const save = useMutation({
    mutationFn: () => api.setPushToken(token),
    onSuccess: () => {
      setToken('');
      push({ title: 'Jeton enregistré', message: 'Il est chiffré côté serveur et ne sera plus affiché.', tone: 'success' });
      refresh();
    },
  });
  const clear = useMutation({ mutationFn: api.clearPushToken, onSuccess: refresh });
  const test = useMutation({ mutationFn: () => api.testPush(draft), onSuccess: setResult, onError: (e) => setResult({ ok: false, message: errorMessage(e) }) });
  const error = save.error instanceof ApiError ? save.error : null;
  return (
    <Card>
      <CardHeader title={provider.token} description={`${provider.tokenHint} Stocké chiffré ; jamais renvoyé au navigateur.`} />
      <CardBody className="flex flex-col gap-3">
        <p className="text-sm text-ink-2">{tokenSet ? 'Un jeton est enregistré.' : 'Aucun jeton enregistré.'}</p>
        <form
          className="flex flex-col gap-2 sm:flex-row sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <Field label={tokenSet ? 'Remplacer le jeton' : 'Jeton'} error={error?.fieldMessage('token')} className="flex-1">
            {(p) => <Input {...p} type="password" value={token} onChange={(e) => setToken(e.target.value)} autoComplete="off" />}
          </Field>
          <Button type="submit" variant="primary" loading={save.isPending} disabled={!token.trim()}>
            Enregistrer le jeton
          </Button>
          {tokenSet && (
            <Button onClick={() => clear.mutate()} loading={clear.isPending}>
              Supprimer
            </Button>
          )}
        </form>
        <div className="flex flex-col gap-2 border-t border-line pt-3 sm:flex-row sm:items-center">
          <Button onClick={() => test.mutate()} loading={test.isPending} disabled={!draft}>
            <Send className="size-4" aria-hidden /> Envoyer une notification de test
          </Button>
          <span className="text-xs text-muted">Utilise les réglages affichés ci-dessus, même non enregistrés.</span>
        </div>
        {result && (
          <p role="status" className={result.ok ? 'rounded-lg bg-good-soft p-2 text-sm text-ink' : 'rounded-lg bg-critical-soft p-2 text-sm text-ink'}>
            {result.message}
          </p>
        )}
      </CardBody>
    </Card>
  );
}

function SecuritySettings() {
  const s = useSection('security');
  const d = s.draft;
  return (
    <SectionCard title="Sécurité" description={`Réseaux autorisés pour les caméras et le broker : ${s.meta?.allowed_networks?.join(', ') ?? '—'} (variable ALLOWED_NETWORKS).`} loading={s.query.isLoading} dirty={s.dirty} saving={s.saving} error={s.rawError} onSave={s.save} onReset={s.reset}>
      {d && (
        <>
          <Switch
            checked={d.anonymous_read}
            onCheckedChange={(anonymous_read) => s.update({ anonymous_read })}
            label="Consultation sans connexion (mode kiosque)"
            description="Lecture seule pour toute personne ayant accès au réseau local, y compris les caméras. À n'activer que sur un réseau de confiance."
          />
          <Switch
            checked={d.device_commands_enabled}
            onCheckedChange={(device_commands_enabled) => s.update({ device_commands_enabled })}
            label="Autoriser l'envoi de commandes MQTT aux équipements"
            description="Volets et futurs actionneurs. Les commandes restent réservées aux administrateurs."
          />
          {!s.meta?.cookie_secure && (
            <p className="rounded-lg bg-warning-soft p-3 text-sm text-ink">
              Connexion en HTTP : cookies de session sans attribut Secure. Activez le service HTTPS (profil Compose « https ») et utilisez l'adresse https://… avant toute exposition hors du réseau local.
            </p>
          )}
        </>
      )}
    </SectionCard>
  );
}

function UsersSettings() {
  const qc = useQueryClient();
  const { push } = useToast();
  const { user: me } = useAuth();
  const users = useQuery({ queryKey: keys.users, queryFn: api.users });
  const [form, setForm] = useState({ username: '', password: '', role: 'viewer' });
  const [deleting, setDeleting] = useState<string | null>(null);
  const [resetting, setResetting] = useState<{ id: string; username: string } | null>(null);
  const resetTotp = useMutation({
    mutationFn: (id: string) => api.resetUserTotp(id),
    onSuccess: () => {
      push({ title: 'Double authentification réinitialisée', message: 'Le compte se connecte de nouveau avec son seul mot de passe.', tone: 'success' });
      setResetting(null);
      void qc.invalidateQueries({ queryKey: keys.users });
    },
    onError: (e) => push({ title: 'Réinitialisation refusée', message: errorMessage(e), tone: 'error' }),
  });
  const create = useMutation({
    mutationFn: () => api.createUser(form),
    onSuccess: () => {
      setForm({ username: '', password: '', role: 'viewer' });
      push({ title: 'Compte créé', tone: 'success' });
      void qc.invalidateQueries({ queryKey: keys.users });
    },
  });
  const update = useMutation({
    mutationFn: ({ id, body }: { id: string; body: { role?: string; enabled?: boolean } }) => api.updateUser(id, body),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.users }),
    onError: (e) => push({ title: 'Modification refusée', message: errorMessage(e), tone: 'error' }),
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteUser(id),
    onSuccess: () => {
      setDeleting(null);
      void qc.invalidateQueries({ queryKey: keys.users });
    },
    onError: (e) => push({ title: 'Suppression refusée', message: errorMessage(e), tone: 'error' }),
  });
  const error = create.error instanceof ApiError ? create.error : null;
  return (
    <div className="flex flex-col gap-4">
      <Card>
        <CardHeader title="Comptes" description="Administrateurs : configuration et commandes. Lecteurs : consultation." />
        <CardBody className="flex flex-col gap-2">
          {users.data?.map((u) => (
            <div key={u.id} className="flex flex-col gap-2 rounded-lg border border-line px-3 py-2 sm:flex-row sm:items-center">
              <div className="min-w-0 flex-1">
                <p className="flex flex-wrap items-center gap-1.5 text-sm font-medium text-ink">
                  {u.username} {u.id === me?.id && <Badge>vous</Badge>}
                  {u.totp_enabled && <Badge tone="good">Double authentification</Badge>}
                </p>
                <p className="text-xs text-muted">Dernière connexion : {u.last_login_at ? <TimeAgo iso={u.last_login_at} /> : 'jamais'}</p>
              </div>
              <Select aria-label={`Rôle de ${u.username}`} value={u.role} className="h-9 w-40" onChange={(e) => update.mutate({ id: u.id, body: { role: e.target.value } })}>
                <option value="admin">Administrateur</option>
                <option value="viewer">Lecteur</option>
              </Select>
              <Switch checked={u.enabled} onCheckedChange={(enabled) => update.mutate({ id: u.id, body: { enabled } })} label="Actif" />
              {u.totp_enabled && u.id !== me?.id && (
                <Button size="sm" variant="ghost" onClick={() => setResetting({ id: u.id, username: u.username })}>
                  Réinitialiser la 2FA
                </Button>
              )}
              <Button size="sm" variant="ghost" disabled={u.id === me?.id} onClick={() => setDeleting(u.id)} aria-label={`Supprimer ${u.username}`}>
                <Trash2 className="size-4" />
              </Button>
            </div>
          ))}
        </CardBody>
      </Card>
      <Card>
        <CardHeader title="Nouveau compte" />
        <CardBody>
          <form
            className="grid grid-cols-1 gap-3 sm:grid-cols-4"
            onSubmit={(e) => {
              e.preventDefault();
              create.mutate();
            }}
          >
            <Field label="Identifiant" error={error?.fieldMessage('username')}>
              {(p) => <Input {...p} value={form.username} onChange={(e) => setForm({ ...form, username: e.target.value })} autoComplete="off" />}
            </Field>
            <Field label="Mot de passe" hint="12 caractères minimum" error={error?.fieldMessage('password') ?? (form.password && form.password.length < 12 ? '12 caractères minimum' : undefined)}>
              {(p) => <Input {...p} type="password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} autoComplete="new-password" />}
            </Field>
            <Field label="Rôle">
              {(p) => (
                <Select {...p} value={form.role} onChange={(e) => setForm({ ...form, role: e.target.value })}>
                  <option value="viewer">Lecteur</option>
                  <option value="admin">Administrateur</option>
                </Select>
              )}
            </Field>
            <div className="flex items-end">
              <Button type="submit" variant="primary" loading={create.isPending} disabled={!form.username || form.password.length < 12}>
                <UserPlus className="size-4" aria-hidden /> Créer
              </Button>
            </div>
          </form>
        </CardBody>
      </Card>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title="Supprimer ce compte ?"
        description="Ses sessions seront révoquées immédiatement."
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting)}
      />
      <ConfirmDialog
        open={resetting !== null}
        onOpenChange={(o) => !o && setResetting(null)}
        title={`Réinitialiser la double authentification de « ${resetting?.username} » ?`}
        description="À utiliser si son téléphone et ses codes de secours sont perdus : ses sessions sont révoquées et le mot de passe suffit de nouveau pour se connecter."
        confirmLabel="Réinitialiser"
        loading={resetTotp.isPending}
        onConfirm={() => resetting && resetTotp.mutate(resetting.id)}
      />
    </div>
  );
}

function AccountCard() {
  const { push } = useToast();
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const change = useMutation({
    mutationFn: () => api.changePassword(current, next),
    onSuccess: () => {
      setCurrent('');
      setNext('');
      push({ title: 'Mot de passe modifié', message: 'Vos autres sessions ont été déconnectées.', tone: 'success' });
    },
  });
  const error = change.error instanceof ApiError ? change.error : null;
  return (
    <Card>
      <CardHeader title="Changer mon mot de passe" />
      <CardBody>
        <form
          className="grid max-w-xl grid-cols-1 gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            change.mutate();
          }}
        >
          <Field label="Mot de passe actuel" error={error?.fieldMessage('current_password')}>
            {(p) => <Input {...p} type="password" value={current} onChange={(e) => setCurrent(e.target.value)} autoComplete="current-password" />}
          </Field>
          <Field label="Nouveau mot de passe" hint="12 caractères minimum" error={error?.fieldMessage('new_password')}>
            {(p) => <Input {...p} type="password" value={next} onChange={(e) => setNext(e.target.value)} autoComplete="new-password" />}
          </Field>
          {error && error.fields.length === 0 && <FormError message={error.message} />}
          <div>
            <Button type="submit" variant="primary" loading={change.isPending} disabled={!current || next.length < 12}>
              Modifier
            </Button>
          </div>
        </form>
      </CardBody>
    </Card>
  );
}
