/**
 * Pont Matter du Smart Home Dashboard : présente les équipements choisis dans
 * l'interface (Configuration › Commande vocale) aux assistants vocaux du
 * réseau local (Alexa, Google Home, Apple Maison) et relaie leurs commandes.
 */

import { randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { Environment, Logger } from "@matter/main";
import { Status, StatusResponseError } from "@matter/main/types";

import { BackendClient, BackendError, type RealtimeMessage, describe, isRefusal } from "./backend.js";
import { type ActionHandler, Bridge, type Identity } from "./bridge.js";
import { ConfigError, loadConfig } from "./config.js";
import { type Snapshot, plan, shutterCommand } from "./model.js";

const logger = Logger.get("pont");

const VERSION: string = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).version;
const REPORT_INTERVAL_MS = 60_000;
const REFRESH_INTERVAL_MS = 5 * 60_000;

/** Identifiants propres à cette installation, générés au premier démarrage. */
function loadIdentity(storagePath: string): Identity {
    const file = join(storagePath, "pont.json");
    try {
        const stored = JSON.parse(readFileSync(file, "utf8")) as Partial<Identity>;
        if (stored.uniqueId && stored.serialNumber) {
            return { uniqueId: stored.uniqueId, serialNumber: stored.serialNumber };
        }
    } catch {
        // Premier démarrage.
    }
    const identity = { uniqueId: randomBytes(16).toString("hex"), serialNumber: `SHD-${randomBytes(6).toString("hex")}` };
    mkdirSync(storagePath, { recursive: true });
    writeFileSync(file, JSON.stringify(identity));
    return identity;
}

/** Erreur du backend traduite en statut Matter pour l'assistant. */
function toStatus(error: unknown): StatusResponseError {
    const message = describe(error);
    if (error instanceof BackendError && error.status === 429) {
        return new StatusResponseError(message, Status.Busy);
    }
    return new StatusResponseError(message, Status.Failure);
}

async function main() {
    const config = loadConfig();
    // Journal détaillé seulement sur demande (MATTER_LOG_LEVEL=debug).
    if (Environment.default.vars.get("log.level") === undefined) {
        Environment.default.vars.set("log.level", "notice");
    }
    Environment.default.vars.set("storage.path", config.storagePath);
    const backend = new BackendClient(config.backendUrl, config.token);
    let snapshot: Snapshot = { house_mode: "home", expose_house_modes: false, devices: [] };
    let bridge: Bridge | undefined;

    const onAction: ActionHandler = async (endpointId, action) => {
        const spec = bridge?.spec(endpointId);
        if (spec === undefined) {
            throw new StatusResponseError("appareil inconnu", Status.Failure);
        }
        try {
            switch (spec.kind) {
                case "switch":
                    if (action.type !== "on" && action.type !== "off") break;
                    await backend.command(spec.deviceId, action.type);
                    logger.info(`${spec.name} : ${action.type === "on" ? "allumer" : "éteindre"}`);
                    return true;
                case "mode":
                    if (action.type === "on") {
                        await backend.setHouseMode(spec.mode);
                        logger.info(`${spec.name} activé`);
                        return true;
                    }
                    if (action.type === "off") {
                        // Éteindre le mode actif ramène au mode « présent » ;
                        // le mode « présent » ne s'éteint pas (choisir un autre mode).
                        if (snapshot.house_mode !== spec.mode) return true;
                        if (spec.mode === "home") return false;
                        await backend.setHouseMode("home");
                        logger.info(`${spec.name} désactivé`);
                        return true;
                    }
                    break;
                case "shutter": {
                    if (action.type === "stop") {
                        if (!spec.capabilities.stop) {
                            throw new StatusResponseError("arrêt non pris en charge par ce volet", Status.InvalidAction);
                        }
                        await backend.command(spec.deviceId, "stop");
                        return true;
                    }
                    if (action.type !== "move") break;
                    const command = shutterCommand(spec.capabilities, action.direction, action.target);
                    if (command === null) {
                        throw new StatusResponseError("mouvement non pris en charge par ce volet", Status.InvalidAction);
                    }
                    await backend.command(spec.deviceId, command.command, "value" in command ? command.value : undefined);
                    logger.info(`${spec.name} : ${command.command}${"value" in command ? ` ${command.value} %` : ""}`);
                    return true;
                }
            }
        } catch (error) {
            if (error instanceof StatusResponseError) throw error;
            logger.warn(`${spec.name} : commande refusée (${describe(error)})`);
            throw toStatus(error);
        }
        throw new StatusResponseError("commande non prise en charge", Status.UnsupportedCommand);
    };

    bridge = await Bridge.create({
        name: config.name,
        port: config.port,
        version: VERSION,
        identity: loadIdentity(config.storagePath),
        onAction,
    });
    const active = bridge;

    const sendReport = async () => {
        try {
            await backend.report(active.report(VERSION));
        } catch (error) {
            logger.warn(`Compte rendu non transmis : ${describe(error)}`);
        }
    };

    const syncLocal = async () => {
        try {
            await active.sync(plan(snapshot));
        } catch (error) {
            logger.error(`Mise à jour des appareils impossible : ${describe(error)}`);
        }
    };

    let refreshing: Promise<void> | undefined;
    let refreshTimer: NodeJS.Timeout | undefined;
    /** Relit la liste des équipements exposés (regroupe les demandes rapprochées). */
    const refresh = (delayMs = 300) => {
        clearTimeout(refreshTimer);
        refreshTimer = setTimeout(() => {
            refreshing = (refreshing ?? Promise.resolve()).then(async () => {
                try {
                    snapshot = await backend.snapshot();
                } catch (error) {
                    logger.warn(`Équipements non lus : ${describe(error)}`);
                    return;
                }
                const before = active.size;
                await syncLocal();
                if (active.size !== before) await sendReport();
            });
        }, delayMs);
    };

    const onMessage = (message: RealtimeMessage) => {
        const data = message.data;
        const device = snapshot.devices.find(d => d.id === data.device_id);
        switch (message.type) {
            case "device_state":
                if (device?.kind === "switch" && typeof data.on === "boolean") {
                    device.on = data.on;
                } else if (device?.kind === "shutter") {
                    if (typeof data.position === "number") device.position = data.position;
                    if (typeof data.state === "string") device.state = data.state as typeof device.state;
                } else {
                    return;
                }
                break;
            case "measurement":
                if (device?.kind !== "sensor" || typeof data.value !== "number") return;
                if (data.kind === "temperature") device.temperature = data.value;
                else if (data.kind === "humidity") device.humidity = data.value;
                else return;
                break;
            case "sensor_health":
                if (device?.kind !== "sensor") return;
                device.reachable = data.health !== "offline" && data.health !== "disabled";
                break;
            case "house_mode":
                if (data.mode !== "home" && data.mode !== "away" && data.mode !== "vacation") return;
                snapshot.house_mode = data.mode;
                break;
            case "config_changed":
            case "lagged":
                refresh();
                return;
            default:
                return;
        }
        void syncLocal();
    };

    // Équipements présents dès le démarrage (le tableau de bord peut démarrer
    // après le pont : nouvelles tentatives pendant une minute, sauf refus).
    for (let attempt = 1; ; attempt++) {
        try {
            snapshot = await backend.snapshot();
            break;
        } catch (error) {
            if (isRefusal(error)) {
                logger.error(`Démarrage sans équipement : ${describe(error)}`);
                break;
            }
            if (attempt >= 12) {
                logger.warn(`Démarrage sans équipement : ${describe(error)}`);
                break;
            }
            await new Promise(resolve => setTimeout(resolve, 5_000));
        }
    }
    await syncLocal();

    active.server.events.commissioning.commissioned.on(() => void sendReport());
    active.server.events.commissioning.decommissioned.on(() => void sendReport());
    active.server.events.commissioning.fabricsChanged.on(() => void sendReport());

    await active.start();
    const report = active.report(VERSION);
    logger.notice(`Pont Matter démarré : ${active.size} appareil(s), port ${config.port}`);
    if (report.pairing) {
        logger.notice(`Code d'appairage : ${report.pairing.manual} (QR code dans Configuration › Commande vocale)`);
    }
    await sendReport();

    const unsubscribe = backend.subscribe({
        onOpen: () => refresh(0),
        onMessage,
        onError: error => logger.warn(error),
    });
    const reportTimer = setInterval(() => void sendReport(), REPORT_INTERVAL_MS);
    const refreshInterval = setInterval(() => refresh(0), REFRESH_INTERVAL_MS);

    const shutdown = async (signal: string) => {
        logger.notice(`Arrêt du pont (${signal})`);
        clearInterval(reportTimer);
        clearInterval(refreshInterval);
        clearTimeout(refreshTimer);
        unsubscribe();
        await active.close();
        process.exit(0);
    };
    process.once("SIGTERM", () => void shutdown("SIGTERM"));
    process.once("SIGINT", () => void shutdown("SIGINT"));
}

main().catch(error => {
    if (error instanceof ConfigError) {
        console.error(`Configuration invalide : ${error.message}`);
    } else {
        console.error(error);
    }
    process.exit(1);
});
