/**
 * Client du backend : routes `/api/bridge/*` authentifiées par le jeton du
 * pont, et canal temps réel avec reconnexion progressive.
 */
import WebSocket from "ws";
export class BackendError extends Error {
    status;
    constructor(status, message) {
        super(message);
        this.status = status;
    }
}
const REQUEST_TIMEOUT_MS = 10_000;
export class BackendClient {
    #baseUrl;
    #token;
    constructor(baseUrl, token) {
        this.#baseUrl = baseUrl;
        this.#token = token;
    }
    snapshot() {
        return this.#request("GET", "/api/bridge/snapshot");
    }
    async command(deviceId, command, value) {
        await this.#request("POST", `/api/bridge/devices/${encodeURIComponent(deviceId)}/commands`, {
            command,
            ...(value === undefined ? {} : { value }),
        });
    }
    async setHouseMode(mode) {
        await this.#request("PUT", "/api/bridge/house", { mode });
    }
    async report(report) {
        await this.#request("PUT", "/api/bridge/status", report);
    }
    async #request(method, path, body) {
        let response;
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
        }
        catch (error) {
            throw new BackendError(0, `tableau de bord injoignable (${describe(error)})`);
        }
        const text = await response.text();
        const json = text ? safeParse(text) : null;
        if (!response.ok) {
            const message = json?.error?.message;
            throw new BackendError(response.status, message ?? `HTTP ${response.status}`);
        }
        return json;
    }
    /**
     * Canal temps réel. `onOpen` est appelé à chaque (re)connexion : les
     * messages manqués pendant une coupure imposent de relire l'état complet.
     * Retourne une fonction d'arrêt.
     */
    subscribe(handlers) {
        const url = `${this.#baseUrl.replace(/^http/, "ws")}/api/bridge/events`;
        let socket;
        let timer;
        let delay = 1_000;
        let stopped = false;
        const connect = () => {
            socket = new WebSocket(url, { headers: { authorization: `Bearer ${this.#token}` }, handshakeTimeout: REQUEST_TIMEOUT_MS });
            socket.on("open", () => {
                delay = 1_000;
                handlers.onOpen();
            });
            socket.on("message", raw => {
                const parsed = safeParse(raw.toString());
                if (parsed && typeof parsed.type === "string") {
                    handlers.onMessage({ type: parsed.type, data: parsed.data ?? {} });
                }
            });
            socket.on("unexpected-response", (_request, response) => {
                handlers.onError(`canal temps réel refusé (HTTP ${response.statusCode})`);
            });
            socket.on("error", error => handlers.onError(`canal temps réel : ${describe(error)}`));
            socket.on("close", () => {
                if (stopped)
                    return;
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
function safeParse(text) {
    try {
        return JSON.parse(text);
    }
    catch {
        return null;
    }
}
export function describe(error) {
    if (error instanceof Error) {
        const cause = error.cause;
        return cause instanceof Error ? `${error.message} : ${cause.message}` : error.message;
    }
    return String(error);
}
//# sourceMappingURL=backend.js.map