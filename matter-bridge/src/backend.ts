/**
 * Client du backend : routes `/api/bridge/*` authentifiées par le jeton du
 * pont, et canal temps réel avec reconnexion progressive.
 */

import WebSocket from "ws";

import type { HouseMode, Snapshot } from "./model.js";

/** Compte rendu envoyé au backend (`PUT /api/bridge/status`). */
export interface BridgeReport {
    version: string;
    commissioned: boolean;
    pairing: { qr: string; manual: string } | null;
    fabrics: { vendor_id: number; label: string }[];
    endpoints: number;
}

/** Message temps réel (`{"type": ..., "data": ...}`). */
export interface RealtimeMessage {
    type: string;
    data: Record<string, unknown>;
}

export class BackendError extends Error {
    constructor(
        readonly status: number,
        message: string,
    ) {
        super(message);
    }
}

const REQUEST_TIMEOUT_MS = 10_000;

export class BackendClient {
    readonly #baseUrl: string;
    readonly #token: string;

    constructor(baseUrl: string, token: string) {
        this.#baseUrl = baseUrl;
        this.#token = token;
    }

    snapshot(): Promise<Snapshot> {
        return this.#request<Snapshot>("GET", "/api/bridge/snapshot");
    }

    async command(deviceId: string, command: string, value?: number): Promise<void> {
        await this.#request("POST", `/api/bridge/devices/${encodeURIComponent(deviceId)}/commands`, {
            command,
            ...(value === undefined ? {} : { value }),
        });
    }

    async setHouseMode(mode: HouseMode): Promise<void> {
        await this.#request("PUT", "/api/bridge/house", { mode });
    }

    async report(report: BridgeReport): Promise<void> {
        await this.#request("PUT", "/api/bridge/status", report);
    }

    async #request<T>(method: string, path: string, body?: unknown): Promise<T> {
        let response: Response;
        try {
            response = await fetch(`${this.#baseUrl}${path}`, {
                method,
                headers: {
                    authorization: `Bearer ${this.#token}`,
                    ...(body === undefined ? {} : { "content-type": "application/json" }),
                },
                body: body === undefined ? undefined : JSON.stringify(body),
                signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
            });
        } catch (error) {
            throw new BackendError(0, `tableau de bord injoignable (${describe(error)})`);
        }
        const text = await response.text();
        const json: unknown = text ? safeParse(text) : null;
        if (!response.ok) {
            const message = (json as { error?: { message?: string } } | null)?.error?.message;
            throw new BackendError(response.status, message ?? `HTTP ${response.status}`);
        }
        return json as T;
    }

    /**
     * Canal temps réel. `onOpen` est appelé à chaque (re)connexion : les
     * messages manqués pendant une coupure imposent de relire l'état complet.
     * Retourne une fonction d'arrêt.
     */
    subscribe(handlers: { onOpen: () => void; onMessage: (message: RealtimeMessage) => void; onError: (error: string) => void }): () => void {
        const url = `${this.#baseUrl.replace(/^http/, "ws")}/api/bridge/events`;
        let socket: WebSocket | undefined;
        let timer: NodeJS.Timeout | undefined;
        let delay = 1_000;
        let stopped = false;

        const connect = () => {
            socket = new WebSocket(url, { headers: { authorization: `Bearer ${this.#token}` }, handshakeTimeout: REQUEST_TIMEOUT_MS });
            socket.on("open", () => {
                delay = 1_000;
                handlers.onOpen();
            });
            socket.on("message", raw => {
                const parsed = safeParse(raw.toString()) as RealtimeMessage | null;
                if (parsed && typeof parsed.type === "string") {
                    handlers.onMessage({ type: parsed.type, data: parsed.data ?? {} });
                }
            });
            socket.on("unexpected-response", (_request, response) => {
                handlers.onError(`canal temps réel refusé (HTTP ${response.statusCode})`);
            });
            socket.on("error", error => handlers.onError(`canal temps réel : ${describe(error)}`));
            socket.on("close", () => {
                if (stopped) return;
                timer = setTimeout(connect, delay);
                delay = Math.min(delay * 2, 30_000);
            });
        };
        connect();

        return () => {
            stopped = true;
            clearTimeout(timer);
            socket?.close();
        };
    }
}

function safeParse(text: string): unknown {
    try {
        return JSON.parse(text);
    } catch {
        return null;
    }
}

export function describe(error: unknown): string {
    if (error instanceof Error) {
        const cause = (error as Error & { cause?: unknown }).cause;
        return cause instanceof Error ? `${error.message} : ${cause.message}` : error.message;
    }
    return String(error);
}
