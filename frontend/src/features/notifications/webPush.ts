import { isIos, isStandalone, registerServiceWorker } from '@/lib/pwa';

/**
 * - `supported` : abonnement possible ;
 * - `insecure` : page en HTTP, les navigateurs refusent le Web Push ;
 * - `ios-install` : iPhone/iPad, réservé à l'application installée ;
 * - `unsupported` : navigateur sans Web Push.
 */
export type WebPushSupport = 'supported' | 'insecure' | 'ios-install' | 'unsupported';

export function webPushSupport(): WebPushSupport {
  if (!window.isSecureContext) return 'insecure';
  if ('serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window) return 'supported';
  if (isIos() && !isStandalone()) return 'ios-install';
  return 'unsupported';
}

export function base64UrlToBytes(value: string): Uint8Array<ArrayBuffer> {
  const base64 = value.replace(/-/g, '+').replace(/_/g, '/');
  const binary = atob(base64 + '='.repeat((4 - (base64.length % 4)) % 4));
  const bytes = new Uint8Array(new ArrayBuffer(binary.length));
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function sameKey(current: ArrayBuffer | null, publicKey: string): boolean {
  if (!current) return false;
  const a = new Uint8Array(current);
  const b = base64UrlToBytes(publicKey);
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

export async function currentSubscription(): Promise<PushSubscription | null> {
  if (webPushSupport() !== 'supported') return null;
  const registration = await navigator.serviceWorker.getRegistration('/');
  return registration ? registration.pushManager.getSubscription() : null;
}

/** Demande l'autorisation puis abonne ce navigateur avec la clé du serveur. */
export async function subscribeThisDevice(publicKey: string): Promise<PushSubscriptionJSON> {
  const permission = await Notification.requestPermission();
  if (permission !== 'granted') {
    throw new Error(
      permission === 'denied'
        ? 'Notifications bloquées pour ce site : autorisez-les dans les réglages du navigateur, puis réessayez.'
        : "Autorisation des notifications non accordée.",
    );
  }
  const registration = (await registerServiceWorker()) ?? (await navigator.serviceWorker.ready);
  let subscription = await registration.pushManager.getSubscription();
  // Clé du serveur renouvelée : l'ancien abonnement ne peut plus être utilisé.
  if (subscription && !sameKey(subscription.options.applicationServerKey, publicKey)) {
    await subscription.unsubscribe();
    subscription = null;
  }
  subscription ??= await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: base64UrlToBytes(publicKey) });
  return subscription.toJSON();
}

/** Désabonne ce navigateur ; renvoie l'adresse de l'abonnement supprimé. */
export async function unsubscribeThisDevice(): Promise<string | null> {
  const subscription = await currentSubscription();
  if (!subscription) return null;
  await subscription.unsubscribe();
  return subscription.endpoint;
}

/** Nom lisible d'un appareil d'après son agent utilisateur. */
export function describeDevice(userAgent: string | null): string {
  if (!userAgent) return 'Appareil inconnu';
  const browser = /Edg\//.test(userAgent)
    ? 'Edge'
    : /Firefox\//.test(userAgent)
      ? 'Firefox'
      : /SamsungBrowser\//.test(userAgent)
        ? 'Samsung Internet'
        : /Chrome\//.test(userAgent)
          ? 'Chrome'
          : /Safari\//.test(userAgent)
            ? 'Safari'
            : 'Navigateur';
  const os = /Android/.test(userAgent)
    ? 'Android'
    : /iPhone|iPod/.test(userAgent)
      ? 'iPhone'
      : /iPad/.test(userAgent)
        ? 'iPad'
        : /Windows/.test(userAgent)
          ? 'Windows'
          : /Mac OS X|Macintosh/.test(userAgent)
            ? 'macOS'
            : /Linux/.test(userAgent)
              ? 'Linux'
              : null;
  return os ? `${browser} sur ${os}` : browser;
}
