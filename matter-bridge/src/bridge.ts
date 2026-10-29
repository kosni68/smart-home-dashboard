/**
 * Nœud Matter « pont » : un agrégateur dont chaque appareil correspond à un
 * équipement exposé du tableau de bord (ou à un mode de la maison).
 *
 * Les commandes des assistants ne modifient pas directement l'état présenté :
 * elles sont relayées au backend, et l'état affiché suit ensuite les retours
 * réels des modules (messages temps réel). Une commande refusée par le backend
 * est signalée en erreur à l'assistant.
 */

import { createHash } from "node:crypto";

import { Endpoint, Logger, ServerNode, VendorId } from "@matter/main";
import { BridgedDeviceBasicInformationServer } from "@matter/main/behaviors/bridged-device-basic-information";
import { OnOffServer } from "@matter/main/behaviors/on-off";
import { RelativeHumidityMeasurementServer } from "@matter/main/behaviors/relative-humidity-measurement";
import { TemperatureMeasurementServer } from "@matter/main/behaviors/temperature-measurement";
import { MovementDirection, MovementType, WindowCoveringServer } from "@matter/main/behaviors/window-covering";
import { OnOff } from "@matter/main/clusters/on-off";
import { WindowCovering } from "@matter/main/clusters/window-covering";
import { HumiditySensorDevice } from "@matter/main/devices/humidity-sensor";
import { OnOffPlugInUnitDevice } from "@matter/main/devices/on-off-plug-in-unit";
import { TemperatureSensorDevice } from "@matter/main/devices/temperature-sensor";
import { WindowCoveringDevice } from "@matter/main/devices/window-covering";
import { AggregatorEndpoint } from "@matter/main/endpoints/aggregator";

import type { BridgeReport } from "./backend.js";
import {
    type EndpointSpec,
    type MoveDirection,
    matterLabel,
    shutterPosition,
    structure,
    toLiftPercent100ths,
    toMeasured,
} from "./model.js";

const logger = Logger.get("pont");

/** Action demandée par un assistant sur un appareil du pont. */
export type Action =
    | { type: "on" }
    | { type: "off" }
    | { type: "move"; direction: MoveDirection; target?: number }
    | { type: "stop" };

/**
 * Traite une action (envoi au backend). Retourne `false` si l'état présenté
 * ne doit pas changer ; lève une erreur pour la signaler à l'assistant.
 */
export type ActionHandler = (endpointId: string, action: Action) => Promise<boolean>;

let handleAction: ActionHandler = () => Promise.reject(new Error("pont non initialisé"));

class DashboardOnOffServer extends OnOffServer.with(OnOff.Feature.Lighting) {
    override async on() {
        if (await handleAction(this.endpoint.id, { type: "on" })) {
            await super.on();
        }
    }

    override async off() {
        if (await handleAction(this.endpoint.id, { type: "off" })) {
            await super.off();
        }
    }

    override async toggle() {
        if (await handleAction(this.endpoint.id, { type: this.state.onOff ? "off" : "on" })) {
            await super.toggle();
        }
    }
}

const STOPPED = {
    global: WindowCovering.MovementStatus.Stopped,
    lift: WindowCovering.MovementStatus.Stopped,
    tilt: WindowCovering.MovementStatus.Stopped,
};

/**
 * Mouvement d'un volet. Exécuté par matter.js après la réponse à la commande :
 * en cas d'échec, l'état « en mouvement » est annulé.
 */
async function move(endpoint: Endpoint, type: MovementType, direction: MovementDirection, target?: number) {
    if (type !== MovementType.Lift) return;
    const to: MoveDirection =
        direction === MovementDirection.Open ? "open" : direction === MovementDirection.Close ? "close" : "position";
    try {
        await handleAction(endpoint.id, { type: "move", direction: to, target });
    } catch (error) {
        logger.warn(`Volet ${endpoint.id} : ${error instanceof Error ? error.message : String(error)}`);
        await endpoint.setStateOf("windowCovering", { operationalStatus: STOPPED });
    }
}

class DashboardLiftServer extends WindowCoveringServer.with(WindowCovering.Feature.Lift) {
    override handleMovement(type: MovementType, _reversed: boolean, direction: MovementDirection, target?: number) {
        return move(this.endpoint, type, direction, target);
    }

    override async handleStopMovement() {
        await handleAction(this.endpoint.id, { type: "stop" });
        return super.handleStopMovement();
    }
}

class DashboardPositionLiftServer extends WindowCoveringServer.with(
    WindowCovering.Feature.Lift,
    WindowCovering.Feature.PositionAwareLift,
) {
    override handleMovement(type: MovementType, _reversed: boolean, direction: MovementDirection, target?: number) {
        return move(this.endpoint, type, direction, target);
    }

    override async handleStopMovement() {
        await handleAction(this.endpoint.id, { type: "stop" });
        return super.handleStopMovement();
    }
}

const SwitchEndpoint = OnOffPlugInUnitDevice.with(BridgedDeviceBasicInformationServer, DashboardOnOffServer);
const LiftEndpoint = WindowCoveringDevice.with(BridgedDeviceBasicInformationServer, DashboardLiftServer);
const PositionLiftEndpoint = WindowCoveringDevice.with(BridgedDeviceBasicInformationServer, DashboardPositionLiftServer);
const TemperatureEndpoint = TemperatureSensorDevice.with(BridgedDeviceBasicInformationServer);
const HumidityEndpoint = HumiditySensorDevice.with(BridgedDeviceBasicInformationServer);

const PRODUCT_NAMES: Record<EndpointSpec["kind"], string> = {
    switch: "Prise",
    shutter: "Volet roulant",
    temperature: "Capteur de température",
    humidity: "Capteur d'humidité",
    mode: "Mode de la maison",
};

/** Identifiant unique et numéro de série (32 caractères), stables pour un même appareil. */
function identifiersOf(id: string) {
    const digest = createHash("sha256").update(id).digest("hex");
    return { uniqueId: digest.slice(0, 32), serialNumber: digest.slice(32) };
}

/** Version logicielle Matter (entier) : 1.2.3 → 10203. */
function versionNumber(version: string): number {
    const [major = 0, minor = 0, patch = 0] = version.split(".").map(part => Number.parseInt(part, 10) || 0);
    return major * 10_000 + minor * 100 + patch;
}

export interface Identity {
    uniqueId: string;
    serialNumber: string;
}

interface Managed {
    spec: EndpointSpec;
    structure: string;
    endpoint: Endpoint;
}

export class Bridge {
    readonly #server: ServerNode;
    readonly #aggregator: Endpoint;
    readonly #managed = new Map<string, Managed>();
    #queue: Promise<void> = Promise.resolve();

    private constructor(server: ServerNode, aggregator: Endpoint) {
        this.#server = server;
        this.#aggregator = aggregator;
    }

    static async create(options: { name: string; port: number; version: string; identity: Identity; onAction: ActionHandler }) {
        handleAction = options.onAction;
        const server = await ServerNode.create({
            id: "smart-home-dashboard",
            network: { port: options.port },
            productDescription: { name: options.name, deviceType: AggregatorEndpoint.deviceType },
            basicInformation: {
                vendorName: "Smart Home Dashboard",
                // Identifiants de test Matter : appareil non certifié.
                vendorId: VendorId(0xfff1),
                productId: 0x8000,
                productName: "Pont Matter",
                productLabel: "Pont Matter",
                nodeLabel: options.name,
                serialNumber: options.identity.serialNumber,
                uniqueId: options.identity.uniqueId,
                softwareVersion: versionNumber(options.version),
                softwareVersionString: options.version,
                hardwareVersion: 1,
                hardwareVersionString: "1",
            },
        });
        const aggregator = new Endpoint(AggregatorEndpoint, { id: "equipements" });
        await server.add(aggregator);
        return new Bridge(server, aggregator);
    }

    get server() {
        return this.#server;
    }

    spec(endpointId: string): EndpointSpec | undefined {
        return this.#managed.get(endpointId)?.spec;
    }

    get size() {
        return this.#managed.size;
    }

    /** Aligne les appareils présentés sur la liste voulue (appels sérialisés). */
    sync(specs: EndpointSpec[]): Promise<void> {
        const run = this.#queue.then(() => this.#sync(specs));
        this.#queue = run.catch(() => {});
        return run;
    }

    async #sync(specs: EndpointSpec[]) {
        const wanted = new Map(specs.map(s => [s.id, s]));
        for (const [id, managed] of this.#managed) {
            const next = wanted.get(id);
            if (next === undefined || structure(next) !== managed.structure) {
                this.#managed.delete(id);
                await managed.endpoint.delete();
                logger.info(`Appareil retiré : ${managed.spec.name}`);
            }
        }
        for (const spec of specs) {
            const managed = this.#managed.get(spec.id);
            if (managed === undefined) {
                const endpoint = build(spec);
                await this.#aggregator.add(endpoint);
                this.#managed.set(spec.id, { spec, structure: structure(spec), endpoint });
                logger.info(`Appareil ajouté : ${spec.name}`);
            } else if (JSON.stringify(managed.spec) !== JSON.stringify(spec)) {
                const previous = managed.spec;
                managed.spec = spec;
                await apply(managed.endpoint, spec, previous);
            }
        }
    }

    async start() {
        await this.#server.start();
    }

    async close() {
        await this.#server.close();
    }

    report(version: string): BridgeReport {
        const commissioning = this.#server.state.commissioning;
        return {
            version,
            commissioned: commissioning.commissioned,
            pairing: commissioning.commissioned
                ? null
                : { qr: commissioning.pairingCodes.qrPairingCode, manual: commissioning.pairingCodes.manualPairingCode },
            fabrics: Object.values(commissioning.fabrics).map(f => ({ vendor_id: f.rootVendorId, label: f.label })),
            endpoints: this.#managed.size,
        };
    }
}

function basicInformation(spec: EndpointSpec) {
    return {
        vendorName: "Smart Home Dashboard",
        productName: PRODUCT_NAMES[spec.kind],
        nodeLabel: matterLabel(spec.name),
        ...identifiersOf(spec.id),
        reachable: "reachable" in spec ? spec.reachable : true,
    };
}

function build(spec: EndpointSpec): Endpoint {
    const id = spec.id;
    const bridgedDeviceBasicInformation = basicInformation(spec);
    switch (spec.kind) {
        case "switch":
        case "mode":
            return new Endpoint(SwitchEndpoint, { id, bridgedDeviceBasicInformation, onOff: { onOff: spec.on ?? false } });
        case "shutter": {
            const windowCovering = {
                type: WindowCovering.WindowCoveringType.RollershadeExterior,
                endProductType: WindowCovering.EndProductType.RollerShutter,
            };
            if (!spec.capabilities.position) {
                return new Endpoint(LiftEndpoint, { id, bridgedDeviceBasicInformation, windowCovering });
            }
            const reported = shutterPosition(spec);
            const position = reported === null ? null : toLiftPercent100ths(reported);
            return new Endpoint(PositionLiftEndpoint, {
                id,
                bridgedDeviceBasicInformation,
                windowCovering: {
                    ...windowCovering,
                    currentPositionLiftPercent100ths: position,
                    targetPositionLiftPercent100ths: position,
                },
            });
        }
        case "temperature":
            return new Endpoint(TemperatureEndpoint, {
                id,
                bridgedDeviceBasicInformation,
                temperatureMeasurement: { measuredValue: toMeasured(spec.value), minMeasuredValue: null, maxMeasuredValue: null },
            });
        case "humidity":
            return new Endpoint(HumidityEndpoint, {
                id,
                bridgedDeviceBasicInformation,
                relativeHumidityMeasurement: { measuredValue: toMeasured(spec.value), minMeasuredValue: 0, maxMeasuredValue: 10_000 },
            });
    }
}

/** Met à jour l'état présenté d'un appareil existant. */
async function apply(endpoint: Endpoint, spec: EndpointSpec, previous: EndpointSpec) {
    if (spec.name !== previous.name) {
        await endpoint.setStateOf(BridgedDeviceBasicInformationServer, { nodeLabel: matterLabel(spec.name) });
    }
    switch (spec.kind) {
        case "switch":
        case "mode":
            if (spec.on !== null) {
                await endpoint.setStateOf(DashboardOnOffServer, { onOff: spec.on });
            }
            return;
        case "shutter": {
            const moving =
                spec.state === "opening"
                    ? WindowCovering.MovementStatus.Opening
                    : spec.state === "closing"
                      ? WindowCovering.MovementStatus.Closing
                      : WindowCovering.MovementStatus.Stopped;
            const operationalStatus = { global: moving, lift: moving, tilt: WindowCovering.MovementStatus.Stopped };
            const position = shutterPosition(spec);
            if (!spec.capabilities.position || position === null) {
                await endpoint.setStateOf("windowCovering", { operationalStatus });
                return;
            }
            const percent100ths = toLiftPercent100ths(position);
            await endpoint.setStateOf(DashboardPositionLiftServer, {
                operationalStatus,
                currentPositionLiftPercent100ths: percent100ths,
                // À l'arrêt, la cible rejoint la position réelle.
                ...(moving === WindowCovering.MovementStatus.Stopped ? { targetPositionLiftPercent100ths: percent100ths } : {}),
            });
            return;
        }
        case "temperature":
            await endpoint.setStateOf(BridgedDeviceBasicInformationServer, { reachable: spec.reachable });
            await endpoint.setStateOf(TemperatureMeasurementServer, { measuredValue: toMeasured(spec.value) });
            return;
        case "humidity":
            await endpoint.setStateOf(BridgedDeviceBasicInformationServer, { reachable: spec.reachable });
            await endpoint.setStateOf(RelativeHumidityMeasurementServer, { measuredValue: toMeasured(spec.value) });
            return;
    }
}
