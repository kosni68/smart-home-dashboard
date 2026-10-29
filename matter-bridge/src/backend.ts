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

/** Motif d'un refus du backend, plus parlant que « HTTP 401 » pour un jeton différent. */
function refusal(status: number, message?: string): string {
    if (status === 401) {
        return "jeton refusé : MATTER_BRIDGE_TOKEN diffère de celui du tableau de bord (fichier .env)";
    }
    return message ?? `HTTP ${status}`;
}

/** Refus qu'une nouvelle tentative ne changera pas (jeton, pont non configuré). */
export function isRefusal(error: unknown): boolean {
    return error instanceof BackendError && (error.status === 401 || error.status === 404);
}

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
            throw new BackendError(response.status, refusal(response.status, message));
        }
        return json as T;
    }

    /**
     * Canal temps réel. `onOpen` est appelé à chaque (re)connexion : les
     * messages manqués pendant une coupure imposent de relire l'état complet.
     * `onClose` signale chaque coupure ou tentative échouée. Retourne une
     * fonction d'arrêt.
     */
    subscribe(handlers: {
        onOpen: () => void;
        onClose: () => void;
        onMessage: (message: RealtimeMessage) => void;
        onError: (error: string) => void;
    }): () => void {
        const url = `${this.#baseUrl.replace(/^http/, "ws")}/api/bridge/events`;
        let socket: WebSocket | undefined;
        let timer: NodeJS.Timeout | undefined;
        let delay = 1_000;
        let stopped = false;

        const connect = () => {
            const ws = new WebSocket(url, { headers: { authorization: `Bearer ${this.#token}` }, handshakeTimeout: REQUEST_TIMEOUT_MS });
            socket = ws;
            let refused = false;
            ws.on("open", () => {
                delay = 1_000;
                handlers.onOpen();
            });
            ws.on("message", raw => {
                const parsed = safeParse(raw.toString()) as RealtimeMessage | null;
                if (parsed && typeof parsed.type === "string") {
                    handlers.onMessage({ type: parsed.type, data: parsed.data ?? {} });
                }
            });
            ws.on("unexpected-response", (_request, response) => {
                // Écouter cet événement laisse la requête ouverte : sans
                // interruption, la tentative suivante attendrait l'expiration
                // de la poignée de main.
                refused = true;
                handlers.onError(`canal temps réel refusé (${refusal(response.statusCode ?? 0)})`);
                ws.terminate();
            });
            ws.on("error", error => {
                if (!refused) handlers.onError(`canal temps réel : ${describe(error)}`);
            });
            ws.on("close", () => {
                if (stopped) return;
                handlers.onClose();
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
