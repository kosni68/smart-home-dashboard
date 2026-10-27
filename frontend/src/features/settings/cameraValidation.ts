import type { CameraInput } from '@/types/api';

/** Validation locale de l'URL RTSP (le serveur vérifie aussi le réseau de destination). */
export function validateRtspUrl(url: string, required = true): string | undefined {
  const value = url.trim();
  if (!value) return required ? "L'URL est obligatoire" : undefined;
  if (/\s/.test(value)) return "L'URL ne doit pas contenir d'espace";
  let parsed: URL;
  try {
    parsed = new URL(value);
  } catch {
    return 'URL invalide';
  }
  if (parsed.protocol !== 'rtsp:' && parsed.protocol !== 'rtsps:') return 'Schéma rtsp:// ou rtsps:// attendu';
  if (!parsed.hostname) return "L'URL doit contenir une adresse";
  return undefined;
}

export function validateCamera(input: CameraInput): Record<string, string> {
  const errors: Record<string, string> = {};
  if (!input.name.trim()) errors.name = 'Le nom est obligatoire';
  else if (input.name.length > 80) errors.name = '80 caractères maximum';
  const main = validateRtspUrl(input.stream_url);
  if (main) errors.stream_url = main;
  const sub = validateRtspUrl(input.substream_url ?? '', false);
  if (sub) errors.substream_url = sub;
  return errors;
}
