import { describe, expect, it } from "vitest";

import {
    type Snapshot,
    endpointId,
    fromLiftPercent100ths,
    matterLabel,
    plan,
    shutterCommand,
    shutterPosition,
    structure,
    toLiftPercent100ths,
    toMeasured,
} from "./model.js";

const PLUG = "0b6f7a52-1c1e-4d58-9a3e-7a1f2b3c4d5e";
const SHUTTER = "5d2c1b0a-9e8f-4a7b-8c6d-5e4f3a2b1c0d";
const SENSOR = "a1b2c3d4-e5f6-4a1b-8c2d-3e4f5a6b7c8d";

const snapshot: Snapshot = {
    house_mode: "away",
    expose_house_modes: true,
    devices: [
        { id: PLUG, name: "Prise salon", kind: "switch", on: true },
        {
            id: SHUTTER,
            name: "Volet chambre",
            kind: "shutter",
            capabilities: { open: true, close: true, stop: true, position: true },
            position: 40,
            state: "stopped",
        },
        { id: SENSOR, name: "Salon", kind: "sensor", reachable: true, temperature: 21.5, humidity: null },
    ],
};

describe("plan", () => {
    it("présente chaque équipement et les modes de la maison", () => {
        const specs = plan(snapshot);
        expect(specs.map(s => s.id)).toEqual([
            endpointId("switch", PLUG),
            endpointId("shutter", SHUTTER),
            endpointId("temperature", SENSOR),
            "mode-home",
            "mode-away",
            "mode-vacation",
        ]);
        const modes = specs.filter(s => s.kind === "mode");
        expect(modes.map(m => [m.name, m.on])).toEqual([
            ["Mode présent", false],
            ["Mode absent", true],
            ["Mode vacances", false],
        ]);
    });

    it("signale tous les appareils hors ligne quand le tableau de bord ne répond plus", () => {
        expect(plan(snapshot).map(s => s.reachable)).toEqual([true, true, true, true, true, true]);
        expect(plan(snapshot, false).every(s => !s.reachable)).toBe(true);
        const offlineSensor: Snapshot = {
            ...snapshot,
            devices: [{ id: SENSOR, name: "Salon", kind: "sensor", reachable: false, temperature: 21.5, humidity: null }],
        };
        expect(plan(offlineSensor).map(s => [s.kind, s.reachable])).toEqual([
            ["temperature", false],
            ["mode", true],
            ["mode", true],
            ["mode", true],
        ]);
    });

    it("n'ajoute une mesure qu'une fois reçue", () => {
        const withHumidity: Snapshot = {
            ...snapshot,
            expose_house_modes: false,
            devices: [{ id: SENSOR, name: "Salon", kind: "sensor", reachable: false, temperature: null, humidity: 48 }],
        };
        const specs = plan(withHumidity);
        expect(specs).toHaveLength(1);
        expect(specs[0]).toMatchObject({ kind: "humidity", name: "Humidité Salon", value: 48, reachable: false });
    });

    it("produit des identifiants stables et sans point", () => {
        expect(endpointId("switch", PLUG)).toBe("switch-0b6f7a521c1e4d589a3e7a1f2b3c4d5e");
        expect(endpointId("switch", PLUG)).not.toContain(".");
    });

    it("ne recrée un appareil que si son type ou ses capacités changent", () => {
        const [, shutter] = plan(snapshot);
        if (shutter?.kind !== "shutter") throw new Error("volet attendu");
        const moved = { ...shutter, position: 80, state: "opening" as const };
        expect(structure(moved)).toBe(structure(shutter));
        const renamed = { ...shutter, name: "Volet bureau" };
        expect(structure(renamed)).toBe(structure(shutter));
        expect(structure({ ...shutter, reachable: false })).toBe(structure(shutter));
        const noPosition = { ...shutter, capabilities: { ...shutter.capabilities, position: false } };
        expect(structure(noPosition)).not.toBe(structure(shutter));
    });
});

describe("libellés", () => {
    it("limite à 32 caractères sans couper un caractère accentué", () => {
        expect(matterLabel("  Salon  ")).toBe("Salon");
        const long = "Chambre des jumeaux côté jardin, étage";
        expect(Array.from(matterLabel(long)).length).toBeLessThanOrEqual(32);
        expect(matterLabel("é".repeat(40))).toBe("é".repeat(32));
    });
});

describe("conversions", () => {
    it("inverse l'échelle de position (Matter : 0 = ouvert)", () => {
        expect(toLiftPercent100ths(100)).toBe(0);
        expect(toLiftPercent100ths(0)).toBe(10_000);
        expect(toLiftPercent100ths(40)).toBe(6_000);
        expect(toLiftPercent100ths(150)).toBe(0);
        expect(fromLiftPercent100ths(6_000)).toBe(40);
        expect(fromLiftPercent100ths(0)).toBe(100);
    });

    it("déduit la position d'un volet en fin de course", () => {
        expect(shutterPosition({ position: 35, state: "stopped" })).toBe(35);
        expect(shutterPosition({ position: null, state: "open" })).toBe(100);
        expect(shutterPosition({ position: null, state: "closed" })).toBe(0);
        expect(shutterPosition({ position: null, state: "opening" })).toBeNull();
    });

    it("exprime les mesures en centièmes", () => {
        expect(toMeasured(21.53)).toBe(2153);
        expect(toMeasured(-4.2)).toBe(-420);
        expect(toMeasured(null)).toBeNull();
        expect(toMeasured(Number.NaN)).toBeNull();
    });
});

describe("commandes de volet", () => {
    const all = { open: true, close: true, stop: true, position: true };

    it("utilise l'ouverture et la fermeture complètes aux extrêmes", () => {
        expect(shutterCommand(all, "open", 0)).toEqual({ command: "open" });
        expect(shutterCommand(all, "close", 10_000)).toEqual({ command: "close" });
        expect(shutterCommand(all, "position", 3_500)).toEqual({ command: "set_position", value: 65 });
    });

    it("se replie sur ouvrir ou fermer sans positionnement", () => {
        const basic = { open: true, close: true, stop: true, position: false };
        expect(shutterCommand(basic, "position", 2_000)).toEqual({ command: "open" });
        expect(shutterCommand(basic, "position", 9_000)).toEqual({ command: "close" });
        expect(shutterCommand(basic, "close")).toEqual({ command: "close" });
        expect(shutterCommand({ ...basic, close: false }, "close")).toBeNull();
    });
});
