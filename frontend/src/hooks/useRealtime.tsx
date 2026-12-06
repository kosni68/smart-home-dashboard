import { useQueryClient, type QueryClient } from '@tanstack/react-query';
import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { keys } from '@/api/endpoints';
import type { BabyphoneSound, BabyphoneStatus, BabyphoneView, HouseState, MqttStatus, NotificationMessage, Overview, Reading, SensorView } from '@/types/api';
import { useToast, type ToastTone } from './useToast';

export type ConnectionState = 'connecting' | 'open' | 'closed';

interface RealtimeContextValue {
  state: ConnectionState;
  lastMessageAt: number | null;
}

const RealtimeContext = createContext<RealtimeContextValue>({ state: 'closed', lastMessageAt: null });

export interface MeasurementMessage extends Reading {
  device_id: string;
  device_name: string;
  persisted: boolean;
}

export interface RealtimeMessage {
  type: string;
  data: unknown;
}

/** Applique une nouvelle mesure à la liste des capteurs (sans recharger). */
export function applyMeasurement(views: SensorView[] | undefined, m: MeasurementMessage): SensorView[] | undefined {
  if (!views) return views;
  return views.map((view) => {
    if (view.device_id !== m.device_id) return view;
    const reading: Reading = {
      kind: m.kind,
      value: m.value,
      unit: m.unit,
      ts: m.ts,
      ts_source: m.ts_source,
      received_at: m.received_at,
      binding_id: m.binding_id,
      topic: m.topic,
      label: view.readings.find((r) => r.kind === m.kind)?.label ?? null,
      age_seconds: 0,
      freshness: m.ts_source === 'retained_undated' ? 'undated' : 'fresh',
    };
    const others = view.readings.filter((r) => r.kind !== m.kind);
    const readings = [...others, reading].sort((a, b) => a.kind.localeCompare(b.kind));
    const dated = m.ts_source !== 'retained_undated';
    const newer = !view.last_update || new Date(m.ts).getTime() >= new Date(view.last_update).getTime();
    return {
      ...view,
      readings,
      last_update: dated && newer ? m.ts : view.last_update,
      health: dated && view.health !== 'invalid' && view.health !== 'disabled' ? 'ok' : view.health,
      freshness: dated ? 'fresh' : view.freshness,
      age_seconds: dated ? 0 : view.age_seconds,
    };
  });
}

/** Traite un message temps réel : mise à jour directe du cache ou invalidation. */
export function handleRealtimeMessage(
  qc: QueryClient,
  msg: RealtimeMessage,
  invalidate: (key: readonly unknown[]) => void,
  notify: (title: string, message: string, tone: ToastTone) => void,
): void {
  switch (msg.type) {
    case 'measurement': {
      const m = msg.data as MeasurementMessage;
      qc.setQueryData<SensorView[]>(keys.sensors, (old) => applyMeasurement(old, m));
      qc.setQueryData<Overview>(keys.overview, (old) => (old ? { ...old, sensors: applyMeasurement(old.sensors, m) ?? old.sensors } : old));
      invalidate(keys.historyAll);
      invalidate(keys.extremesAll);
      invalidate(keys.comfort);
      break;
    }
    case 'mqtt_status': {
      const status = msg.data as MqttStatus;
      qc.setQueryData(keys.mqttStatus, status);
      qc.setQueryData<Overview>(keys.overview, (old) => (old ? { ...old, mqtt: status } : old));
      break;
    }
    case 'sensor_health':
      invalidate(keys.sensors);
      invalidate(keys.overview);
      break;
    case 'house_mode': {
      const house = msg.data as HouseState;
      qc.setQueryData(keys.house, house);
      qc.setQueryData<Overview>(keys.overview, (old) => (old ? { ...old, house } : old));
      break;
    }
    case 'babyphone': {
      const status = msg.data as BabyphoneStatus;
      qc.setQueryData<BabyphoneView>(keys.babyphone, (old) => (old ? { ...old, ...status } : old));
      invalidate(keys.babyphone);
      break;
    }
    case 'babyphone_sound': {
      // Niveau sonore publié chaque seconde : mise à jour directe, sans rechargement.
      const sound = msg.data as BabyphoneSound;
      qc.setQueryData<BabyphoneView>(keys.babyphone, (old) => (old ? { ...old, sound } : old));
      break;
    }
    case 'event':
      invalidate(keys.eventsAll);
      invalidate(keys.overview);
      if ((msg.data as { source?: string } | null)?.source === 'babyphone') invalidate(keys.babyphone);
      break;
    case 'alert': {
      const { action, alert } = msg.data as { action: string; alert: { message: string; severity: string } };
      invalidate(keys.alertsAll);
      invalidate(keys.overview);
      if (action === 'resolved') notify('Alerte résolue', alert.message, 'success');
      break;
    }
    case 'notification': {
      const n = msg.data as NotificationMessage;
      const tone: ToastTone = n.severity === 'critical' || n.severity === 'error' ? 'error' : n.severity === 'warning' ? 'warning' : 'info';
      notify(n.title, n.message, tone);
      break;
    }
    case 'camera_status':
      invalidate(keys.cameras);
      invalidate(keys.overview);
      break;
    case 'recording':
      invalidate(keys.recordingsAll);
      invalidate(keys.cameraTimelineAll);
      invalidate(keys.cameraFavoritesAll);
      break;
    case 'camera_detection':
      invalidate(keys.cameraTimelineAll);
      invalidate(keys.cameraFavoritesAll);
      break;
    case 'device_state':
    case 'device_command':
      invalidate(keys.shutters);
      invalidate(keys.switches);
      invalidate(keys.gates);
      invalidate(keys.climates);
      invalidate(keys.commandsAll);
      break;
    case 'climate_state':
      invalidate(keys.climates);
      break;
    case 'matter_status':
      invalidate(keys.matter);
      break;
    case 'weather':
      invalidate(keys.weather);
      invalidate(keys.overview);
      invalidate(keys.comfort);
      invalidate(keys.energy);
      break;
    case 'automation_run':
      invalidate(keys.automationRuns);
      invalidate(keys.automations);
      break;
    case 'location':
      invalidate(keys.locationTrackers);
      invalidate(keys.locationTrackAll);
      break;
    case 'config_changed': {
      const { entity } = msg.data as { entity: string };
      const map: Record<string, ReadonlyArray<readonly unknown[]>> = {
        rooms: [keys.rooms, keys.sensors, keys.devices],
        devices: [keys.devices, keys.sensors, keys.shutters, keys.switches, keys.gates, keys.climates, keys.discovery],
        bindings: [keys.bindings, keys.sensors, keys.discovery],
        cameras: [keys.cameras],
        settings: [keys.settings, keys.weather, keys.energy, keys.emergency, keys.comfort, keys.comfortInsights, keys.webPush, keys.babyphone],
        alert_rules: [keys.alertRules],
        automations: [keys.automations],
        floor_plans: [keys.floorPlans],
        location_trackers: [keys.locationTrackers, keys.locationTrackAll],
      };
      for (const key of map[entity] ?? []) invalidate(key);
      invalidate(keys.overview);
      break;
    }
    case 'lagged':
      void qc.invalidateQueries();
      break;
    default:
      break;
  }
}

function socketUrl(): string {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${window.location.host}/ws`;
}

export function RealtimeProvider({ enabled, children }: { enabled: boolean; children: ReactNode }) {
  const qc = useQueryClient();
  const { push } = useToast();
  const [state, setState] = useState<ConnectionState>('closed');
  const [lastMessageAt, setLastMessageAt] = useState<number | null>(null);
  const pushRef = useRef(push);
  useEffect(() => {
    pushRef.current = push;
  }, [push]);

  useEffect(() => {
    if (!enabled) return;
    let socket: WebSocket | null = null;
    let attempt = 0;
    let retryTimer: number | undefined;
    let flushTimer: number | undefined;
    let stopped = false;
    const pending = new Map<string, readonly unknown[]>();

    const invalidate = (key: readonly unknown[]) => {
      pending.set(JSON.stringify(key), key);
      if (flushTimer === undefined) {
        flushTimer = window.setTimeout(() => {
          flushTimer = undefined;
          for (const k of pending.values()) void qc.invalidateQueries({ queryKey: k });
          pending.clear();
        }, 400);
      }
    };
    const notify = (title: string, message: string, tone: ToastTone) => pushRef.current({ title, message, tone });

    const connect = () => {
      setState('connecting');
      socket = new WebSocket(socketUrl());
      socket.onopen = () => {
        attempt = 0;
        setState('open');
        // Après une reconnexion, on resynchronise les données affichées.
        void qc.invalidateQueries({ predicate: (q) => q.queryKey[0] !== 'me' });
      };
      socket.onmessage = (event) => {
        setLastMessageAt(Date.now());
        try {
          handleRealtimeMessage(qc, JSON.parse(String(event.data)) as RealtimeMessage, invalidate, notify);
        } catch {
          // message illisible : ignoré
        }
      };
      socket.onclose = () => {
        setState('closed');
        if (stopped) return;
        const delay = Math.min(30_000, 1000 * 2 ** attempt) * (0.8 + Math.random() * 0.4);
        attempt += 1;
        retryTimer = window.setTimeout(connect, delay);
      };
      socket.onerror = () => socket?.close();
    };
    connect();

    return () => {
      stopped = true;
      window.clearTimeout(retryTimer);
      window.clearTimeout(flushTimer);
      socket?.close();
    };
  }, [enabled, qc]);

  return <RealtimeContext.Provider value={{ state, lastMessageAt }}>{children}</RealtimeContext.Provider>;
}

export function useRealtime(): RealtimeContextValue {
  return useContext(RealtimeContext);
}
