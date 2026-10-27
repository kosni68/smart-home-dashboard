import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Search, Trash2, UserPlus } from 'lucide-react';
import { useState } from 'react';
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
import { CameraSettings } from '@/features/settings/CameraSettings';
import { MqttSettings } from '@/features/settings/MqttSettings';
import { SectionCard } from '@/features/settings/SectionCard';
import { useSection } from '@/features/settings/useSection';
import { useAuth } from '@/hooks/useAuth';
import { useTheme } from '@/hooks/useTheme';
import { useToast } from '@/hooks/useToast';
import { kindLabel } from '@/lib/format';
import type { EnergyRole, GeoResult, MetricRef } from '@/types/api';

const adminTabs = [
  ['general', 'Général'],
  ['weather', 'Météo'],
  ['mqtt', 'MQTT'],
  ['cameras', 'Caméras'],
  ['devices', 'Pièces et équipements'],
  ['energy', 'Énergie'],
  ['retention', 'Rétention'],
  ['notifications', 'Notifications'],
  ['security', 'Sécurité'],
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
          {user && <AccountCard />}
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
            <GeneralSettings />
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
        <TabsContent value="retention">
          <RetentionSettings />
        </TabsContent>
        <TabsContent value="notifications">
          <NotificationSettings />
        </TabsContent>
        <TabsContent value="security">
          <SecuritySettings />
        </TabsContent>
        <TabsContent value="users">
          <UsersSettings />
        </TabsContent>
        <TabsContent value="account">
          <AccountCard />
        </TabsContent>
      </Tabs>
    </>
  );
}

function ThemeCard() {
  const { preference, setPreference } = useTheme();
  return (
    <Card>
      <CardHeader title="Thème de cet appareil" description="Préférence enregistrée dans ce navigateur." />
      <CardBody>
        <div role="radiogroup" aria-label="Thème" className="flex flex-wrap gap-2">
          {(
            [
              ['system', 'Système'],
              ['light', 'Clair'],
              ['dark', 'Sombre'],
            ] as const
          ).map(([value, label]) => (
            <Button key={value} role="radio" aria-checked={preference === value} variant={preference === value ? 'primary' : 'secondary'} onClick={() => setPreference(value)}>
              {label}
            </Button>
          ))}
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

function EnergySettings() {
  const s = useSection('energy');
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors });
  const metrics = (sensors.data ?? []).flatMap((v) => v.readings.map((r) => ({ device_id: v.device_id, kind: r.kind, label: `${v.name} — ${kindLabel(r.kind)} (${r.unit})` })));
  const d = s.draft;
  const setRole = (role: EnergyRole, value: string) => {
    if (!d) return;
    const metric: MetricRef | null = value ? (JSON.parse(value) as MetricRef) : null;
    s.update({ roles: { ...d.roles, [role]: metric } });
  };
  return (
    <SectionCard
      title="Sources énergétiques"
      description="Associez chaque grandeur à une mesure d'un équipement (onduleur, compteur...). Seules les mesures déjà reçues sont proposées."
      loading={s.query.isLoading}
      dirty={s.dirty}
      saving={s.saving}
      error={s.rawError}
      onSave={s.save}
      onReset={s.reset}
    >
      {d && (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
          {(Object.keys(energyRoleLabels) as EnergyRole[]).map((role) => {
            const current = d.roles[role] ?? null;
            return (
              <Field key={role} label={energyRoleLabels[role]}>
                {(p) => (
                  <Select {...p} value={current ? JSON.stringify({ device_id: current.device_id, kind: current.kind }) : ''} onChange={(e) => setRole(role, e.target.value)}>
                    <option value="">Non configuré</option>
                    {current && !metrics.some((m) => m.device_id === current.device_id && m.kind === current.kind) && (
                      <option value={JSON.stringify({ device_id: current.device_id, kind: current.kind })}>Mesure configurée (aucune donnée reçue)</option>
                    )}
                    {metrics.map((m) => (
                      <option key={`${m.device_id}-${m.kind}`} value={JSON.stringify({ device_id: m.device_id, kind: m.kind })}>
                        {m.label}
                      </option>
                    ))}
                  </Select>
                )}
              </Field>
            );
          })}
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

function NotificationSettings() {
  const s = useSection('notifications');
  const d = s.draft;
  return (
    <SectionCard title="Notifications" loading={s.query.isLoading} dirty={s.dirty} saving={s.saving} error={s.rawError} onSave={s.save} onReset={s.reset}>
      {d && (
        <>
          <Switch checked={d.ui_enabled} onCheckedChange={(ui_enabled) => s.update({ ui_enabled })} label="Notifications dans l'interface" />
          <Field label="Gravité minimale notifiée">
            {(p) => (
              <Select {...p} value={d.ui_min_severity} onChange={(e) => s.update({ ui_min_severity: e.target.value as 'warning' })}>
                <option value="info">Info</option>
                <option value="warning">Avertissement</option>
                <option value="error">Erreur</option>
                <option value="critical">Critique</option>
              </Select>
            )}
          </Field>
          <Switch checked={false} onCheckedChange={() => undefined} disabled label="Notifications par e-mail" description="Adaptateur prévu, non disponible dans cette version." />
        </>
      )}
    </SectionCard>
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
              Cookies de session sans attribut Secure (HTTP). Placez l'application derrière un reverse proxy HTTPS et définissez COOKIE_SECURE=true avant toute exposition hors du réseau local.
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
                <p className="text-sm font-medium text-ink">
                  {u.username} {u.id === me?.id && <Badge>vous</Badge>}
                </p>
                <p className="text-xs text-muted">Dernière connexion : {u.last_login_at ? <TimeAgo iso={u.last_login_at} /> : 'jamais'}</p>
              </div>
              <Select aria-label={`Rôle de ${u.username}`} value={u.role} className="h-9 w-40" onChange={(e) => update.mutate({ id: u.id, body: { role: e.target.value } })}>
                <option value="admin">Administrateur</option>
                <option value="viewer">Lecteur</option>
              </Select>
              <Switch checked={u.enabled} onCheckedChange={(enabled) => update.mutate({ id: u.id, body: { enabled } })} label="Actif" />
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
