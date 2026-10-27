import { act, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { keys } from '@/api/endpoints';
import { SensorCard } from '@/features/sensors/SensorCard';
import { applyMeasurement, handleRealtimeMessage, RealtimeProvider, type MeasurementMessage } from '@/hooks/useRealtime';
import { useQuery } from '@tanstack/react-query';
import type { SensorView } from '@/types/api';
import { createClient, renderWithProviders, sensor } from './utils';

function measurement(overrides: Partial<MeasurementMessage> = {}): MeasurementMessage {
  const ts = new Date().toISOString();
  return {
    device_id: 'dev-salon',
    device_name: 'Capteur salon',
    persisted: true,
    kind: 'temperature',
    value: 22.4,
    unit: '°C',
    ts,
    ts_source: 'payload',
    received_at: ts,
    binding_id: 'b1',
    topic: 'ShellyHTG3/salon',
    ...overrides,
  };
}

describe('mise à jour temps réel', () => {
  it('remplace la valeur de la mesure concernée uniquement', () => {
    const views = [sensor(), sensor({ device_id: 'dev-ext', room_name: 'Extérieur' })];
    const updated = applyMeasurement(views, measurement())!;
    expect(updated[0]!.readings.find((r) => r.kind === 'temperature')!.value).toBe(22.4);
    expect(updated[0]!.readings.find((r) => r.kind === 'humidity')!.value).toBe(48);
    expect(updated[1]).toBe(views[1]);
  });

  it('marque un capteur sans données comme à jour à la première mesure datée', () => {
    const empty = sensor({ readings: [], last_update: null, health: 'no_data' });
    const [updated] = applyMeasurement([empty], measurement())!;
    expect(updated!.health).toBe('ok');
    expect(updated!.last_update).not.toBeNull();
  });

  it('ne date pas une valeur retenue sans horodatage', () => {
    const view = sensor({ last_update: '2026-10-27T10:00:00Z' });
    const [updated] = applyMeasurement([view], measurement({ ts_source: 'retained_undated' }))!;
    expect(updated!.last_update).toBe('2026-10-27T10:00:00Z');
  });

  it('met à jour le cache et invalide les données dépendantes', () => {
    const client = createClient();
    client.setQueryData<SensorView[]>(keys.sensors, [sensor()]);
    const invalidate = vi.fn();
    const notify = vi.fn();
    handleRealtimeMessage(client, { type: 'measurement', data: measurement({ value: 19.1 }) }, invalidate, notify);
    expect(client.getQueryData<SensorView[]>(keys.sensors)![0]!.readings.find((r) => r.kind === 'temperature')!.value).toBe(19.1);
    expect(invalidate).toHaveBeenCalledWith(keys.historyAll);
    handleRealtimeMessage(client, { type: 'notification', data: { title: 'Alerte', message: 'Chambre froide', severity: 'warning', alert_id: null, ts: '' } }, invalidate, notify);
    expect(notify).toHaveBeenCalledWith('Alerte', 'Chambre froide', 'warning');
  });

  it('affiche la nouvelle valeur reçue par WebSocket sans recharger la page', async () => {
    const sockets: FakeSocket[] = [];
    class FakeSocket {
      onopen: (() => void) | null = null;
      onmessage: ((e: { data: string }) => void) | null = null;
      onclose: (() => void) | null = null;
      onerror: (() => void) | null = null;
      constructor(public url: string) {
        sockets.push(this);
      }
      close() {
        this.onclose?.();
      }
    }
    vi.stubGlobal('WebSocket', FakeSocket);
    const client = createClient();
    client.setQueryData<SensorView[]>(keys.sensors, [sensor()]);

    function Live() {
      const q = useQuery({ queryKey: keys.sensors, queryFn: async () => [sensor()] });
      return q.data ? <SensorCard sensor={q.data[0]!} /> : null;
    }
    renderWithProviders(
      <RealtimeProvider enabled>
        <Live />
      </RealtimeProvider>,
      { client },
    );
    expect(screen.getByText('21,7 °C')).toBeInTheDocument();
    await waitFor(() => expect(sockets).toHaveLength(1));
    expect(sockets[0]!.url).toMatch(/\/ws$/);
    act(() => sockets[0]!.onmessage?.({ data: JSON.stringify({ type: 'measurement', data: measurement({ value: 23.9 }) }) }));
    expect(await screen.findByText('23,9 °C')).toBeInTheDocument();
  });
});
