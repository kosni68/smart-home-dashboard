/**
 * Application installable : service worker (`public/sw.js`, notifications Web
 * Push) et invite d'installation des navigateurs Chromium. Les navigateurs
 * n'autorisent l'un et l'autre qu'en HTTPS (ou sur localhost).
 */

export interface BeforeInstallPromptEvent extends Event {
  prompt: () => Promise<void>;
  userChoice: Promise<{ outcome: 'accepted' | 'dismissed' }>;
}

let installPrompt: BeforeInstallPromptEvent | null = null;
const listeners = new Set<() => void>();

function setInstallPrompt(event: BeforeInstallPromptEvent | null) {
  installPrompt = event;
  for (const listener of listeners) listener();
}

export function getInstallPrompt(): BeforeInstallPromptEvent | null {
  return installPrompt;
}

export function subscribeInstallPrompt(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Affiche l'invite d'installation ; `true` si l'utilisateur l'accepte. */
export async function promptInstall(): Promise<boolean> {
  const event = installPrompt;
  if (!event) return false;
  await event.prompt();
  const { outcome } = await event.userChoice;
  // Une invite ne sert qu'une fois : le navigateur en proposera une autre.
  setInstallPrompt(null);
  return outcome === 'accepted';
}

/** Application lancée depuis l'écran d'accueil (déjà installée). */
export function isStandalone(): boolean {
  return window.matchMedia('(display-mode: standalone)').matches || (navigator as Navigator & { standalone?: boolean }).standalone === true;
}

/** iPhone et iPad (y compris iPadOS qui se présente comme un Mac). */
export function isIos(): boolean {
  return /iPad|iPhone|iPod/.test(navigator.userAgent) || (navigator.userAgent.includes('Macintosh') && navigator.maxTouchPoints > 1);
}

export async function registerServiceWorker(): Promise<ServiceWorkerRegistration | null> {
  if (!window.isSecureContext || !('serviceWorker' in navigator)) return null;
  try {
    return await navigator.serviceWorker.register('/sw.js', { scope: '/' });
  } catch {
    return null;
  }
}

/** À appeler une fois au démarrage : l'invite d'installation n'est émise qu'au chargement. */
export function initPwa(): void {
  window.addEventListener('beforeinstallprompt', (event) => {
    // Bouton « Installer l'application » de l'interface à la place du bandeau du navigateur.
    event.preventDefault();
    setInstallPrompt(event as BeforeInstallPromptEvent);
  });
  window.addEventListener('appinstalled', () => setInstallPrompt(null));
  void registerServiceWorker();
}
