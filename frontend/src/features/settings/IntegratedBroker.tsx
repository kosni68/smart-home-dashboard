import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Box, Stethoscope, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { TimeAgo } from '@/components/status';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Field, FormError, Input } from '@/components/ui/form';
import { useToast } from '@/hooks/useToast';
import { brokerHostForModules } from '@/lib/mqtt';
import type { SettingsResponse } from '@/types/api';

/**
 * Broker intégré (modes « Interne » et « Mixte ») : adresse à saisir dans les
 * modules, leurs comptes et test de connexion du tableau de bord.
 */
export function IntegratedBroker({ meta, saved }: { meta: SettingsResponse['meta']['mqtt_broker']; saved: boolean }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const accounts = useQuery({ queryKey: keys.brokerAccounts, queryFn: api.brokerAccounts });
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [deleting, setDeleting] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<{ ok: boolean; message: string } | null>(null);
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.brokerAccounts });
  const save = useMutation({
    mutationFn: () => api.putBrokerAccount(username.trim(), password),
    onSuccess: () => {
      push({ title: `Compte « ${username.trim()} » enregistré`, message: 'Utilisable par les modules dans quelques secondes.', tone: 'success' });
      setUsername('');
      setPassword('');
      refresh();
    },
  });
  const remove = useMutation({
    mutationFn: api.deleteBrokerAccount,
    onSuccess: () => {
      setDeleting(null);
      refresh();
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
  });
  const test = useMutation({
    mutationFn: () => api.testMqtt({ internal: true }),
    onSuccess: setTestResult,
    onError: (e) => setTestResult({ ok: false, message: errorMessage(e) }),
  });
  const port = meta?.public_port ?? 1883;
  const host = brokerHostForModules(meta?.public_host, window.location.hostname);
  const existing = accounts.data?.some((a) => a.username === username.trim());

  return (
    <Card>
      <CardHeader
        title="Broker intégré"
        icon={<Box className="size-4" aria-hidden />}
        description={
          host
            ? `Dans les modules (Shelly, Tasmota, Zigbee2MQTT…), saisissez le broker ${host}:${port} et l'un des comptes ci-dessous.`
            : `Dans les modules (Shelly, Tasmota, Zigbee2MQTT…), saisissez comme broker l'adresse IP de cette machine sur le réseau local, port ${port}, et l'un des comptes ci-dessous.`
        }
      />
      <CardBody className="flex flex-col gap-3 text-sm">
        {meta && !meta.available && (
          <p className="text-critical">Indisponible : le broker intégré nécessite le déploiement Docker (service « mosquitto »).</p>
        )}
        {!host && (
          <p className="text-warning">
            Adresse de cette machine inconnue : « localhost » ne désigne pas ce serveur pour les modules. Indiquez son IP sur le réseau local dans{' '}
            <code className="font-mono">WEBRTC_PUBLIC_HOST</code> ou <code className="font-mono">MQTT_BROKER_PUBLIC_HOST</code> du fichier .env (ex. : 192.168.1.20),
            puis relancez le backend (<code className="font-mono">docker compose up -d backend</code>), ou ouvrez le tableau de bord par cette IP.
          </p>
        )}
        {!saved && <p className="text-warning">Enregistrez le mode ci-dessus pour démarrer le broker intégré.</p>}

        <div>
          <h3 className="mb-1 font-medium text-ink">Comptes des modules</h3>
          {accounts.data?.length ? (
            <ul className="divide-y divide-line rounded-lg border border-line">
              {accounts.data.map((a) => (
                <li key={a.username} className="flex items-center justify-between gap-2 px-3 py-2">
                  <span>
                    <span className="font-mono text-ink">{a.username}</span>{' '}
                    <span className="text-xs text-muted">
                      · mot de passe modifié <TimeAgo iso={a.updated_at} />
                    </span>
                  </span>
                  <Button size="sm" variant="ghost" onClick={() => setDeleting(a.username)} aria-label={`Supprimer le compte ${a.username}`}>
                    <Trash2 className="size-4" aria-hidden />
                  </Button>
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-ink-2">{accounts.isLoading ? 'Chargement…' : 'Aucun compte : ajoutez-en un pour chaque module ou groupe de modules.'}</p>
          )}
        </div>

        <form
          className="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_1fr_auto] sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <Field label="Nom d'utilisateur" hint="Lettres, chiffres, point, - et _.">
            {(p) => <Input {...p} value={username} onChange={(e) => setUsername(e.target.value)} autoComplete="off" />}
          </Field>
          <Field label="Mot de passe" hint={existing ? 'Remplace le mot de passe de ce compte.' : '8 caractères au moins.'}>
            {(p) => <Input {...p} type="password" value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" />}
          </Field>
          <Button type="submit" variant="primary" disabled={!username.trim() || !password} loading={save.isPending}>
            {existing ? 'Changer le mot de passe' : 'Ajouter le compte'}
          </Button>
        </form>
        <FormError message={save.error ? errorMessage(save.error) : null} />
        <p className="text-xs text-muted">Seule l'empreinte des mots de passe est conservée : notez-les avant de les saisir dans les modules.</p>

        <div className="flex flex-wrap items-center gap-2">
          <Button onClick={() => test.mutate()} loading={test.isPending} disabled={!saved}>
            <Stethoscope className="size-4" aria-hidden /> Tester la connexion du tableau de bord
          </Button>
          {testResult && (
            <p role="status" className={testResult.ok ? 'text-good' : 'text-critical'}>
              {testResult.ok ? '✓ ' : '✗ '}
              {testResult.message}
            </p>
          )}
        </div>
      </CardBody>

      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={`Supprimer le compte « ${deleting ?? ''} » ?`}
        description="Les modules qui l'utilisent ne pourront plus se connecter au broker intégré."
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting)}
      />
    </Card>
  );
}
