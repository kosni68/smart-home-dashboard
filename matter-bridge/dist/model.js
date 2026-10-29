/**
 * Équipements exposés par le backend et leur traduction en appareils Matter.
 * Fonctions pures, sans dépendance à matter.js, testées séparément.
 */
export const HOUSE_MODES = ["home", "away", "vacation"];
export const MODE_NAMES = {
    home: "Mode présent",
    away: "Mode absent",
    vacation: "Mode vacances",
};
/** Longueur maximale des libellés Matter (`nodeLabel`, `productName`...). */
const MAX_LABEL = 32;
/** Libellé Matter : 32 caractères au plus, sans couper un caractère. */
export function matterLabel(name) {
    const chars = Array.from(name.trim());
    return chars.length <= MAX_LABEL ? chars.join("") : chars.slice(0, MAX_LABEL).join("").trimEnd();
}
/** Identifiant stable d'appareil Matter (persisté par matter.js, sans point). */
export function endpointId(kind, deviceId) {
    return `${kind}-${deviceId.replace(/-/g, "")}`;
}
/** Appareils Matter à présenter pour une liste d'équipements. */
export function plan(snapshot) {
    const specs = [];
    for (const d of snapshot.devices) {
        switch (d.kind) {
            case "switch":
                specs.push({ id: endpointId("switch", d.id), kind: "switch", deviceId: d.id, name: matterLabel(d.name), on: d.on });
                break;
            case "shutter":
                specs.push({
                    id: endpointId("shutter", d.id),
                    kind: "shutter",
                    deviceId: d.id,
                    name: matterLabel(d.name),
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
                        reachable: d.reachable,
                    });
                }
                if (d.humidity !== null) {
                    specs.push({
                        id: endpointId("humidity", d.id),
                        kind: "humidity",
                        deviceId: d.id,
                        name: matterLabel(`Humidité ${d.name}`),
                        value: d.humidity,
                        reachable: d.reachable,
                    });
                }
                break;
        }
    }
    if (snapshot.expose_house_modes) {
        for (const mode of HOUSE_MODES) {
            specs.push({ id: `mode-${mode}`, kind: "mode", mode, name: MODE_NAMES[mode], on: snapshot.house_mode === mode });
        }
    }
    return specs;
}
/**
 * Ce qui impose de recréer l'appareil Matter lorsqu'il change (type,
 * capacités) ; le reste (nom, état, mesures) est mis à jour sur place, ce qui
 * conserve la pièce choisie dans l'application de l'assistant.
 */
export function structure(spec) {
    return JSON.stringify([spec.kind, spec.kind === "shutter" ? spec.capabilities : null]);
}
// ---------------------------------------------------------------------------
// Conversions d'unités
// ---------------------------------------------------------------------------
/**
 * Position du tableau de bord (100 = ouvert) vers Matter (centièmes de
 * pourcent de fermeture : 0 = ouvert, 10 000 = fermé).
 */
export function toLiftPercent100ths(position) {
    const clamped = Math.min(100, Math.max(0, position));
    return Math.round((100 - clamped) * 100);
}
export function fromLiftPercent100ths(percent100ths) {
    const clamped = Math.min(10_000, Math.max(0, percent100ths));
    return Math.round(100 - clamped / 100);
}
/** Position connue d'un volet, déduite de son état s'il est en fin de course. */
export function shutterPosition(shutter) {
    if (shutter.position !== null)
        return shutter.position;
    if (shutter.state === "open")
        return 100;
    if (shutter.state === "closed")
        return 0;
    return null;
}
/** Mesure Matter : entier en centièmes (°C ou % d'humidité relative). */
export function toMeasured(value) {
    return value === null || !Number.isFinite(value) ? null : Math.round(value * 100);
}
/**
 * Commande à envoyer pour un mouvement demandé par l'assistant. Les
 * positions extrêmes utilisent l'ouverture ou la fermeture complète quand le
 * volet les connaît (fin de course du moteur plutôt qu'une position calculée).
 */
export function shutterCommand(caps, direction, targetPercent100ths) {
    if (targetPercent100ths !== undefined) {
        const position = fromLiftPercent100ths(targetPercent100ths);
        if (position >= 100 && caps.open)
            return { command: "open" };
        if (position <= 0 && caps.close)
            return { command: "close" };
        if (caps.position)
            return { command: "set_position", value: position };
        direction = position >= 50 ? "open" : "close";
    }
    if (direction === "open" && caps.open)
        return { command: "open" };
    if (direction === "close" && caps.close)
        return { command: "close" };
    return null;
}
//# sourceMappingURL=model.js.map