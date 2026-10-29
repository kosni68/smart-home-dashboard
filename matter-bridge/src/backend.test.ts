import { type Server, createServer } from "node:http";
import type { AddressInfo, Socket } from "node:net";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { BackendClient, BackendError, isRefusal } from "./backend.js";

/** Backend qui refuse tout jeton, comme nginx devant le backend (connexions maintenues). */
let server: Server;
let baseUrl: string;
const sockets = new Set<Socket>();

beforeAll(async () => {
    server = createServer((_request, response) => {
        response.writeHead(401, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "authentification requise" } }));
    });
    server.on("connection", socket => {
        sockets.add(socket);
        socket.on("close", () => sockets.delete(socket));
    });
    server.on("upgrade", (_request, socket: Socket) => {
        socket.write("HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n");
    });
    await new Promise<void>(resolve => server.listen(0, "127.0.0.1", resolve));
    baseUrl = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});

afterAll(async () => {
    for (const socket of sockets) socket.destroy();
    await new Promise(resolve => server.close(resolve));
});

describe("jeton refusé", () => {
    it("explique le refus et n'insiste pas", async () => {
        const client = new BackendClient(baseUrl, "x".repeat(32));
        const error = await client.snapshot().catch((e: unknown) => e);
        expect(error).toBeInstanceOf(BackendError);
        expect((error as BackendError).message).toMatch(/MATTER_BRIDGE_TOKEN/);
        expect(isRefusal(error)).toBe(true);
        expect(isRefusal(new BackendError(502, "passerelle"))).toBe(false);
        expect(isRefusal(new BackendError(0, "injoignable"))).toBe(false);
    });

    it("retente le canal temps réel sans attendre l'expiration de la connexion", async () => {
        const client = new BackendClient(baseUrl, "x".repeat(32));
        const errors: string[] = [];
        let closes = 0;
        const unsubscribe = client.subscribe({
            onOpen: () => {},
            onClose: () => closes++,
            onMessage: () => {},
            onError: e => errors.push(e),
        });
        try {
            // Deuxième refus après le délai de reconnexion d'une seconde, et non
            // après les dix secondes d'expiration de la poignée de main.
            await expect.poll(() => errors.length, { timeout: 4_000 }).toBeGreaterThanOrEqual(2);
        } finally {
            unsubscribe();
        }
        expect(errors.every(e => e.includes("MATTER_BRIDGE_TOKEN"))).toBe(true);
        expect(closes).toBeGreaterThanOrEqual(2);
    });
});
