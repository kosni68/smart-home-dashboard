import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ThisDeviceCard } from '@/features/notifications/ThisDeviceCard';
import { base64UrlToBytes, describeDevice, webPushSupport } from '@/features/notifications/webPush';
import type { WebPushInfo } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

// Clé publique P-256 non compressée (65 octets) en base64url.
const PUBLIC_KEY = 'BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8';
const ENDPOINT = 'https://fcm.googleapis.com/fcm/send/cet-appareil';

function info(overrides: Partial<WebPushInfo> = {}): WebPushInfo {
  return { public_key: PUBLIC_KEY, enabled: true, subscriptions: [], ...overrides };
}

function setSecure(secure: boolean) {
  Object.defineProperty(window, 'isSecureContext', { value: secure, configurable: true });
}

/** Navigateur compatible : service worker, PushManager et autorisation accordée. */
function fakePushBrowser() {
  let current: { endpoint: string; options: { applicationServerKey: ArrayBuffer }; toJSON: () => unknown; unsubscribe: () => Promise<boolean> } | null = null;
  const subscribe = vi.fn(async ({ applicationServerKey }: { applicationServerKey: Uint8Array }) => {
    current = {
      endpoint: ENDPOINT,
      options: { applicationServerKey: applicationServerKey.buffer as ArrayBuffer },
      toJSON: () => ({ endpoint: ENDPOINT, keys: { p256dh: PUBLIC_KEY, auth: 'AAAAAAAAAAAAAAAAAAAAAA' } }),
      unsubscribe: async () => {
        current = null;
        return true;
      },
    };
    return current;
  });
  const registration = { pushManager: { subscribe, getSubscription: async () => current } };
  Object.defineProperty(navigator, 'serviceWorker', {
    configurable: true,
    value: { register: vi.fn(async () => registration), getRegistration: async () => registration, ready: Promise.resolve(registration) },
  });
  vi.stubGlobal('PushManager', class {});
  vi.stubGlobal('Notification', Object.assign(class {}, { permission: 'default', requestPermission: vi.fn(async () => 'granted') }));
  return { subscribe };
}

afterEach(() => {
  setSecure(false);
  Reflect.deleteProperty(navigator, 'serviceWorker');
  vi.unstubAllGlobals();
});

describe('application installable et Web Push', () => {
  it('décode les clés base64url', () => {
    const bytes = base64UrlToBytes(PUBLIC_KEY);
    expect(bytes).toHaveLength(65);
    expect(bytes[0]).toBe(4);
    expect(Array.from(base64UrlToBytes('-_8'))).toEqual([0xfb, 0xff]);
  });

  it('nomme les appareils abonnés', () => {
    expect(describeDevice('Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/141.0 Mobile Safari/537.36')).toBe('Chrome sur Android');
    expect(describeDevice('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile/15E148 Safari/604.1')).toBe('Safari sur iPhone');
    expect(describeDevice('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/141.0 Safari/537.36 Edg/141.0')).toBe('Edge sur Windows');
    expect(describeDevice(null)).toBe('Appareil inconnu');
  });

  it('explique que le HTTPS est requis', async () => {
    setSecure(false);
    expect(webPushSupport()).toBe('insecure');
    mockFetch({ 'GET /notifications/web-push': info() });
    renderWithProviders(<ThisDeviceCard />);
    expect(await screen.findByText(/qu'en HTTPS/)).toBeInTheDocument();
    expect(screen.getByText('Installation possible uniquement en HTTPS.')).toBeInTheDocument();
    expect(screen.queryByRole('switch')).not.toBeInTheDocument();
  });

  it('liste les appareils du compte et en supprime un', async () => {
    const fetch = mockFetch({
      'GET /notifications/web-push': info({
        subscriptions: [
          {
            id: 's1',
            endpoint: 'https://updates.push.services.mozilla.com/wpush/v2/x',
            user_agent: 'Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0',
            created_at: new Date().toISOString(),
            last_success_at: null,
            last_error: 'push.example a répondu 403',
            last_error_at: new Date().toISOString(),
          },
        ],
      }),
      'DELETE /notifications/web-push/subscriptions/s1': new Response(null, { status: 204 }),
    });
    renderWithProviders(<ThisDeviceCard />, { role: 'viewer' });
    expect(await screen.findByText('Firefox sur Linux')).toBeInTheDocument();
    expect(screen.getByText(/a répondu 403/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Supprimer Firefox sur Linux' }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith('/api/notifications/web-push/subscriptions/s1', expect.objectContaining({ method: 'DELETE' })));
  });

  it("abonne ce navigateur avec la clé du serveur", async () => {
    setSecure(true);
    const { subscribe } = fakePushBrowser();
    expect(webPushSupport()).toBe('supported');
    let subscribed = false;
    const fetch = mockFetch({
      'GET /notifications/web-push': () =>
        info({
          subscriptions: subscribed
            ? [{ id: 's2', endpoint: ENDPOINT, user_agent: null, created_at: new Date().toISOString(), last_success_at: null, last_error: null, last_error_at: null }]
            : [],
        }),
      'POST /notifications/web-push/subscriptions': () => {
        subscribed = true;
        return { id: 's2' };
      },
    });
    renderWithProviders(<ThisDeviceCard />);
    const toggle = await screen.findByRole('switch', { name: /Recevoir les alertes sur cet appareil/ });
    await waitFor(() => expect(toggle).toBeEnabled());
    await userEvent.click(toggle);
    await waitFor(() => expect(toggle).toBeChecked());
    expect(Notification.requestPermission).toHaveBeenCalled();
    const key = subscribe.mock.calls[0]![0].applicationServerKey;
    expect(Array.from(key)).toEqual(Array.from(base64UrlToBytes(PUBLIC_KEY)));
    const post = fetch.mock.calls.find(([, init]) => init?.method === 'POST');
    expect(JSON.parse(String(post![1]!.body))).toMatchObject({ endpoint: ENDPOINT, keys: { p256dh: PUBLIC_KEY } });
    // Titre de la carte, puis repère de l'appareil dans la liste des abonnés.
    await waitFor(() => expect(screen.getAllByText('Cet appareil')).toHaveLength(2));
  });
});
