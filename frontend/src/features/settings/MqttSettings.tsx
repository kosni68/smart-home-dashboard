import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ArrowLeftRight, Box, KeyRound, PlugZap, Server, Stethoscope, type LucideIcon } from 'lucide-react';
import { useState } from 'react';
import { Link } from 'react-router';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { StatusBadge, TimeAgo, mqttStatus } from '@/components/status';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Field, FormError, Input } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import type { MqttMode, PasswordSource } from '@/types/api';
import { IntegratedBroker } from './IntegratedBroker';
import { SectionCard } from './SectionCard';
import { useSection } from './useSection';

const passwordSourceLabels: Record<PasswordSource, string> = {
  none: 'aucun mot de passe défini',
  environment: 'variable MQTT_PASSWORD (.env)',
  interface: "saisi dans l'interface (chiffré en base)",
  generated: 'généré automatiquement (broker intégré)',
};

const modes: { value: MqttMode; label: string; icon: LucideIcon; description: string }[] = [
  { value: 'external', label: 'Externe', icon: Server, description: 'Broker existant du réseau local (Home Assistant, Mosquitto…).' },
  { value: 'internal', label: 'Interne', icon: Box, description: 'Broker intégré au tableau de bord : les modules s’y connectent directement.' },
  { value: 'mixed', label: 'Mixte', icon: ArrowLeftRight, description: 'Broker intégré relié au broker existant : les topics des deux sont échangés dans les deux sens.' },
];

const bridgeStatus = (connected: boolean | null) =>
  connected === null ? mqttStatus('connecting') : mqttStatus(connected ? 'connected' : 'disconnected');

export function MqttSettings() {
  const qc = useQueryClient();
  const { push } = useToast();
  const section = useSection('mqtt');
  const status = useQuery({ queryKey: keys.mqttStatus, queryFn: api.mqttStatus, refetchInterval: 10_000 });
  const [password, setPassword] = useState('');
  const [filtersText, setFiltersText] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<{ ok: boolean; message: string } | null>(null);
  const savePassword = useMutation({
    mutationFn: () => api.setMqttPassword(password),
    onSuccess: () => {
      setPassword('');
      push({ title: 'Mot de passe MQTT enregistré', message: 'Reconnexion au broker en cours.', tone: 'success' });
      void qc.invalidateQueries({ queryKey: keys.settings });
    },
  });
  const clearPassword = useMutation({
    mutationFn: api.clearMqttPassword,
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.settings }),
  });
  const test = useMutation({
    mutationFn: () =>
      api.testMqtt({
        host: section.draft?.host,
        port: section.draft?.port,
        username: section.draft?.username ?? '',
        password: password || undefined,
      }),
    onSuccess: setTestResult,
    onError: (e) => setTestResult({ ok: false, message: errorMessage(e) }),
  });
  const d = section.draft;
  const s = status.data;
  const savedMode = section.query.data?.mqtt?.mode ?? 'external';

  return (
    <div className="flex flex-col gap-4">
      <Card>
        <CardHeader title="État de la connexion" icon={<PlugZap className="size-4" aria-hidden />} actions={<Link to="/mqtt" className="text-sm text-accent hover:underline">Explorateur MQTT →</Link>} />
        <CardBody className="grid grid-cols-1 gap-2 text-sm sm:grid-cols-2">
          {s && (
            <>
              <p className="flex items-center gap-2">
                <StatusBadge def={mqttStatus(s.state)} /> {s.broker}
              </p>
              <p className="text-ink-2">Messages reçus : {s.messages_received} · abandonnés : {s.messages_dropped}</p>
              {savedMode === 'mixed' && (
                <p className="flex items-center gap-2 sm:col-span-2">
                  Pont vers le broker externe : <StatusBadge def={bridgeStatus(s.state === 'connected' ? s.bridge_connected : null)} />
                </p>
              )}
              {s.detail && <p className="text-ink sm:col-span-2">{s.detail}</p>}
              {s.last_error && (
                <p className="text-critical sm:col-span-2">
                  Dernière erreur (<TimeAgo iso={s.last_error_at} />) : {s.last_error}
                </p>
              )}
              {s.next_retry_at && (
                <p className="text-ink-2">
                  Nouvelle tentative <TimeAgo iso={s.next_retry_at} /> (essai n° {s.reconnect_attempts})
                </p>
              )}
              <p className="text-ink-2 sm:col-span-2">Abonnements : {s.subscriptions.length ? s.subscriptions.join(', ') : 'aucun'}</p>
            </>
          )}
        </CardBody>
      </Card>

      <SectionCard
        title="Broker MQTT"
        description="Broker auquel le tableau de bord se connecte en client : le broker existant du réseau local, le broker intégré, ou les deux reliés."
        loading={section.query.isLoading}
        dirty={section.dirty}
        saving={section.saving}
        error={section.rawError}
        onSave={section.save}
        onReset={() => {
          section.reset();
          setFiltersText(null);
        }}
      >
        {d && (
          <>
            <div role="radiogroup" aria-label="Broker utilisé" className="grid grid-cols-1 gap-2 sm:grid-cols-3">
              {modes.map(({ value, label, icon: Icon, description }) => {
                const active = d.mode === value;
                return (
                  <button
                    key={value}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    onClick={() => section.update({ mode: value })}
                    className={cn(
                      'flex flex-col gap-1 rounded-xl border px-3 py-3 text-left text-sm transition-colors',
                      active ? 'border-accent bg-accent-soft text-accent-ink' : 'border-line bg-surface text-ink-2 hover:bg-surface-2 hover:text-ink',
                    )}
                  >
                    <span className="flex items-center gap-2 font-medium">
                      <Icon className="size-4" aria-hidden /> {label}
                    </span>
                    <span className="text-xs">{description}</span>
                  </button>
                );
              })}
            </div>
            {d.mode !== 'external' && section.meta?.mqtt_broker && !section.meta.mqtt_broker.available && (
              <p className="text-sm text-critical">Broker intégré indisponible : il nécessite le déploiement Docker (service « mosquitto »).</p>
            )}
            <Switch checked={d.enabled} onCheckedChange={(enabled) => section.update({ enabled })} label="Connexion MQTT activée" />
            {d.mode !== 'internal' && (
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <p className="text-sm font-medium text-ink sm:col-span-3">{d.mode === 'mixed' ? 'Broker existant, relié par le pont' : 'Broker existant'}</p>
                <Field label="Hôte" error={section.fieldError('host')} className="sm:col-span-2">
                  {(p) => <Input {...p} value={d.host} onChange={(e) => section.update({ host: e.target.value.trim() })} placeholder="192.168.1.171" />}
                </Field>
                <Field label="Port" error={section.fieldError('port')}>
                  {(p) => <Input {...p} type="number" min={1} max={65535} value={d.port} onChange={(e) => section.update({ port: Number(e.target.value) })} />}
                </Field>
                <Field label="Utilisateur" error={section.fieldError('username')}>
                  {(p) => <Input {...p} value={d.username ?? ''} onChange={(e) => section.update({ username: e.target.value || null })} autoComplete="off" />}
                </Field>
              </div>
            )}
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <Field label="Identifiant client" error={section.fieldError('client_id')}>
                {(p) => <Input {...p} value={d.client_id} onChange={(e) => section.update({ client_id: e.target.value })} />}
              </Field>
              <Field label="Keep-alive (s)" error={section.fieldError('keep_alive_seconds')}>
                {(p) => <Input {...p} type="number" value={d.keep_alive_seconds} onChange={(e) => section.update({ keep_alive_seconds: Number(e.target.value) })} />}
              </Field>
              <Field label="Reconnexion : délai initial (s)" error={section.fieldError('reconnect_min_seconds')}>
                {(p) => <Input {...p} type="number" value={d.reconnect_min_seconds} onChange={(e) => section.update({ reconnect_min_seconds: Number(e.target.value) })} />}
              </Field>
              <Field label="Reconnexion : délai maximal (s)" error={section.fieldError('reconnect_max_seconds')}>
                {(p) => <Input {...p} type="number" value={d.reconnect_max_seconds} onChange={(e) => section.update({ reconnect_max_seconds: Number(e.target.value) })} />}
              </Field>
            </div>
            <Field label="Filtres de découverte (explorateur)" hint="Un filtre par ligne, ex. ShellyHTG3/# — les messages sont visibles dans l'explorateur MQTT sans être interprétés, même quand il n'écoute pas tous les topics." error={section.fieldError('discovery_filters')}>
              {(p) => (
                <textarea
                  {...p}
                  className="min-h-20 w-full rounded-lg border border-line bg-surface px-3 py-2 font-mono text-xs text-ink"
                  value={filtersText ?? d.discovery_filters.join('\n')}
                  onChange={(e) => {
                    setFiltersText(e.target.value);
                    section.update({ discovery_filters: e.target.value.split('\n').map((x) => x.trim()).filter(Boolean) });
                  }}
                />
              )}
            </Field>
            <Switch
              checked={d.auto_discovery}
              onCheckedChange={(auto_discovery) => section.update({ auto_discovery })}
              label="Découverte automatique des capteurs"
              description="Écoute en permanence les annonces Home Assistant (Zigbee2MQTT, Tasmota, ESPHome…) et les capteurs Shelly Gen1 ; propositions dans Pièces et équipements. Rien n'est ajouté sans votre accord."
            />
            {d.auto_discovery && (
              <Field label="Préfixe des annonces Home Assistant" hint="« homeassistant » par défaut (discovery_prefix de Home Assistant)." error={section.fieldError('ha_discovery_prefix')}>
                {(p) => <Input {...p} value={d.ha_discovery_prefix} onChange={(e) => section.update({ ha_discovery_prefix: e.target.value.trim() })} autoComplete="off" />}
              </Field>
            )}
            <Switch
              checked={d.log_measurement_events}
              onCheckedChange={(log_measurement_events) => section.update({ log_measurement_events })}
              label="Journaliser chaque mesure reçue"
              description="Désactivé par défaut : l'historique des mesures fait foi."
            />
          </>
        )}
      </SectionCard>

      {d && d.mode !== 'external' && <IntegratedBroker meta={section.meta?.mqtt_broker} saved={savedMode === d.mode} />}

      {d && d.mode !== 'internal' && (
        <Card>
          <CardHeader title={d.mode === 'mixed' ? 'Mot de passe du broker existant' : 'Mot de passe MQTT'} icon={<KeyRound className="size-4" aria-hidden />} description={`Source actuelle : ${passwordSourceLabels[section.meta?.mqtt_password_source ?? 'none']}. Le mot de passe n'est jamais renvoyé au navigateur.`} />
          <CardBody className="flex flex-col gap-3">
            <Field label="Nouveau mot de passe" hint="Prioritaire sur MQTT_PASSWORD ; supprimez-le pour revenir à la variable d'environnement.">
              {(p) => <Input {...p} type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" />}
            </Field>
            <FormError message={savePassword.error ? errorMessage(savePassword.error) : null} />
            <div className="flex flex-wrap gap-2">
              <Button variant="primary" disabled={!password} loading={savePassword.isPending} onClick={() => savePassword.mutate()}>
                Enregistrer le mot de passe
              </Button>
              <Button onClick={() => test.mutate()} loading={test.isPending}>
                <Stethoscope className="size-4" aria-hidden /> Tester la connexion
              </Button>
              {section.meta?.mqtt_password_source === 'interface' && (
                <Button variant="ghost" onClick={() => clearPassword.mutate()} loading={clearPassword.isPending}>
                  Revenir à MQTT_PASSWORD
                </Button>
              )}
            </div>
            {testResult && (
              <p role="status" className={testResult.ok ? 'text-sm text-good' : 'text-sm text-critical'}>
                {testResult.ok ? '✓ ' : '✗ '}
                {testResult.message}
              </p>
            )}
            <p className="text-xs text-muted">
              Le test vise le broker existant avec les valeurs du formulaire (même non enregistrées) et n'est possible que vers les réseaux autorisés.
              {d.mode === 'mixed' && ' Le pont du broker intégré utilise les mêmes identifiants.'}
            </p>
          </CardBody>
        </Card>
      )}
    </div>
  );
}
