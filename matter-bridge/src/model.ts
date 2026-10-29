/**
 * Équipements exposés par le backend et leur traduction en appareils Matter.
 * Fonctions pures, sans dépendance à matter.js, testées séparément.
 */

export type HouseMode = "home" | "away" | "vacation";

export type ShutterState = "open" | "closed" | "opening" | "closing" | "stopped";

export interface ShutterCapabilities {
    open: boolean;
    close: boolean;
    stop: boolean;
    position: boolean;
}

interface DeviceBase {
    id: string;
    name: string;
}

export interface SwitchDevice extends DeviceBase {
    kind: "switch";
    on: boolean | null;
}

export interface ShutterDevice extends DeviceBase {
    kind: "shutter";
    capabilities: ShutterCapabilities;
    /** 0 (fermé) à 100 (ouvert). */
    position: number | null;
    state: ShutterState | null;
}

export interface SensorDevice extends DeviceBase {
    kind: "sensor";
    reachable: boolean;
    temperature: number | null;
    humidity: number | null;
}

export type BridgeDevice = SwitchDevice | ShutterDevice | SensorDevice;

/** Réponse de `GET /api/bridge/snapshot`. */
export interface Snapshot {
    house_mode: HouseMode;
    expose_house_modes: boolean;
    devices: BridgeDevice[];
}

export const HOUSE_MODES: readonly HouseMode[] = ["home", "away", "vacation"];

export const MODE_NAMES: Record<HouseMode, string> = {
    home: "Mode présent",
    away: "Mode absent",
    vacation: "Mode vacances",
};

/** Appareil Matter présenté par le pont. */
export type EndpointSpec = { id: string; name: string; reachable: boolean } & (
    | { kind: "switch"; deviceId: string; on: boolean | null }
    | {
          kind: "shutter";
          deviceId: string;
          capabilities: ShutterCapabilities;
          position: number | null;
          state: ShutterState | null;
      }
    | { kind: "temperature" | "humidity"; deviceId: string; value: number | null }
    | { kind: "mode"; mode: HouseMode; on: boolean }
);

/** Longueur maximale des libellés Matter (`nodeLabel`, `productName`...). */
const MAX_LABEL = 32;

/** Libellé Matter : 32 caractères au plus, sans couper un caractère. */
export function matterLabel(name: string): string {
    const chars = Array.from(name.trim());
    return chars.length <= MAX_LABEL ? chars.join("") : chars.slice(0, MAX_LABEL).join("").trimEnd();
}

/** Identifiant stable d'appareil Matter (persisté par matter.js, sans point). */
export function endpointId(kind: string, deviceId: string): string {
    return `${kind}-${deviceId.replace(/-/g, "")}`;
}

/**
 * Appareils Matter à présenter pour une liste d'équipements. Tableau de bord
 * injoignable (`online` faux) : tous sont signalés hors ligne aux assistants.
 */
export function plan(snapshot: Snapshot, online = true): EndpointSpec[] {
    const specs: EndpointSpec[] = [];
    for (const d of snapshot.devices) {
        switch (d.kind) {
            case "switch":
                specs.push({
                    id: endpointId("switch", d.id),
                    kind: "switch",
                    deviceId: d.id,
                    name: matterLabel(d.name),
                    reachable: online,
                    on: d.on,
                });
                break;
            case "shutter":
                specs.push({
                    id: endpointId("shutter", d.id),
                    kind: "shutter",
                    deviceId: d.id,
                    name: matterLabel(d.name),
                    reachable: online,
                    capabilities: d.capabilities,
                    position: d.position,
                    state: d.state,
                });
                break;
            case "sensor":
                // Seules les mesures déjà reçues sont présentées : un capteur
                // d'humidité vide resterait affiché à 0 % dans l'application.
                if (d.temperature !== null) {
                    specs.push({
                        id: endpointId("temperature", d.id),
                        kind: "temperature",
                        deviceId: d.id,
                        name: matterLabel(d.name),
                        value: d.temperature,
                        reachable: online && d.reachable,
                    });
                }
                if (d.humidity !== null) {
                    specs.push({
                        id: endpointId("humidity", d.id),
                        kind: "humidity",
                        deviceId: d.id,
                        name: matterLabel(`Humidité ${d.name}`),
                        value: d.humidity,
                        reachable: online && d.reachable,
                    });
                }
                break;
        }
    }
    if (snapshot.expose_house_modes) {
        for (const mode of HOUSE_MODES) {
            specs.push({
                id: `mode-${mode}`,
                kind: "mode",
                mode,
                name: MODE_NAMES[mode],
                reachable: online,
                on: snapshot.house_mode === mode,
            });
        }
    }
    return specs;
}

/**
 * Ce qui impose de recréer l'appareil Matter lorsqu'il change (type,
 * capacités) ; le reste (nom, état, mesures) est mis à jour sur place, ce qui
 * conserve la pièce choisie dans l'application de l'assistant.
 */
export function structure(spec: EndpointSpec): string {
    return JSON.stringify([spec.kind, spec.kind === "shutter" ? spec.capabilities : null]);
}

// ---------------------------------------------------------------------------
// Conversions d'unités
// ---------------------------------------------------------------------------

/**
 * Position du tableau de bord (100 = ouvert) vers Matter (centièmes de
 * pourcent de fermeture : 0 = ouvert, 10 000 = fermé).
 */
export function toLiftPercent100ths(position: number): number {
    const clamped = Math.min(100, Math.max(0, position));
    return Math.round((100 - clamped) * 100);
}

export function fromLiftPercent100ths(percent100ths: number): number {
    const clamped = Math.min(10_000, Math.max(0, percent100ths));
    return Math.round(100 - clamped / 100);
}

/** Position connue d'un volet, déduite de son état s'il est en fin de course. */
export function shutterPosition(shutter: { position: number | null; state: ShutterState | null }): number | null {
    if (shutter.position !== null) return shutter.position;
    if (shutter.state === "open") return 100;
    if (shutter.state === "closed") return 0;
    return null;
}

/** Mesure Matter : entier en centièmes (°C ou % d'humidité relative). */
export function toMeasured(value: number | null): number | null {
    return value === null || !Number.isFinite(value) ? null : Math.round(value * 100);
}

export type ShutterCommand = { command: "open" | "close" | "stop" } | { command: "set_position"; value: number };

export type MoveDirection = "open" | "close" | "position";

/**
 * Commande à envoyer pour un mouvement demandé par l'assistant. Les
 * positions extrêmes utilisent l'ouverture ou la fermeture complète quand le
 * volet les connaît (fin de course du moteur plutôt qu'une position calculée).
 */
export function shutterCommand(
    caps: ShutterCapabilities,
    direction: MoveDirection,
    targetPercent100ths?: number,
): ShutterCommand | null {
    if (targetPercent100ths !== undefined) {
        const position = fromLiftPercent100ths(targetPercent100ths);
        if (position >= 100 && caps.open) return { command: "open" };
        if (position <= 0 && caps.close) return { command: "close" };
        if (caps.position) return { command: "set_position", value: position };
        direction = position >= 50 ? "open" : "close";
    }
    if (direction === "open" && caps.open) return { command: "open" };
    if (direction === "close" && caps.close) return { command: "close" };
    return null;
}
