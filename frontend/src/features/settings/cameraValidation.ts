import type { CameraInput } from '@/types/api';

const STREAM_PROTOCOLS = ['rtsp:', 'rtsps:', 'http:', 'https:'];

/**
 * Validation locale de l'URL du flux, RTSP ou HTTP (MJPEG) — le serveur
 * vérifie aussi le réseau de destination.
 */
export function validateStreamUrl(url: string, required = true): string | undefined {
  const value = url.trim();
  if (!value) return required ? "L'URL est obligatoire" : undefined;
  if (/\s/.test(value)) return "L'URL ne doit pas contenir d'espace";
  let parsed: URL;
  try {
    parsed = new URL(value);
  } catch {
    return 'URL invalide';
  }
  if (!STREAM_PROTOCOLS.includes(parsed.protocol)) return 'Schéma rtsp://, rtsps://, http:// ou https:// attendu';
  if (!parsed.hostname) return "L'URL doit contenir une adresse";
  return undefined;
}

/** Flux HTTP (MJPEG…), transcodé en H.264 par la passerelle. */
export function isHttpStreamUrl(url: string): boolean {
  return /^\s*https?:\/\//i.test(url);
}

export function validateCamera(input: CameraInput): Record<string, string> {
  const errors: Record<string, string> = {};
  if (!input.name.trim()) errors.name = 'Le nom est obligatoire';
  else if (input.name.length > 80) errors.name = '80 caractères maximum';
  const main = validateStreamUrl(input.stream_url);
  if (main) errors.stream_url = main;
  const sub = validateStreamUrl(input.substream_url ?? '', false);
  if (sub) errors.substream_url = sub;
  return errors;
}
