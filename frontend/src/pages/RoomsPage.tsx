import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { AirVent, Blinds, Cable, Fence, Gauge, Home, Pencil, Plug, Plus, Thermometer, Trash2, Video, Warehouse, Zap } from 'lucide-react';
import { useState } from 'react';
import { ApiError, errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { AdminNotice, AdminOnly } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { EmptyState, ErrorState, LoadingState } from '@/components/states';
import { StatusBadge, TimeAgo, sensorHealthStatus } from '@/components/status';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardBody, CardHeader } from '@/components/ui/card';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, FormError, Input, Select } from '@/components/ui/form';
import { Switch } from '@/components/ui/switch';
import { ClimateConfigForm } from '@/features/climate/ClimateConfigForm';
import { emptyClimateConfig, normalizeClimateConfig } from '@/features/climate/climate';
import { BindingEditor, bindingToInput, defaultBinding, validateBinding } from '@/features/devices/BindingEditor';
import { DiscoveryCard } from '@/features/devices/DiscoveryCard';
import { GateConfigForm, emptyGateConfig, normalizeGateConfig } from '@/features/devices/GateConfigForm';
import { ShutterConfigForm, emptyShutterConfig, normalizeShutterConfig } from '@/features/devices/ShutterConfigForm';
import { SwitchConfigForm, emptySwitchConfig, normalizeSwitchConfig } from '@/features/devices/SwitchConfigForm';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import type { Binding, BindingInput, ClimateConfig, Device, DeviceKind, GateConfig, Room, SensorView, ShutterCapabilities, ShutterConfig, SwitchConfig } from '@/types/api';

const kindMeta: Record<DeviceKind, { label: string; icon: typeof Thermometer }> = {
  sensor: { label: 'Capteur', icon: Thermometer },
  shutter: { label: 'Volet roulant', icon: Blinds },
  switch: { label: 'Prise / interrupteur', icon: Plug },
  garage_door: { label: 'Porte de garage', icon: Warehouse },
  gate: { label: 'Portail', icon: Fence },
  climate: { label: 'Climatiseur (Faikin)', icon: AirVent },
  energy_meter: { label: 'Compteur / onduleur', icon: Zap },
  other: { label: 'Autre', icon: Gauge },
};

export function RoomsPage() {
  const qc = useQueryClient();
  const { isAdmin } = useAuth();
  const rooms = useQuery({ queryKey: keys.rooms, queryFn: api.rooms });
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors });
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras });
  const bindings = useQuery({ queryKey: keys.bindings, queryFn: api.bindings, enabled: isAdmin });
  const [roomDialog, setRoomDialog] = useState<Room | 'new' | null>(null);
  const [deviceDialog, setDeviceDialog] = useState<{ device: Device | null; roomId: string | null } | null>(null);
  const [bindingsFor, setBindingsFor] = useState<Device | null>(null);
  const [deleting, setDeleting] = useState<{ type: 'room'; item: Room } | { type: 'device'; item: Device } | null>(null);
  const { push } = useToast();

  const remove = useMutation({
    mutationFn: async () => {
      if (!deleting) return;
      if (deleting.type === 'room') await api.deleteRoom(deleting.item.id);
      else await api.deleteDevice(deleting.item.id);
    },
    onSuccess: () => {
      push({ title: deleting?.type === 'room' ? 'Pièce supprimée' : 'Équipement supprimé', tone: 'success' });
      setDeleting(null);
      void qc.invalidateQueries({ queryKey: keys.rooms });
      void qc.invalidateQueries({ queryKey: keys.devices });
      void qc.invalidateQueries({ queryKey: keys.sensors });
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
  });

  const loading = rooms.isLoading || devices.isLoading;
  const error = rooms.error ?? devices.error;
  const groups: { room: Room | null; devices: Device[] }[] = [
    ...(rooms.data ?? []).map((room) => ({ room, devices: (devices.data ?? []).filter((d) => d.room_id === room.id) })),
    { room: null, devices: (devices.data ?? []).filter((d) => !d.room_id) },
  ].filter((g) => g.room || g.devices.length > 0);

  return (
    <>
      <PageHeader
        title="Pièces et équipements"
        description="Organisation de la maison, capteurs, actionneurs et liaisons MQTT"
        actions={
          <AdminOnly>
            <Button size="sm" onClick={() => setRoomDialog('new')}>
              <Plus className="size-4" aria-hidden /> Pièce
            </Button>
            <Button size="sm" variant="primary" onClick={() => setDeviceDialog({ device: null, roomId: null })}>
              <Plus className="size-4" aria-hidden /> Équipement
            </Button>
          </AdminOnly>
        }
      />
      {!isAdmin && (
        <div className="mb-4">
          <AdminNotice />
        </div>
      )}
      {isAdmin && <DiscoveryCard rooms={rooms.data ?? []} />}
      {loading && <LoadingState />}
      {error && <ErrorState error={error} onRetry={() => void Promise.all([rooms.refetch(), devices.refetch()])} />}
      {!loading && !error && groups.length === 0 && (
        <EmptyState icon={<Home className="size-6" />} title="Aucune pièce" description="Commencez par créer les pièces de la maison." />
      )}

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2 3xl:grid-cols-3 4xl:grid-cols-4">
        {groups.map(({ room, devices: list }) => {
          const roomCameras = (cameras.data ?? []).filter((c) => c.room_id === (room?.id ?? null) && room);
          return (
            <Card key={room?.id ?? 'none'}>
              <CardHeader
                title={room?.name ?? 'Sans pièce'}
                icon={<Home className="size-4" aria-hidden />}
                description={`${list.length} équipement(s)${roomCameras.length ? ` · ${roomCameras.length} caméra(s)` : ''}`}
                actions={
                  room && (
                    <AdminOnly>
                      <Button size="sm" variant="ghost" onClick={() => setDeviceDialog({ device: null, roomId: room.id })} aria-label={`Ajouter un équipement dans ${room.name}`}>
                        <Plus className="size-4" />
                      </Button>
                      <Button size="sm" variant="ghost" onClick={() => setRoomDialog(room)} aria-label={`Renommer ${room.name}`}>
                        <Pencil className="size-4" />
                      </Button>
                      <Button size="sm" variant="ghost" onClick={() => setDeleting({ type: 'room', item: room })} aria-label={`Supprimer ${room.name}`}>
                        <Trash2 className="size-4" />
                      </Button>
                    </AdminOnly>
                  )
                }
              />
              <CardBody className="flex flex-col gap-2">
                {list.length === 0 && roomCameras.length === 0 && <p className="text-sm text-muted">Aucun équipement dans cette pièce.</p>}
                {list.map((device) => (
                  <DeviceRow
                    key={device.id}
                    device={device}
                    sensor={sensors.data?.find((s) => s.device_id === device.id)}
                    bindings={(bindings.data ?? []).filter((b) => b.device_id === device.id)}
                    onEdit={() => setDeviceDialog({ device, roomId: device.room_id })}
                    onBindings={() => setBindingsFor(device)}
                    onDelete={() => setDeleting({ type: 'device', item: device })}
                  />
                ))}
                {roomCameras.map((c) => (
                  <div key={c.id} className="flex items-center gap-2 rounded-lg border border-line px-3 py-2 text-sm">
                    <Video className="size-4 text-ink-2" aria-hidden />
                    <span className="text-ink">{c.name}</span>
                    <Badge className="ml-auto">Caméra</Badge>
                  </div>
                ))}
              </CardBody>
            </Card>
          );
        })}
      </div>

      {roomDialog && <RoomDialog room={roomDialog === 'new' ? null : roomDialog} onClose={() => setRoomDialog(null)} />}
      {deviceDialog && <DeviceDialog device={deviceDialog.device} defaultRoom={deviceDialog.roomId} rooms={rooms.data ?? []} onClose={() => setDeviceDialog(null)} />}
      {bindingsFor && <BindingsDialog device={bindingsFor} bindings={(bindings.data ?? []).filter((b) => b.device_id === bindingsFor.id)} onClose={() => setBindingsFor(null)} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={deleting?.type === 'room' ? `Supprimer la pièce « ${deleting.item.name} » ?` : `Supprimer l'équipement « ${deleting?.item.name} » ?`}
        description={
          deleting?.type === 'room'
            ? 'Les équipements et caméras de cette pièce sont conservés et deviennent « sans pièce ».'
            : "L'historique des mesures et des commandes de cet équipement sera définitivement supprimé. Pour conserver l'historique, désactivez plutôt l'équipement."
        }
        confirmLabel="Supprimer"
        loading={remove.isPending}
        onConfirm={() => remove.mutate()}
      />
    </>
  );
}

function DeviceRow({
  device,
  sensor,
  bindings,
  onEdit,
  onBindings,
  onDelete,
}: {
  device: Device;
  sensor?: SensorView;
  bindings: Binding[];
  onEdit: () => void;
  onBindings: () => void;
  onDelete: () => void;
}) {
  const meta = kindMeta[device.kind];
  const Icon = meta.icon;
  const topics = sensor?.bindings.map((b) => b.filter) ?? bindings.map((b) => (b.include_subtopics ? `${b.topic}/#` : b.topic));
  return (
    <div className="flex flex-col gap-2 rounded-lg border border-line px-3 py-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <Icon className="size-4 text-ink-2" aria-hidden />
        <span className="text-sm font-medium text-ink">{device.name}</span>
        <Badge>{meta.label}</Badge>
        {!device.enabled && <Badge tone="neutral">Désactivé</Badge>}
        {sensor && <StatusBadge def={sensorHealthStatus(sensor.health)} />}
        <AdminOnly>
          <div className="ml-auto flex gap-1">
            {!['shutter', 'garage_door', 'gate', 'climate'].includes(device.kind) && (
              <Button size="sm" variant="ghost" onClick={onBindings} aria-label={`Liaisons MQTT de ${device.name}`}>
                <Cable className="size-4" aria-hidden /> MQTT
              </Button>
            )}
            <Button size="sm" variant="ghost" onClick={onEdit} aria-label={`Modifier ${device.name}`}>
              <Pencil className="size-4" />
            </Button>
            <Button size="sm" variant="ghost" onClick={onDelete} aria-label={`Supprimer ${device.name}`}>
              <Trash2 className="size-4" />
            </Button>
          </div>
        </AdminOnly>
      </div>
      {topics.length > 0 && <p className="font-mono text-xs break-all text-muted">{topics.join(' · ')}</p>}
      {sensor?.last_update && (
        <p className="text-xs text-muted">
          Dernière mesure <TimeAgo iso={sensor.last_update} />
        </p>
      )}
    </div>
  );
}

function RoomDialog({ room, onClose }: { room: Room | null; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(room?.name ?? '');
  const save = useMutation({
    mutationFn: () => (room ? api.updateRoom(room.id, { name, icon: room.icon }) : api.createRoom({ name })),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.rooms });
      void qc.invalidateQueries({ queryKey: keys.sensors });
      onClose();
    },
  });
  const error = save.error instanceof ApiError ? save.error : null;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={room ? 'Renommer la pièce' : 'Nouvelle pièce'}
      footer={
        <>
          <Button onClick={onClose}>Annuler</Button>
          <Button variant="primary" loading={save.isPending} disabled={!name.trim()} onClick={() => save.mutate()}>
            Enregistrer
          </Button>
        </>
      }
    >
      <form onSubmit={(e) => (e.preventDefault(), save.mutate())} className="flex flex-col gap-3">
        <Field label="Nom" error={error?.fieldMessage('name') ?? (name.length > 80 ? '80 caractères maximum' : undefined)}>
          {(p) => <Input {...p} value={name} onChange={(e) => setName(e.target.value)} autoFocus />}
        </Field>
        {error && error.fields.length === 0 && <FormError message={error.message} />}
      </form>
    </Dialog>
  );
}

function DeviceDialog({ device, defaultRoom, rooms, onClose }: { device: Device | null; defaultRoom: string | null; rooms: Room[]; onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(device?.name ?? '');
  const [kind, setKind] = useState<DeviceKind>(device?.kind ?? 'sensor');
  const [roomId, setRoomId] = useState<string | null>(device?.room_id ?? defaultRoom);
  const [enabled, setEnabled] = useState(device?.enabled ?? true);
  const [shutterConfig, setShutterConfig] = useState<ShutterConfig>(device?.kind === 'shutter' ? normalizeShutterConfig(device.config) : emptyShutterConfig);
  const [switchConfig, setSwitchConfig] = useState<SwitchConfig>(device?.kind === 'switch' ? normalizeSwitchConfig(device.config) : emptySwitchConfig);
  const [gateConfig, setGateConfig] = useState<GateConfig>(device?.kind === 'garage_door' || device?.kind === 'gate' ? normalizeGateConfig(device.config) : emptyGateConfig);
  const [climateConfig, setClimateConfig] = useState<ClimateConfig>(device?.kind === 'climate' ? normalizeClimateConfig(device.config) : emptyClimateConfig);
  const isGate = kind === 'garage_door' || kind === 'gate';
  const [caps, setCaps] = useState<ShutterCapabilities>({
    open: false,
    close: false,
    stop: false,
    position: false,
    ...((device?.kind === 'shutter' ? device.capabilities : {}) as Partial<ShutterCapabilities>),
  });
  const save = useMutation({
    mutationFn: () => {
      const body: Partial<Device> = {
        name: name.trim(),
        kind,
        room_id: roomId,
        enabled,
        capabilities: kind === 'shutter' ? { ...caps } : device?.capabilities ?? {},
        config: kind === 'shutter' ? { ...shutterConfig } : kind === 'switch'
              ? { ...switchConfig }
              : isGate
                ? { ...gateConfig }
                : kind === 'climate'
                  ? { ...climateConfig }
                  : (device?.config ?? {}),
      };
      return device ? api.updateDevice(device.id, body) : api.createDevice(body);
    },
    onSuccess: () => {
      for (const k of [keys.devices, keys.sensors, keys.shutters, keys.switches, keys.gates, keys.climates]) void qc.invalidateQueries({ queryKey: k });
      onClose();
    },
  });
  const error = save.error instanceof ApiError ? save.error : null;
  return (
    <Dialog
      open
      wide={kind === 'shutter' || kind === 'switch' || isGate || kind === 'climate'}
      onOpenChange={(o) => !o && onClose()}
      title={device ? `Modifier « ${device.name} »` : 'Nouvel équipement'}
      description={
        kind === 'sensor' && !device
          ? 'Après création, associez un topic MQTT via le bouton « MQTT ».'
          : kind === 'switch'
            ? 'Pour afficher la consommation, ajoutez ensuite une liaison MQTT de puissance (W) via le bouton « MQTT ».'
            : undefined
      }
      footer={
        <>
          <Button onClick={onClose}>Annuler</Button>
          <Button variant="primary" loading={save.isPending} disabled={!name.trim()} onClick={() => save.mutate()}>
            Enregistrer
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-4">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <Field label="Nom" error={error?.fieldMessage('name')}>
            {(p) => <Input {...p} value={name} onChange={(e) => setName(e.target.value)} autoFocus />}
          </Field>
          <Field label="Type" hint={device ? 'Le type ne peut pas être modifié' : undefined} error={error?.fieldMessage('kind')}>
            {(p) => (
              <Select {...p} value={kind} disabled={Boolean(device)} onChange={(e) => setKind(e.target.value as DeviceKind)}>
                {(Object.keys(kindMeta) as DeviceKind[]).map((k) => (
                  <option key={k} value={k}>
                    {kindMeta[k].label}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <Field label="Pièce">
            {(p) => (
              <Select {...p} value={roomId ?? ''} onChange={(e) => setRoomId(e.target.value || null)}>
                <option value="">Sans pièce</option>
                {rooms.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.name}
                  </option>
                ))}
              </Select>
            )}
          </Field>
          <div className="flex items-end pb-2">
            <Switch checked={enabled} onCheckedChange={setEnabled} label="Activé" description="Désactiver conserve l'historique" />
          </div>
        </div>
        {kind === 'shutter' && (
          <ShutterConfigForm
            config={shutterConfig}
            capabilities={caps}
            onChange={(c, k) => {
              setShutterConfig(c);
              setCaps(k);
            }}
          />
        )}
        {kind === 'switch' && <SwitchConfigForm config={switchConfig} onChange={setSwitchConfig} />}
        {isGate && <GateConfigForm kind={kind} config={gateConfig} onChange={setGateConfig} />}
        {kind === 'climate' && <ClimateConfigForm config={climateConfig} onChange={setClimateConfig} />}
        {error && <FormError message={error.fields.length ? error.fields.map((f) => `${f.field} : ${f.message}`).join(' ; ') : error.message} />}
      </div>
    </Dialog>
  );
}

function BindingsDialog({ device, bindings, onClose }: { device: Device; bindings: Binding[]; onClose: () => void }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const [editing, setEditing] = useState<{ id: string | null; value: BindingInput } | null>(bindings.length === 0 ? { id: null, value: defaultBinding() } : null);
  const save = useMutation({
    mutationFn: () => (editing!.id ? api.updateBinding(editing!.id, editing!.value) : api.createBinding(device.id, editing!.value)),
    onSuccess: () => {
      push({ title: 'Liaison MQTT enregistrée', message: 'Les abonnements MQTT ont été mis à jour.', tone: 'success' });
      setEditing(null);
      void qc.invalidateQueries({ queryKey: keys.bindings });
      void qc.invalidateQueries({ queryKey: keys.sensors });
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteBinding(id),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.bindings });
      void qc.invalidateQueries({ queryKey: keys.sensors });
    },
    onError: (e) => push({ title: 'Suppression impossible', message: errorMessage(e), tone: 'error' }),
  });
  const invalid = editing ? Object.keys(validateBinding(editing.value)).length > 0 : true;

  return (
    <Dialog
      open
      wide
      onOpenChange={(o) => !o && onClose()}
      title={`Liaisons MQTT — ${device.name}`}
      description="Chaque liaison associe un topic à cet équipement et décrit l'interprétation des messages."
      footer={
        editing ? (
          <>
            <Button onClick={() => setEditing(null)}>Annuler</Button>
            <Button variant="primary" loading={save.isPending} disabled={invalid} onClick={() => save.mutate()}>
              Enregistrer la liaison
            </Button>
          </>
        ) : (
          <Button onClick={onClose}>Fermer</Button>
        )
      }
    >
      {editing ? (
        <BindingEditor value={editing.value} onChange={(value) => setEditing({ ...editing, value })} serverError={save.error} />
      ) : (
        <div className="flex flex-col gap-2">
          {bindings.map((b) => (
            <div key={b.id} className="flex flex-wrap items-center gap-2 rounded-lg border border-line px-3 py-2">
              <code className="text-sm break-all text-ink">{b.include_subtopics ? `${b.topic}/#` : b.topic}</code>
              <Badge>{b.decoder.format}</Badge>
              {!b.enabled && <Badge>Désactivée</Badge>}
              <div className="ml-auto flex gap-1">
                <Button size="sm" variant="ghost" onClick={() => setEditing({ id: b.id, value: bindingToInput(b) })}>
                  <Pencil className="size-4" aria-hidden /> Modifier
                </Button>
                <Button size="sm" variant="ghost" loading={remove.isPending} onClick={() => remove.mutate(b.id)} aria-label="Supprimer la liaison">
                  <Trash2 className="size-4" />
                </Button>
              </div>
            </div>
          ))}
          <div>
            <Button size="sm" onClick={() => setEditing({ id: null, value: defaultBinding() })}>
              <Plus className="size-4" aria-hidden /> Ajouter une liaison
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
