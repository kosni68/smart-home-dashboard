import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Copy, MonitorSmartphone, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { ErrorState } from '@/components/states';
import { TimeAgo } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Field, Input } from '@/components/ui/form';
import { describeDevice } from '@/features/notifications/webPush';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import type { DisplayDeviceSummary } from '@/types/api';
import { copyDevicePrefs, deviceId, deviceName, renameDevice, useDevicePrefsStatus } from './devicePrefs';

/** Personnalisation enregistrée de cet appareil et des autres : nom, copie d'un appareil à l'autre. */
export function DevicePersonalizationCard() {
  const qc = useQueryClient();
  const { push } = useToast();
  const { isAdmin } = useAuth();
  const status = useDevicePrefsStatus();
  const devices = useQuery({ queryKey: keys.displayDevices, queryFn: api.displayDevices });
  const [name, setName] = useState(deviceName);
  const [copying, setCopying] = useState<DisplayDeviceSummary | null>(null);
  const [deleting, setDeleting] = useState<DisplayDeviceSummary | null>(null);
  const thisId = deviceId();
  const refresh = () => void qc.invalidateQueries({ queryKey: keys.displayDevices });

  const rename = useMutation({
    mutationFn: () => renameDevice(name),
    onSuccess: () => {
      push({ title: 'Appareil renommé', tone: 'success' });
      refresh();
    },
  });
  const copy = useMutation({
    mutationFn: (source: DisplayDeviceSummary) => copyDevicePrefs(source.id),
    onSuccess: (_, source) => {
      push({ title: 'Personnalisation copiée', message: `Celle de « ${source.name} » s'applique désormais à cet appareil.`, tone: 'success' });
      setCopying(null);
      refresh();
    },
    onError: (e) => push({ title: 'Copie impossible', message: errorMessage(e), tone: 'error' }),
  });
  const remove = useMutation({
    mutationFn: (device: DisplayDeviceSummary) => api.deleteDisplayDevice(device.id),
    onSuccess: () => {
      setDeleting(null);
      refresh();
    },
    onError: (e) => push({ title: 'Suppression refusée', message: errorMessage(e), tone: 'error' }),
  });
  const renameError = rename.error instanceof ApiError ? rename.error : null;

  return (
    <Card>
      <CardHeader
        title="Personnalisation des appareils"
        icon={<MonitorSmartphone className="size-5" aria-hidden />}
        description="Thème, dispositions de la vue d'ensemble et du kiosque, colonnes des caméras et forme des courbes sont propres à chaque appareil et enregistrés sur le serveur : ils reviennent sur l'appareil et se copient d'un appareil à l'autre."
      />
      <CardBody className="flex flex-col gap-4">
        <form
          className="flex flex-col gap-2 sm:flex-row sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            rename.mutate();
          }}
        >
          <Field label="Nom de cet appareil" error={renameError?.fieldMessage('name') ?? (rename.error && !renameError ? errorMessage(rename.error) : undefined)} className="sm:max-w-sm sm:flex-1">
            {(p) => <Input {...p} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />}
          </Field>
          <Button type="submit" className="self-start sm:self-auto" loading={rename.isPending} disabled={!name.trim()}>
            Renommer
          </Button>
        </form>
        <SaveStatus status={status} />

        {devices.isError ? (
          <ErrorState title="Appareils indisponibles" error={devices.error} onRetry={() => void devices.refetch()} />
        ) : (
          devices.data &&
          devices.data.length > 0 && (
            <div className="flex flex-col gap-2">
              <h3 className="text-sm font-medium text-ink">Appareils enregistrés</h3>
              <ul className="flex flex-col divide-y divide-line rounded-xl border border-line">
                {devices.data.map((d) => {
                  const here = d.id === thisId;
                  return (
                    <li key={d.id} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
                      <div className="min-w-0 text-sm">
                        <p className="flex flex-wrap items-center gap-2 text-ink">
                          {d.name}
                          {here && <Badge tone="accent">Cet appareil</Badge>}
                        </p>
                        <p className="text-xs text-muted">
                          {describeDevice(d.user_agent)} · utilisé <TimeAgo iso={d.last_seen_at} /> · modifié <TimeAgo iso={d.updated_at} />
                        </p>
                      </div>
                      {!here && (
                        <div className="flex items-center gap-1">
                          <Button size="sm" variant="ghost" onClick={() => setCopying(d)}>
                            <Copy className="size-4" aria-hidden /> Copier sur cet appareil
                          </Button>
                          {isAdmin && (
                            <Button size="sm" variant="ghost" onClick={() => setDeleting(d)} aria-label={`Supprimer ${d.name}`}>
                              <Trash2 className="size-4" aria-hidden />
                            </Button>
                          )}
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            </div>
          )
        )}
      </CardBody>
      <ConfirmDialog
        open={copying !== null}
        onOpenChange={(o) => !o && setCopying(null)}
        title={`Copier la personnalisation de « ${copying?.name} » ?`}
        description="Le thème, les dispositions et les préférences de cet appareil seront remplacés par ceux de l'autre appareil, qui n'est pas modifié."
        confirmLabel="Copier"
        danger={false}
        loading={copy.isPending}
        onConfirm={() => copying && copy.mutate(copying)}
      />
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={`Supprimer « ${deleting?.name} » ?`}
        description="Sa personnalisation enregistrée est effacée. S'il sert encore, l'appareil sera de nouveau enregistré à sa prochaine utilisation, avec la personnalisation gardée dans son navigateur."
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting)}
      />
    </Card>
  );
}

function SaveStatus({ status }: { status: ReturnType<typeof useDevicePrefsStatus> }) {
  if (status.error) {
    return <p className="text-xs text-critical">Échec de l'enregistrement sur le serveur : {errorMessage(status.error)}</p>;
  }
  if (status.dirty) {
    return <p className="text-xs text-muted">{status.canSave ? 'Enregistrement des dernières modifications…' : 'Modifications gardées dans ce navigateur, enregistrées à la prochaine connexion.'}</p>;
  }
  return (
    <p className="text-xs text-muted">
      {status.revision ? (
        <>
          Personnalisation de cet appareil enregistrée <TimeAgo iso={status.revision} />.
        </>
      ) : (
        'Personnalisation de cet appareil pas encore enregistrée.'
      )}
    </p>
  );
}
