/** Configuration lue dans les variables d'environnement. */

export interface Config {
    /** Adresse du tableau de bord (nginx), vue depuis le pont. */
    backendUrl: string;
    /** Jeton partagé avec le backend (`MATTER_BRIDGE_TOKEN`). */
    token: string;
    /** Port UDP Matter. */
    port: number;
    /** Nom du pont dans les applications (Alexa, Google Home, Maison). */
    name: string;
    /** Dossier des données persistantes (associations, identifiants). */
    storagePath: string;
}

export class ConfigError extends Error {}

export function loadConfig(env: Record<string, string | undefined> = process.env): Config {
    const get = (key: string) => env[key]?.trim() || undefined;

    const token = get("MATTER_BRIDGE_TOKEN");
    if (!token) {
        throw new ConfigError("MATTER_BRIDGE_TOKEN est obligatoire (même valeur que pour le backend)");
    }
    if (token.length < 32) {
        throw new ConfigError("MATTER_BRIDGE_TOKEN : au moins 32 caractères sont requis (ex. : openssl rand -hex 32)");
    }

    // Lancé hors Docker avec le `.env` du tableau de bord (`npm run start:local`),
    // le pont rejoint nginx sur le port publié de la machine.
    const backendUrl = (
        get("BACKEND_URL") ??
        get("MATTER_BACKEND_URL") ??
        `http://127.0.0.1:${get("HTTP_PORT") ?? "8080"}`
    ).replace(/\/+$/, "");
    let parsed: URL;
    try {
        parsed = new URL(backendUrl);
    } catch {
        throw new ConfigError(`BACKEND_URL invalide : ${backendUrl}`);
    }
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
        throw new ConfigError(`BACKEND_URL : http:// ou https:// attendu (${backendUrl})`);
    }

    const port = Number(get("MATTER_PORT") ?? "5540");
    if (!Number.isInteger(port) || port < 1 || port > 65_535) {
        throw new ConfigError(`MATTER_PORT invalide : ${get("MATTER_PORT")}`);
    }

    const name = get("MATTER_BRIDGE_NAME") ?? "Smart Home Dashboard";
    if (name.length > 32) {
        throw new ConfigError("MATTER_BRIDGE_NAME : 32 caractères maximum");
    }

    return { backendUrl, token, port, name, storagePath: get("MATTER_STORAGE_PATH") ?? ".matter" };
}
