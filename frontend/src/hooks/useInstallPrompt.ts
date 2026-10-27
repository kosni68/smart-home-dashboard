import { useSyncExternalStore } from 'react';
import { getInstallPrompt, promptInstall, subscribeInstallPrompt } from '@/lib/pwa';

/** Installation de l'application proposée par le navigateur (Chrome, Edge, Android). */
export function useInstallPrompt() {
  const event = useSyncExternalStore(subscribeInstallPrompt, getInstallPrompt, () => null);
  return { canInstall: event !== null, install: promptInstall };
}
