import type { FieldError } from '@/types/api';

/** Erreur renvoyée par l'API (format `{"error": {"code", "message", "fields"}}`). */
export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly fields: FieldError[];

  constructor(status: number, code: string, message: string, fields: FieldError[] = []) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.fields = fields;
  }

  fieldMessage(field: string): string | undefined {
    return this.fields.find((f) => f.field === field || f.field.startsWith(`${field}.`))?.message;
  }
}

/** Traduit une erreur quelconque en message lisible. */
export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.fields.length > 0) {
      return `${error.message} : ${error.fields.map((f) => `${f.field} — ${f.message}`).join(' ; ')}`;
    }
    return error.message;
  }
  if (error instanceof TypeError) return 'Serveur injoignable : vérifiez votre connexion réseau.';
  if (error instanceof Error) return error.message;
  return 'Erreur inattendue';
}

type Method = 'GET' | 'POST' | 'PUT' | 'DELETE';

async function request<T>(method: Method, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  // Fichier envoyé tel quel (images), sinon JSON.
  const contentType = body === undefined ? null : body instanceof Blob ? body.type || 'application/octet-stream' : 'application/json';
  const response = await fetch(`/api${path}`, {
    method,
    credentials: 'same-origin',
    headers: contentType ? { Accept: 'application/json', 'Content-Type': contentType } : { Accept: 'application/json' },
    body: body === undefined ? undefined : body instanceof Blob ? body : JSON.stringify(body),
    signal,
  });
  if (response.status === 204 || response.status === 202) {
    const text = await response.text();
    return (text ? JSON.parse(text) : undefined) as T;
  }
  let data: unknown = null;
  try {
    data = await response.json();
  } catch {
    data = null;
  }
  if (!response.ok) {
    const err = (data as { error?: { code?: string; message?: string; fields?: FieldError[] } } | null)?.error;
    throw new ApiError(
      response.status,
      err?.code ?? 'http_error',
      err?.message ?? `Erreur HTTP ${response.status}`,
      err?.fields ?? [],
    );
  }
  return data as T;
}

export const http = {
  get: <T>(path: string, signal?: AbortSignal) => request<T>('GET', path, undefined, signal),
  post: <T>(path: string, body?: unknown) => request<T>('POST', path, body ?? {}),
  put: <T>(path: string, body: unknown) => request<T>('PUT', path, body),
  del: <T = void>(path: string) => request<T>('DELETE', path),
  upload: <T>(path: string, file: Blob) => request<T>('PUT', path, file),
};

/** Construit une chaîne de requête en ignorant les valeurs vides. */
export function query(params: Record<string, string | number | boolean | null | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== null && value !== '') search.set(key, String(value));
  }
  const s = search.toString();
  return s ? `?${s}` : '';
}
