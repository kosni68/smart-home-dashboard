import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render } from '@testing-library/react';
import type { ReactElement } from 'react';
import { MemoryRouter } from 'react-router';
import { vi } from 'vitest';
import { keys } from '@/api/endpoints';
import { AuthProvider } from '@/hooks/useAuth';
import { ThemeProvider } from '@/hooks/useTheme';
import { ToastProvider } from '@/hooks/useToast';
import type { MeResponse, Role, SensorView } from '@/types/api';

export function meFor(role: Role | null): MeResponse {
  return {
    user: role ? { id: 'u1', username: role === 'admin' ? 'admin' : 'lecteur', role } : null,
    anonymous_read: false,
    setup_required: false,
    version: '0.1.0',
  };
}

export function createClient(): QueryClient {
  return new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity }, mutations: { retry: false } } });
}

export function renderWithProviders(ui: ReactElement, { role = 'admin', client = createClient(), route = '/' }: { role?: Role | null; client?: QueryClient; route?: string } = {}) {
  client.setQueryData(keys.me, meFor(role));
  const result = render(
    <QueryClientProvider client={client}>
      <ThemeProvider>
        <ToastProvider>
          <AuthProvider>
            <MemoryRouter initialEntries={[route]}>{ui}</MemoryRouter>
          </AuthProvider>
        </ToastProvider>
      </ThemeProvider>
    </QueryClientProvider>,
  );
  return { ...result, client };
}

/** Remplace fetch par des réponses JSON par chemin d'API. */
export function mockFetch(routes: Record<string, unknown | ((init?: RequestInit) => unknown)>) {
  const fn = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.toString() : input.url;
    const path = url.replace(/^\/api/, '').split('?')[0] ?? '';
    const key = `${init?.method ?? 'GET'} ${path}`;
    const handler = routes[key] ?? routes[path];
    if (handler === undefined) return new Response(JSON.stringify({ error: { code: 'not_found', message: `route ${key} non simulée`, fields: [] } }), { status: 404 });
    const body = typeof handler === 'function' ? (handler as (i?: RequestInit) => unknown)(init) : handler;
    if (body instanceof Response) return body;
    return new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } });
  });
  vi.stubGlobal('fetch', fn);
  return fn;
}

export function sensor(overrides: Partial<SensorView> = {}): SensorView {
  const now = new Date().toISOString();
  return {
    device_id: 'dev-salon',
    name: 'Capteur salon',
    device_kind: 'sensor',
    room_id: 'room-salon',
    room_name: 'Salon',
    enabled: true,
    health: 'ok',
    freshness: 'fresh',
    last_update: now,
    age_seconds: 0,
    stale_after_seconds: 3600,
    offline_after_seconds: 10800,
    monitoring_since: now,
    readings: [
      { kind: 'temperature', value: 21.7, unit: '°C', ts: now, ts_source: 'reception', received_at: now, binding_id: 'b1', topic: 'ShellyHTG3/salon' },
      { kind: 'humidity', value: 48, unit: '%', ts: now, ts_source: 'reception', received_at: now, binding_id: 'b1', topic: 'ShellyHTG3/salon' },
    ],
    bindings: [],
    ...overrides,
  };
}
