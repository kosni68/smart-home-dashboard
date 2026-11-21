import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Blinds, Gauge, ImagePlus, Power, Thermometer, Video, X, type LucideIcon } from 'lucide-react';
import { useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react';
import { errorMessage } from '@/api/client';
import { api, keys } from '@/api/endpoints';
import { LiveValue } from '@/components/LiveValue';
import { cameraStatus } from '@/components/status';
import { Dialog } from '@/components/ui/dialog';
import { CameraPlayer } from '@/features/cameras/CameraPlayer';
import { GatePanel, gateKindIcons, gateStateLabel } from '@/features/devices/GateControls';
import { ShutterPanel } from '@/features/devices/ShutterControls';
import { useAuth } from '@/hooks/useAuth';
import { useToast } from '@/hooks/useToast';
import { cn } from '@/lib/cn';
import { formatNumber, formatTemperature, kindLabel } from '@/lib/format';
import type { CameraView, ComfortSettings, Device, FloorPlan, GateView, PhysicalState, PlanItem, SensorView, ShutterView, SwitchView } from '@/types/api';

type Unit = 'celsius' | 'fahrenheit';
type Tone = 'neutral' | 'cold' | 'ok' | 'hot' | 'on' | 'alert';

/** Données en direct des éléments placés sur les plans. */
export interface PlanData {
  devices: Device[];
  sensors: SensorView[];
  shutters: ShutterView[];
  switches: SwitchView[];
  gates: GateView[];
  cameras: CameraView[];
  comfort: ComfortSettings | undefined;
  unit: Unit;
  /** Envoi de commandes autorisé (Configuration › Sécurité). */
  commandsEnabled: boolean;
}

export function usePlanData(): PlanData {
  const devices = useQuery({ queryKey: keys.devices, queryFn: api.devices });
  const sensors = useQuery({ queryKey: keys.sensors, queryFn: api.sensors, refetchInterval: 60_000 });
  const shutters = useQuery({ queryKey: keys.shutters, queryFn: api.shutters });
  const switches = useQuery({ queryKey: keys.switches, queryFn: api.switches });
  const gates = useQuery({ queryKey: keys.gates, queryFn: api.gates });
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras, refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  return {
    devices: devices.data ?? [],
    sensors: sensors.data ?? [],
    shutters: shutters.data ?? [],
    switches: switches.data ?? [],
    gates: gates.data ?? [],
    cameras: cameras.data ?? [],
    comfort: settings.data?.comfort,
    unit: settings.data?.general?.temperature_unit ?? 'celsius',
    commandsEnabled: settings.data?.security?.device_commands_enabled ?? false,
  };
}

export interface MarkerInfo {
  name: string;
  value: string;
  detail?: string;
  tone: Tone;
  icon: LucideIcon;
  stale: boolean;
  /** Animation du repère : halo (prise allumée), onde (détection caméra), pulsation (ouvrant en mouvement). */
  effect?: 'glow' | 'ping' | 'moving';
  /** Valeur numérique suivie en direct (la valeur affichée glisse quand elle change). */
  live?: number;
  /** Élément interactif (caméra : lecteur, prise : bascule, volet, porte de garage ou portail : commandes). */
  camera?: CameraView;
  sw?: SwitchView;
  shutter?: ShutterView;
  gate?: GateView;
}

const shutterStates: Record<PhysicalState, string> = { open: 'Ouvert', closed: 'Fermé', opening: 'Ouverture…', closing: 'Fermeture…', stopped: 'Arrêté' };

/** Ce qu'affiche un élément placé (`null` si l'équipement ou la caméra n'existe plus). */
export function describeItem(item: PlanItem, data: PlanData): MarkerInfo | null {
  if (item.kind === 'camera') {
    const camera = data.cameras.find((c) => c.id === item.id);
    if (!camera) return null;
    const a = camera.status.activity;
    const unreachable = camera.status.state === 'unreachable';
    return {
      name: camera.name,
      value: a?.person ? 'Personne' : a?.motion ? 'Mouvement' : cameraStatus(camera.status.state).label,
      tone: unreachable ? 'alert' : a?.person || a?.motion ? 'hot' : 'neutral',
      icon: Video,
      stale: !camera.enabled,
      effect: !unreachable && (a?.person || a?.motion) ? 'ping' : undefined,
      camera,
    };
  }
  const device = data.devices.find((d) => d.id === item.id);
  if (!device) return null;
  if (device.kind === 'shutter') {
    const s = data.shutters.find((x) => x.id === device.id);
    const state = s?.state;
    const position = state?.position !== null && state?.position !== undefined ? ` ${Math.round(state.position)} %` : '';
    return {
      name: device.name,
      value: state?.state ? `${shutterStates[state.state]}${position}` : position.trim() || 'État inconnu',
      tone: 'neutral',
      icon: Blinds,
      stale: !state,
      effect: state?.state === 'opening' || state?.state === 'closing' ? 'moving' : undefined,
      shutter: s,
    };
  }
  if (device.kind === 'garage_door' || device.kind === 'gate') {
    const g = data.gates.find((x) => x.id === device.id);
    const state = g?.state?.state;
    return {
      name: device.name,
      value: g ? gateStateLabel(g) : 'État inconnu',
      tone: state === 'open' || state === 'stopped' ? 'hot' : state === 'closed' ? 'ok' : 'neutral',
      icon: gateKindIcons[device.kind],
      stale: !state,
      effect: state === 'opening' || state === 'closing' ? 'moving' : undefined,
      gate: g,
    };
  }
  const sensor = data.sensors.find((x) => x.device_id === device.id);
  const power = sensor?.readings.find((r) => r.kind === 'power');
  if (device.kind === 'switch') {
    const sw = data.switches.find((x) => x.id === device.id);
    const on = sw?.state?.on;
    return {
      name: device.name,
      value: on === true ? 'Allumé' : on === false ? 'Éteint' : 'État inconnu',
      detail: power ? `${formatNumber(power.value, 0)} W` : undefined,
      tone: on ? 'on' : 'neutral',
      icon: Power,
      stale: on === undefined || on === null,
      effect: on ? 'glow' : undefined,
      sw,
    };
  }
  const stale = !sensor || sensor.health !== 'ok';
  const t = sensor?.readings.find((r) => r.kind === 'temperature');
  const h = sensor?.readings.find((r) => r.kind === 'humidity');
  if (t) {
    const c = data.comfort;
    const tone: Tone = !c ? 'neutral' : t.value < c.temperature_min ? 'cold' : t.value > c.temperature_max ? 'hot' : 'ok';
    return { name: device.name, value: formatTemperature(t.value, data.unit), detail: h ? `${formatNumber(h.value, 0)} %` : undefined, tone, icon: Thermometer, stale, live: t.value };
  }
  const first = sensor?.readings[0];
  return {
    name: device.name,
    value: first ? `${formatNumber(first.value, 1)} ${first.unit}`.trim() : 'Aucune mesure',
    detail: first ? kindLabel(first.kind) : undefined,
    tone: 'neutral',
    icon: Gauge,
    stale,
  };
}

const toneClasses: Record<Tone, string> = {
  neutral: 'border-line-strong bg-surface text-ink',
  cold: 'border-accent bg-accent-soft text-accent-ink',
  ok: 'border-good bg-good-soft text-ink',
  hot: 'border-serious bg-serious-soft text-ink',
  on: 'border-accent bg-accent text-on-accent',
  alert: 'border-critical bg-critical-soft text-ink',
};

function MarkerBody({ info }: { info: MarkerInfo }) {
  const Icon = info.icon;
  return (
    <>
      <Icon className="size-3.5 shrink-0" aria-hidden />
      <span className="font-semibold tabular">
        <LiveValue value={info.live}>{info.value}</LiveValue>
      </span>
      {info.detail && <span className="text-[0.7rem] opacity-80 tabular">{info.detail}</span>}
    </>
  );
}

const clamp = (v: number) => Math.min(1, Math.max(0, v));

/**
 * Image du plan et éléments placés. En édition, les éléments se déplacent à la
 * souris, au doigt ou au clavier (flèches ; Maj : pas plus grand).
 */
export function PlanCanvas({
  plan,
  items,
  data,
  editing = false,
  onChange,
}: {
  plan: FloorPlan;
  items: PlanItem[];
  data: PlanData;
  editing?: boolean;
  onChange?: (items: PlanItem[]) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState<number | null>(null);
  // Rapport largeur / hauteur de l'image, connu une fois chargée.
  const [ratio, setRatio] = useState<number | null>(null);
  const [camera, setCamera] = useState<CameraView | null>(null);
  // Identifiant seul : la fenêtre suit l'état en direct du volet.
  const [shutterId, setShutterId] = useState<string | null>(null);
  const shutter = data.shutters.find((s) => s.id === shutterId);
  const [gateId, setGateId] = useState<string | null>(null);
  const gate = data.gates.find((g) => g.id === gateId);
  const qc = useQueryClient();
  const { isAdmin } = useAuth();
  const { push } = useToast();
  const toggle = useMutation({
    mutationFn: (sw: SwitchView) => api.sendCommand(sw.id, sw.state?.on ? 'off' : 'on'),
    onSuccess: () => void qc.invalidateQueries({ queryKey: keys.switches }),
    onError: (e) => push({ title: 'Commande refusée', message: errorMessage(e), tone: 'error' }),
  });

  const move = (index: number, x: number, y: number) => onChange?.(items.map((it, i) => (i === index ? { ...it, x: clamp(x), y: clamp(y) } : it)));
  const onPointerMove = (e: PointerEvent, index: number) => {
    if (dragging !== index || !ref.current) return;
    const r = ref.current.getBoundingClientRect();
    move(index, (e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height);
  };
  const onKeyDown = (e: KeyboardEvent, index: number) => {
    const step = e.shiftKey ? 0.05 : 0.01;
    const delta: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
    const d = delta[e.key];
    if (!d) return;
    e.preventDefault();
    move(index, items[index]!.x + d[0], items[index]!.y + d[1]);
  };

  return (
    // Sur très grand écran, largeur bornée pour que le plan tienne dans la hauteur de la fenêtre.
    <div
      ref={ref}
      className="relative w-full select-none overflow-hidden rounded-xl border border-line bg-surface-2 2xl:mx-auto 2xl:max-w-[calc((100dvh-12rem)*var(--plan-ratio))]"
      style={ratio ? ({ '--plan-ratio': ratio } as CSSProperties) : undefined}
    >
      {plan.image_type ? (
        <img
          src={api.floorPlanImageUrl(plan)}
          alt={`Plan « ${plan.name} »`}
          className="block w-full"
          draggable={false}
          onLoad={(e) => {
            const img = e.currentTarget;
            if (img.naturalWidth > 0 && img.naturalHeight > 0) setRatio(img.naturalWidth / img.naturalHeight);
          }}
        />
      ) : (
        <div className="grid aspect-video place-items-center p-6 text-center text-sm text-muted">
          <span className="flex flex-col items-center gap-2">
            <ImagePlus className="size-8" aria-hidden />
            {editing ? 'Ajoutez l’image du plan (PNG, JPEG ou WebP) avec le bouton « Image du plan ».' : 'Aucune image pour ce plan.'}
          </span>
        </div>
      )}
      {items.map((item, index) => {
        const info = describeItem(item, data);
        const style = { left: `${item.x * 100}%`, top: `${item.y * 100}%` };
        const base = cn(
          'absolute flex -translate-x-1/2 -translate-y-1/2 items-center gap-1 rounded-full border-2 px-2 py-0.5 text-xs shadow-md whitespace-nowrap',
          info ? toneClasses[info.tone] : 'border-critical bg-surface text-critical',
          info?.stale && 'opacity-60',
          !editing && info?.effect && `marker-${info.effect}`,
        );
        const name = info?.name ?? 'Élément supprimé';
        if (editing) {
          return (
            <div key={`${item.kind}-${item.id}`} className={cn(base, 'cursor-grab touch-none ring-accent focus-within:ring-2', dragging === index && 'cursor-grabbing ring-2')} style={style}>
              <button
                type="button"
                className="flex items-center gap-1 outline-none"
                aria-label={`Déplacer « ${name} » (flèches du clavier)`}
                title={name}
                onPointerDown={(e) => {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  setDragging(index);
                }}
                onPointerMove={(e) => onPointerMove(e, index)}
                onPointerUp={() => setDragging(null)}
                onPointerCancel={() => setDragging(null)}
                onKeyDown={(e) => onKeyDown(e, index)}
              >
                {info ? <MarkerBody info={info} /> : name}
              </button>
              <button
                type="button"
                className="-mr-1 rounded-full p-0.5 hover:bg-black/10"
                aria-label={`Retirer « ${name} » du plan`}
                onClick={() => onChange?.(items.filter((_, i) => i !== index))}
              >
                <X className="size-3" aria-hidden />
              </button>
            </div>
          );
        }
        if (!info) return null;
        const label = `${info.name} : ${info.value}${info.detail ? `, ${info.detail}` : ''}`;
        if (info.camera) {
          const cam = info.camera;
          return (
            <button key={`${item.kind}-${item.id}`} type="button" className={cn(base, 'hover:brightness-95')} style={style} title={info.name} aria-label={`${label} (voir le direct)`} onClick={() => setCamera(cam)}>
              <MarkerBody info={info} />
            </button>
          );
        }
        if (info.sw && isAdmin) {
          const sw = info.sw;
          return (
            <button
              key={`${item.kind}-${item.id}`}
              type="button"
              className={cn(base, 'hover:brightness-95')}
              style={style}
              title={info.name}
              aria-label={`${label} (${sw.state?.on ? 'éteindre' : 'allumer'})`}
              disabled={toggle.isPending || !sw.configured}
              onClick={() => toggle.mutate(sw)}
            >
              <MarkerBody info={info} />
            </button>
          );
        }
        if (info.shutter && isAdmin) {
          const id = info.shutter.id;
          return (
            <button
              key={`${item.kind}-${item.id}`}
              type="button"
              className={cn(base, 'hover:brightness-95')}
              style={style}
              title={info.name}
              aria-label={`${label} (commander)`}
              onClick={() => setShutterId(id)}
            >
              <MarkerBody info={info} />
            </button>
          );
        }
        if (info.gate && isAdmin) {
          const id = info.gate.id;
          return (
            <button
              key={`${item.kind}-${item.id}`}
              type="button"
              className={cn(base, 'hover:brightness-95')}
              style={style}
              title={info.name}
              aria-label={`${label} (commander)`}
              onClick={() => setGateId(id)}
            >
              <MarkerBody info={info} />
            </button>
          );
        }
        return (
          <div key={`${item.kind}-${item.id}`} className={base} style={style} title={info.name} role="img" aria-label={label}>
            <MarkerBody info={info} />
          </div>
        );
      })}
      {camera && (
        <Dialog open wide onOpenChange={(o) => !o && setCamera(null)} title={camera.name}>
          <CameraPlayer camera={camera} />
        </Dialog>
      )}
      {shutter && (
        <Dialog open onOpenChange={(o) => !o && setShutterId(null)} title={shutter.name}>
          <ShutterPanel shutter={shutter} commandsEnabled={data.commandsEnabled} />
        </Dialog>
      )}
      {gate && (
        <Dialog open onOpenChange={(o) => !o && setGateId(null)} title={gate.name}>
          <GatePanel gate={gate} commandsEnabled={data.commandsEnabled} />
        </Dialog>
      )}
    </div>
  );
}
