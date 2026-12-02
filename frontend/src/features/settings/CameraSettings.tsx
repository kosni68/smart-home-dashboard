import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Pencil, Plus, Stethoscope, Trash2 } from 'lucide-react';
import { useState, type CSSProperties } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { StatusBadge, cameraStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, FormError, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { useToast } from '@/hooks/useToast';
import type { CameraInput, CameraTest, CameraView, OnvifProbe, ProbeResult } from '@/types/api';
import { isHttpStreamUrl, validateCamera } from './cameraValidation';
import { SectionCard } from './SectionCard';
import { useSection } from './useSection';

function toInput(c: CameraView | null): CameraInput {
  return {
    name: c?.name ?? '',
    location: c?.location ?? null,
    room_id: c?.room_id ?? null,
    stream_url: c?.stream_url ?? '',
    substream_url: c?.substream_url ?? null,
    enabled: c?.enabled ?? true,
    protocol: c?.protocol ?? 'auto',
    transcode: c?.transcode ?? 'none',
    always_on: c?.always_on ?? false,
    onvif_enabled: c?.onvif_enabled ?? false,
    onvif_port: c?.onvif_port ?? 80,
    motion_detection: c?.motion_detection ?? false,
    motion_sensitivity: c?.motion_sensitivity ?? 50,
    username: null,
    password: null,
    clear_credentials: false,
  };
}

export function CameraForm({ camera, onSaved, onCancel }: { camera: CameraView | null; onSaved: () => void; onCancel: () => void }) {
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const [form, setForm] = useState<CameraInput>(() => toInput(camera));
  const [touched, setTouched] = useState(false);
  const save = useMutation({
    mutationFn: () => (camera ? api.updateCamera(camera.id, form) : api.createCamera(form)),
    onSuccess: onSaved,
  });
  const local = validateCamera(form);
  const server = save.error instanceof ApiError ? save.error : null;
  const err = (f: string) => (touched ? local[f] : undefined) ?? server?.fieldMessage(f);
  const submit = () => {
    setTouched(true);
    if (Object.keys(local).length === 0) save.mutate();
  };

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
      aria-label="Formulaire caméra"
      noValidate
    >
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Nom" error={err('name')}>
          {(p) => <Input {...p} value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />}
        </Field>
        <Field label="Emplacement" error={err('location')}>
          {(p) => <Input {...p} value={form.location ?? ''} onChange={(e) => setForm({ ...form, location: e.target.value || null })} />}
        </Field>
      </div>
      <Field
        label="URL du flux principal (RTSP ou HTTP)"
        hint={
          isHttpStreamUrl(form.stream_url)
            ? 'Flux HTTP (MJPEG, ex. ESP32-CAM) : converti en H.264 par la passerelle. Les identifiants éventuellement inclus sont extraits et chiffrés côté serveur.'
            : 'Les identifiants éventuellement inclus sont extraits et chiffrés côté serveur.'
        }
        error={err('stream_url')}
      >
        {(p) => <Input {...p} value={form.stream_url} onChange={(e) => setForm({ ...form, stream_url: e.target.value })} placeholder="rtsp://192.168.1.196:554/stream1" autoComplete="off" />}
      </Field>
      <Field label="URL du flux secondaire (facultatif)" hint="Flux basse résolution utilisé dans la grille pour réduire la charge." error={err('substream_url')}>
        {(p) => <Input {...p} value={form.substream_url ?? ''} onChange={(e) => setForm({ ...form, substream_url: e.target.value || null })} placeholder="rtsp://192.168.1.196:554/stream2" autoComplete="off" />}
      </Field>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <Field label="Identifiant du flux (facultatif)">
          {(p) => <Input {...p} value={form.username ?? ''} onChange={(e) => setForm({ ...form, username: e.target.value || null })} autoComplete="off" />}
        </Field>
        <Field label="Mot de passe du flux"hint={camera?.has_credentials ? 'Laisser vide pour conserver le mot de passe enregistré' : undefined}>
          {(p) => <Input {...p} type="password" value={form.password ?? ''} onChange={(e) => setForm({ ...form, password: e.target.value || null })} autoComplete="new-password" />}
        </Field>
      </div>
      {camera?.has_credentials && (
        <Switch checked={form.clear_credentials ?? false} onCheckedChange={(v) => setForm({ ...form, clear_credentials: v })} label="Supprimer les identifiants enregistrés" />
      )}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Pièce">
          {(p) => (
            <Select {...p} value={form.room_id ?? ''} onChange={(e) => setForm({ ...form, room_id: e.target.value || null })}>
              <option value="">Aucune</option>
              {rooms.data?.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </Select>
          )}
        </Field>
        <Field label="Mode de diffusion">
          {(p) => (
            <Select {...p} value={form.protocol} onChange={(e) => setForm({ ...form, protocol: e.target.value as CameraInput['protocol'] })}>
              <option value="auto">Automatique (WebRTC puis HLS)</option>
              <option value="webrtc">WebRTC (faible latence)</option>
              <option value="hls">HLS (compatibilité)</option>
            </Select>
          )}
        </Field>
        <Field label="Transcodage" hint="Uniquement si le navigateur ne lit pas le codec d'origine (ex. H.265)">
          {(p) => (
            <Select {...p} value={form.transcode} onChange={(e) => setForm({ ...form, transcode: e.target.value as CameraInput['transcode'] })}>
              <option value="none">Aucun (flux d'origine)</option>
              <option value="h264_720p">H.264 720p</option>
              <option value="h264_1080p">H.264 1080p</option>
            </Select>
          )}
        </Field>
      </div>
      <div className="flex flex-wrap gap-6">
        <Switch checked={form.enabled} onCheckedChange={(v) => setForm({ ...form, enabled: v })} label="Caméra activée" />
        <Switch checked={form.always_on} onCheckedChange={(v) => setForm({ ...form, always_on: v })} label="Flux permanent" description="Sinon, démarré à la demande" />
      </div>
      <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3">
        <legend className="px-1 text-sm font-medium text-ink">Détection</legend>
        <Switch
          checked={form.onvif_enabled}
          onCheckedChange={(v) => setForm({ ...form, onvif_enabled: v, motion_detection: v ? false : form.motion_detection })}
          label="Écouter les événements ONVIF de la caméra"
          description="Mouvement et détection de personne réglés dans l'application de la caméra ; déclenchent les scénarios. Permet aussi de joindre une photo aux notifications. Mêmes identifiants que le flux RTSP."
        />
        {form.onvif_enabled && (
          <Field label="Port ONVIF" hint="Souvent 80, 2020 (Tapo), 8000 (Reolink) ou 8899" error={err('onvif_port')}>
            {(p) => <Input {...p} type="number" min={1} max={65535} value={form.onvif_port} onChange={(e) => setForm({ ...form, onvif_port: Number(e.target.value) })} className="sm:w-40" />}
          </Field>
        )}
        <Switch
          checked={form.motion_detection}
          disabled={form.onvif_enabled}
          onCheckedChange={(v) => setForm({ ...form, motion_detection: v })}
          label="Détecter les mouvements par analyse de l'image"
          description={
            form.onvif_enabled
              ? 'Inutile avec ONVIF : la caméra signale déjà les mouvements.'
              : "Pour les caméras sans ONVIF : le serveur compare les images du flux (le flux secondaire, s'il existe, est moins coûteux à analyser), qui reste alors actif en permanence. Déclenche les scénarios et fournit les photos des notifications."
          }
        />
        {form.motion_detection && (
          <Field
            label={`Sensibilité : ${form.motion_sensitivity}`}
            hint="Élevée : petits mouvements et sujets éloignés. Faible : moins d'alertes dues au feuillage, à la pluie ou aux ombres."
            error={err('motion_sensitivity')}
          >
            {(p) => (
              <input
                {...p}
                type="range"
                min={1}
                max={100}
                value={form.motion_sensitivity}
                className="range sm:w-72"
                style={{ '--fill': `${form.motion_sensitivity}%` } as CSSProperties}
                onChange={(e) => setForm({ ...form, motion_sensitivity: Number(e.target.value) })}
              />
            )}
          </Field>
        )}
      </fieldset>
      {server && server.fields.length === 0 && <FormError message={server.message} />}
      <div className="flex justify-end gap-2">
        <Button onClick={onCancel}>Annuler</Button>
        <Button type="submit" variant="primary" loading={save.isPending}>
          Enregistrer
        </Button>
      </div>
    </form>
  );
}

export function CameraSettings() {
  const qc = useQueryClient();
  const { push } = useToast();
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras });
  const display = useSection('cameras');
  const [editing, setEditing] = useState<CameraView | 'new' | null>(null);
  const [deleting, setDeleting] = useState<CameraView | null>(null);
  const [probe, setProbe] = useState<(CameraTest & { name: string; onvifEnabled: boolean }) | null>(null);
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteCamera(id),
    onSuccess: () => {
      setDeleting(null);
      void qc.invalidateQueries({ queryKey: keys.cameras });
    },
  });
  const test = useMutation({
    mutationFn: (c: CameraView) => api.testCamera(c.id).then((r) => ({ ...r, name: c.name, onvifEnabled: c.onvif_enabled })),
    onSuccess: setProbe,
    onError: (e) => push({ title: 'Test impossible', message: errorMessage(e), tone: 'error' }),
  });

  return (
    <div className="flex flex-col gap-4">
      <Card>
        <CardHeader
          title="Caméras"
          description="Les flux RTSP sont relayés par la passerelle vidéo : ni l'URL ni les identifiants ne sont transmis au navigateur."
          actions={
            <Button size="sm" variant="primary" onClick={() => setEditing('new')}>
              <Plus className="size-4" aria-hidden /> Ajouter
            </Button>
          }
        />
        <CardBody className="flex flex-col gap-2">
          {cameras.data?.length === 0 && <p className="text-sm text-muted">Aucune caméra.</p>}
          {cameras.data?.map((c) => (
            <div key={c.id} className="flex flex-col gap-2 rounded-lg border border-line px-3 py-2.5 sm:flex-row sm:items-center">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-medium text-ink">{c.name}</span>
                  <StatusBadge def={cameraStatus(c.status.state)} />
                  {c.has_credentials && <Badge>Identifiants chiffrés</Badge>}
                  {c.transcode !== 'none' && <Badge tone="accent">Transcodage</Badge>}
                  {c.onvif_enabled && <Badge tone="accent">Détection ONVIF</Badge>}
                  {c.motion_detection && <Badge tone="accent">Analyse d'image</Badge>}
                </div>
                <p className="font-mono text-xs break-all text-muted">{c.stream_url}</p>
              </div>
              <div className="flex gap-1">
                <Button size="sm" variant="ghost" onClick={() => test.mutate(c)} loading={test.isPending && test.variables?.id === c.id}>
                  <Stethoscope className="size-4" aria-hidden /> Tester
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setEditing(c)} aria-label={`Modifier ${c.name}`}>
                  <Pencil className="size-4" />
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setDeleting(c)} aria-label={`Supprimer ${c.name}`}>
                  <Trash2 className="size-4" />
                </Button>
              </div>
            </div>
          ))}
        </CardBody>
      </Card>

      <SectionCard
        title="Affichage des caméras"
        loading={display.query.isLoading}
        dirty={display.dirty}
        saving={display.saving}
        error={display.rawError}
        onSave={display.save}
        onReset={display.reset}
      >
        {display.draft && (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="Disposition par défaut">
              {(p) => (
                <Select {...p} value={display.draft!.layout} onChange={(e) => display.update({ layout: e.target.value as 'auto' })}>
                  <option value="auto">Automatique</option>
                  <option value="1">1 colonne</option>
                  <option value="2">2 colonnes</option>
                  <option value="3">3 colonnes</option>
                  <option value="4">4 colonnes</option>
                </Select>
              )}
            </Field>
            <Field label="Flux affichés simultanément" hint="Limite la charge du serveur et du navigateur" error={display.fieldError('max_simultaneous_streams')}>
              {(p) => (
                <Input {...p} type="number" min={1} max={16} value={display.draft!.max_simultaneous_streams} onChange={(e) => display.update({ max_simultaneous_streams: Number(e.target.value) })} />
              )}
            </Field>
            <fieldset className="flex flex-col gap-3 rounded-xl border border-line p-3 sm:col-span-2">
              <legend className="px-1 text-sm font-medium text-ink">Enregistrement sur événement</legend>
              <Switch
                checked={display.draft.recording_enabled}
                onCheckedChange={(recording_enabled) => display.update({ recording_enabled })}
                disabled={display.meta?.gateway_enabled === false}
                label="Autoriser l'enregistrement vidéo"
                description="Déclenché par un scénario (action « Enregistrer la caméra ») ou par le bouton « Enregistrer ». Sans pré-enregistrement, la caméra n'est sollicitée que pendant l'enregistrement."
              />
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Field label="Durée par défaut (secondes)" hint="Prolongée si un nouvel événement survient pendant l'enregistrement" error={display.fieldError('recording_default_seconds')}>
                  {(p) => (
                    <Input {...p} type="number" min={10} max={1800} value={display.draft!.recording_default_seconds} onChange={(e) => display.update({ recording_default_seconds: Number(e.target.value) })} />
                  )}
                </Field>
                <Field label="Conservation des vidéos et des détections (jours)" hint="Suppression automatique (vidéos, chronologie)" error={display.fieldError('recording_retention_days')}>
                  {(p) => (
                    <Input {...p} type="number" min={1} max={90} value={display.draft!.recording_retention_days} onChange={(e) => display.update({ recording_retention_days: Number(e.target.value) })} />
                  )}
                </Field>
                <Field
                  label="Pré-enregistrement (secondes, 0 = désactivé)"
                  hint="La vidéo commence avant l'événement (60 s au plus). La caméra reste alors connectée en permanence : la passerelle garde les 10 dernières minutes en tampon."
                  error={display.fieldError('pre_record_seconds')}
                >
                  {(p) => (
                    <Input {...p} type="number" min={0} max={60} value={display.draft!.pre_record_seconds} onChange={(e) => display.update({ pre_record_seconds: Number(e.target.value) })} />
                  )}
                </Field>
              </div>
            </fieldset>
            <div className="sm:col-span-2">
              <Switch
                checked={display.draft.detection_snapshots}
                onCheckedChange={(detection_snapshots) => display.update({ detection_snapshots })}
                label="Photo de chaque détection dans la chronologie"
                description="Vignette réduite prise au début de chaque mouvement ou personne détecté (détection ONVIF), au plus une toutes les 20 secondes par caméra."
              />
            </div>
          </div>
        )}
      </SectionCard>

      {editing && (
        <Dialog open wide onOpenChange={(o) => !o && setEditing(null)} title={editing === 'new' ? 'Nouvelle caméra' : `Modifier « ${editing.name} »`}>
          <CameraForm
            camera={editing === 'new' ? null : editing}
            onCancel={() => setEditing(null)}
            onSaved={() => {
              setEditing(null);
              push({ title: 'Caméra enregistrée', message: 'La passerelle vidéo est mise à jour.', tone: 'success' });
              void qc.invalidateQueries({ queryKey: keys.cameras });
            }}
          />
        </Dialog>
      )}
      {probe && (
        <Dialog open onOpenChange={(o) => !o && setProbe(null)} title={`Test — ${probe.name}`}>
          <ProbeView label="Flux principal" result={probe.main} />
          {probe.substream && <ProbeView label="Flux secondaire" result={probe.substream} />}
          <OnvifView result={probe.onvif} enabled={probe.onvifEnabled} />
        </Dialog>
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={`Supprimer la caméra « ${deleting?.name} » ?`}
        description="La caméra et ses identifiants chiffrés seront supprimés ; le flux ne sera plus relayé."
        loading={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting.id)}
      />
    </div>
  );
}

function ProbeView({ label, result }: { label: string; result: ProbeResult }) {
  return (
    <div className="mb-3 rounded-lg border border-line p-3 text-sm">
      <p className="font-medium text-ink">{label}</p>
      <p className="text-ink-2">{result.message}</p>
      <p className="mt-1 text-xs text-muted">
        TCP : {result.tcp_reachable ? 'joignable' : 'injoignable'} · statut : {result.rtsp_status ?? '—'} · codecs : {result.codecs.join(', ') || 'inconnus'}
      </p>
      {result.codecs.includes('H265') && (
        <p className="mt-1 text-xs text-ink-2">Codec H.265 : lisible par Safari et les navigateurs avec décodage matériel ; sinon activez le transcodage H.264.</p>
      )}
    </div>
  );
}

function OnvifView({ result, enabled }: { result: OnvifProbe; enabled: boolean }) {
  const hint = !result.ok
    ? null
    : enabled
      ? 'Scénarios disponibles : Configuration › Scénarios, déclencheur « Événement caméra ».'
      : 'Activez « Écouter les événements de la caméra » pour utiliser ces détections dans les scénarios.';
  return (
    <div className="mb-3 rounded-lg border border-line p-3 text-sm">
      <p className="font-medium text-ink">Détection ONVIF (port {result.port})</p>
      <p className="text-ink-2">{result.message}</p>
      <p className="mt-1 text-xs text-muted">
        Mouvement : {result.detections.includes('motion') ? 'oui' : 'non'} · Personne : {result.detections.includes('person') ? 'oui' : 'non'} · Photo :{' '}
        {result.snapshot_bytes ? `oui (${Math.round(result.snapshot_bytes / 1024)} Ko)` : 'non'}
      </p>
      {hint && <p className="mt-1 text-xs text-ink-2">{hint}</p>}
    </div>
  );
}
