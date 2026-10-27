// Service worker : notifications Web Push et installation de l'application.
// Aucune mise en cache : l'interface et les données viennent toujours du
// serveur (pas de version périmée affichée après une mise à jour).

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

self.addEventListener('push', (event) => {
  let data = {};
  try {
    data = event.data ? event.data.json() : {};
  } catch {
    data = { body: event.data ? event.data.text() : '' };
  }
  const tag = typeof data.tag === 'string' ? data.tag : undefined;
  const url = typeof data.url === 'string' && data.url.startsWith('/') ? data.url : '/';
  event.waitUntil(
    self.registration.showNotification(data.title || 'Maison connectée', {
      body: data.body || '',
      // Rappels et résolution d'une alerte remplacent sa notification.
      tag,
      renotify: Boolean(tag) && !data.resolved,
      requireInteraction: data.severity === 'critical',
      icon: '/icons/icon-192.png',
      badge: '/icons/badge-96.png',
      timestamp: data.ts ? Date.parse(data.ts) : Date.now(),
      data: { url },
    }),
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const target = new URL(event.notification.data?.url || '/', self.location.origin).href;
  event.waitUntil(
    (async () => {
      const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
      const open = windows.find((c) => new URL(c.url).origin === self.location.origin);
      if (open) {
        await open.focus();
        await open.navigate(target).catch(() => undefined);
      } else {
        await self.clients.openWindow(target);
      }
    })(),
  );
});

// Abonnement renouvelé par le navigateur : transmis au serveur (session requise).
self.addEventListener('pushsubscriptionchange', (event) => {
  event.waitUntil(
    (async () => {
      const response = await fetch('/api/notifications/web-push', { credentials: 'same-origin' });
      if (!response.ok) return;
      const { public_key: key } = await response.json();
      const base64 = key.replace(/-/g, '+').replace(/_/g, '/');
      const applicationServerKey = Uint8Array.from(atob(base64 + '='.repeat((4 - (base64.length % 4)) % 4)), (c) => c.charCodeAt(0));
      const subscription = await self.registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey });
      await fetch('/api/notifications/web-push/subscriptions', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(subscription.toJSON()),
      });
    })().catch(() => undefined),
  );
});
