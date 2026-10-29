import { describe, expect, it } from "vitest";

import { ConfigError, loadConfig } from "./config.js";

const TOKEN = "0123456789abcdef0123456789abcdef";

describe("loadConfig", () => {
    it("applique les valeurs par défaut", () => {
        expect(loadConfig({ MATTER_BRIDGE_TOKEN: TOKEN })).toEqual({
            backendUrl: "http://127.0.0.1:8080",
            token: TOKEN,
            port: 5540,
            name: "Smart Home Dashboard",
            storagePath: ".matter",
        });
    });

    it("exige un jeton suffisamment long", () => {
        expect(() => loadConfig({})).toThrow(ConfigError);
        expect(() => loadConfig({ MATTER_BRIDGE_TOKEN: "court" })).toThrow(/32 caractères/);
    });

    it("valide l'adresse du tableau de bord et le port", () => {
        expect(loadConfig({ MATTER_BRIDGE_TOKEN: TOKEN, BACKEND_URL: "http://192.168.1.20:8080/" }).backendUrl).toBe(
            "http://192.168.1.20:8080",
        );
        expect(() => loadConfig({ MATTER_BRIDGE_TOKEN: TOKEN, BACKEND_URL: "ftp://x" })).toThrow(ConfigError);
        expect(() => loadConfig({ MATTER_BRIDGE_TOKEN: TOKEN, MATTER_PORT: "70000" })).toThrow(ConfigError);
    });

    it("déduit l'adresse du tableau de bord de son fichier .env", () => {
        expect(loadConfig({ MATTER_BRIDGE_TOKEN: TOKEN, HTTP_PORT: "8088" }).backendUrl).toBe("http://127.0.0.1:8088");
        expect(
            loadConfig({ MATTER_BRIDGE_TOKEN: TOKEN, HTTP_PORT: "8088", MATTER_BACKEND_URL: "http://192.168.1.20:8088" }).backendUrl,
        ).toBe("http://192.168.1.20:8088");
        expect(
            loadConfig({ MATTER_BRIDGE_TOKEN: TOKEN, MATTER_BACKEND_URL: "http://192.168.1.20:8088", BACKEND_URL: "http://nginx:8080" })
                .backendUrl,
        ).toBe("http://nginx:8080");
    });
});
