import { z } from "zod";
import type { Express } from "express";
import type { MapValidation } from "@workadventure/map-editor/src/GameMap/MapValidator";
import { MapValidator } from "@workadventure/map-editor/src/GameMap/MapValidator";
import { isDownloadError, mapFetcher } from "@workadventure/map-editor/src/MapFetcher";
import { LocalUrlError } from "@workadventure/map-editor/src/LocalUrlError";
import { passportAuthenticator } from "../Services/Authentication";
import { validateQuery } from "./ValidateQuery";

function mapError(message: string, type: "error" | "warning" = "error", details = ""): MapValidation {
    return { ok: false, error: { map: [{ type, message, details }] } };
}

async function validateMap(raw: string): Promise<MapValidation> {
    const controller = new AbortController();
    let timer: NodeJS.Timeout | undefined;
    const deadline = new Promise<MapValidation>((resolve) => {
        timer = setTimeout(() => {
            resolve(mapError("Map validation timed out."));
            controller.abort();
        }, 30_000);
    });
    try {
        return await Promise.race([deadline, inspectMap(raw, controller.signal)]);
    } finally {
        clearTimeout(timer);
    }
}

async function inspectMap(raw: string, signal: AbortSignal): Promise<MapValidation> {
    const url = URL.parse(raw);
    if (!url || !["http:", "https:"].includes(url.protocol) || url.username || url.password) {
        return mapError("Invalid map URL.");
    }

    let data: string;
    try {
        data = await mapFetcher.fetchPublicMapText(url.href, signal);
    } catch (error) {
        if (error instanceof LocalUrlError) {
            return mapError("Unable to validate map: Cannot access local URL.", "warning", error.message);
        }
        if (isDownloadError(error)) {
            return mapError("Unable to load the map.");
        }
        throw error;
    }

    const validator = new MapValidator("info", {
        fileExists: (path) => mapFetcher.publicAssetExists(url, path, signal),
    });
    return validator.validateStringMap(data);
}

export class ValidatorController {
    constructor(app: Express) {
        app.get("/validate", passportAuthenticator, (req, res, next) => {
            const data = validateQuery(req, res, z.object({ mapUrl: z.string().min(1) }));
            if (!data) {
                return;
            }
            validateMap(data.mapUrl)
                .then((result) => {
                    if (result.ok) {
                        res.status(200).json({ ok: true });
                    } else {
                        res.status(400).json(result);
                    }
                })
                .catch(next);
        });
    }
}
