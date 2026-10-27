import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { BellRing, Download, Send, Smartphone, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { Switch } from '@/components/ui/switch';
import { useInstallPrompt } from '@/hooks/useInstallPrompt';
import { isIos, isStandalone } from '@/lib/pwa';
import type { WebPushSubscription } from '@/types/api';
import { currentSubscription, describeDevice, subscribeThisDevice, unsubscribeThisDevice, webPushSupport } from './webPush';

const supportMessages = {
  insecure: "Les navigateurs n'autorisent les notifications qu'en HTTPS : ouvrez le tableau de bord par son adresse https://… (service HTTPS, profil Compose « https »).",
  'ios-install': "Sur iPhone et iPad, les notifications sont réservées à l'application installée : bouton Partager › « Sur l'écran d'accueil », puis ouvrez-la depuis son icône.",
  unsupported: 'Ce navigateur ne prend pas en charge les notifications Web Push.',
} as const;

/** Application installable et notifications Web Push de ce navigateur. */
export function ThisDeviceCard() {
  return (
    <Card>
      <CardHeader title="Cet appareil" icon={<Smartphone className="size-5" aria-hidden />} description="Application installable et notifications, propres à ce navigateur." />
      <CardBody className="flex flex-col gap-4">
        <InstallSection />
        <WebPushSection />
      </CardBody>
    </Card>
  );
}

function InstallSection() {
  const { canInstall, install } = useInstallPrompt();
  if (isStandalone()) {
    return (
      <p className="flex items-center gap-2 text-sm text-ink-2">
        <Badge tone="good">Installée</Badge> Le tableau de bord est ouvert comme une application.
      </p>
    );
  }
  if (canInstall) {
    return (
      <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
        <Button variant="primary" onClick={() => void install()}>
          <Download className="size-4" aria-hidden /> Installer l'application
        </Button>
        <span className="text-xs text-muted">Icône sur l'écran d'accueil, ouverture en plein écran.</span>
      </div>
    );
  }
  return (
    <p className="text-sm text-ink-2">
      {!window.isSecureContext
        ? "Installation possible uniquement en HTTPS."
        : isIos()
          ? "Pour installer l'application : bouton Partager › « Sur l'écran d'accueil »."
          : "Pour installer l'application : menu du navigateur › « Installer l'application » ou « Ajouter à l'écran d'accueil »."}
    </p>
  );
}

function WebPushSection() {
  const qc = useQueryClient();
  const support = webPushSupport();
  const info = useQuery({ queryKey: keys.webPush, queryFn: api.webPush });
  const [localEndpoint, setLocalEndpoint] = useState<string | null>(null);
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);

  useEffect(() => {
    let cancelled = false;
    currentSubscription()
      .then((s) => !cancelled && setLocalEndpoint(s?.endpoint ?? null))
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  const subscriptions = info.data?.subscriptions ?? [];
  const subscribedHere = localEndpoint !== null && subscriptions.some((s) => s.endpoint === localEndpoint);
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.webPush });
  const onError = (e: unknown) => setResult({ ok: false, message: errorMessage(e) });

  const enable = useMutation({
    mutationFn: async () => {
      const subscription = await subscribeThisDevice(info.data!.public_key);
      await api.subscribeWebPush(subscription);
      return subscription.endpoint ?? null;
    },
    onSuccess: (endpoint) => {
      setLocalEndpoint(endpoint);
      setResult(null);
      refresh();
    },
    onError,
  });
  const remove = useMutation({
    mutationFn: async (row: WebPushSubscription) => {
      if (row.endpoint === localEndpoint) await unsubscribeThisDevice();
      await api.deleteWebPushSubscription(row.id);
      return row.endpoint;
    },
    onSuccess: (endpoint) => {
      if (endpoint === localEndpoint) setLocalEndpoint(null);
      refresh();
    },
    onError,
  });
  const test = useMutation({ mutationFn: api.testWebPush, onSuccess: setResult, onError });
  const here = subscriptions.find((s) => s.endpoint === localEndpoint);

  return (
    <div className="flex flex-col gap-3 border-t border-line pt-4">
      {support === 'supported' ? (
        <Switch
          checked={subscribedHere}
          disabled={!info.data || enable.isPending || remove.isPending}
          onCheckedChange={(on) => (on ? enable.mutate() : here && remove.mutate(here))}
          label="Recevoir les alertes sur cet appareil"
          description="Notifications Web Push, même quand le tableau de bord est fermé. Le contenu est chiffré de bout en bout : le service du navigateur qui les relaie ne peut pas le lire."
        />
      ) : (
        <p className="rounded-lg bg-warning-soft p-3 text-sm text-ink">
          {supportMessages[support]}
          {support === 'insecure' && (
            <>
              {' '}
              Installez d'abord sur cet appareil le{' '}
              <a href="/ca.crt" download className="font-medium text-accent underline">
                certificat de l'autorité locale
              </a>
              , puis approuvez-le dans les réglages du téléphone ou de l'ordinateur.
            </>
          )}
        </p>
      )}
      {support === 'supported' && Notification.permission === 'denied' && (
        <p className="text-sm text-critical">Notifications bloquées pour ce site : autorisez-les dans les réglages du navigateur.</p>
      )}
      {info.data && !info.data.enabled && (
        <p className="text-sm text-ink-2">Notifications Web Push désactivées par un administrateur (Configuration › Notifications) : aucune alerte n'est envoyée.</p>
      )}

      {subscriptions.length > 0 && (
        <div className="flex flex-col gap-2">
          <h3 className="text-sm font-medium text-ink">Mes appareils abonnés</h3>
          <ul className="flex flex-col divide-y divide-line rounded-xl border border-line">
            {subscriptions.map((s) => (
              <li key={s.id} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
                <div className="min-w-0 text-sm">
                  <p className="flex items-center gap-2 text-ink">
                    {describeDevice(s.user_agent)}
                    {s.endpoint === localEndpoint && <Badge tone="accent">Cet appareil</Badge>}
                  </p>
                  <p className={s.last_error ? 'text-xs text-critical' : 'text-xs text-muted'}>
                    {s.last_error ? (
                      <>
                        Échec <TimeAgo iso={s.last_error_at} /> : {s.last_error}
                      </>
                    ) : s.last_success_at ? (
                      <>
                        Dernière notification <TimeAgo iso={s.last_success_at} />
                      </>
                    ) : (
                      <>
                        Abonné <TimeAgo iso={s.created_at} />
                      </>
                    )}
                  </p>
                </div>
                <Button size="sm" variant="ghost" onClick={() => remove.mutate(s)} loading={remove.isPending && remove.variables?.id === s.id} aria-label={`Supprimer ${describeDevice(s.user_agent)}`}>
                  <Trash2 className="size-4" aria-hidden />
                </Button>
              </li>
            ))}
          </ul>
          <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
            <Button onClick={() => test.mutate()} loading={test.isPending}>
              <Send className="size-4" aria-hidden /> Envoyer une notification de test
            </Button>
            <span className="flex items-center gap-1 text-xs text-muted">
              <BellRing className="size-3.5" aria-hidden /> À tous mes appareils abonnés.
            </span>
          </div>
        </div>
      )}
      {result && (
        <p role="status" className={result.ok ? 'rounded-lg bg-good-soft p-2 text-sm text-ink' : 'rounded-lg bg-critical-soft p-2 text-sm text-ink'}>
          {result.message}
        </p>
      )}
    </div>
  );
}
