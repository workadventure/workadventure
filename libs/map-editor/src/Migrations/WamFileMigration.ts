import type { AreaDataProperty } from "../types";
import { WAMFileFormat } from "../types";

const latestVersion = "2.1.0";

function isRecord(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}

// Only the nested moderator tag needs to move before Zod strips unknown config fields.
function migrateJitsiTag(property: unknown): unknown {
    if (!isRecord(property) || property.type !== "jitsiRoomProperty" || !isRecord(property.jitsiRoomConfig)) {
        return property;
    }
    const { jitsiRoomAdminTag, ...jitsiRoomConfig } = property.jitsiRoomConfig;
    return jitsiRoomAdminTag == null ? property : { ...property, jitsiRoomConfig, jitsiRoomAdminTag };
}

function migrateLegacyArea(area: unknown): unknown {
    if (!isRecord(area) || !Array.isArray(area.properties)) return area;
    return { ...area, properties: area.properties.map(migrateJitsiTag) };
}

function addMeetingLock(properties: AreaDataProperty[]): void {
    if (properties.some((property) => property.type === "lockableAreaPropertyData")) return;
    const parent =
        properties.find((property) => property.type === "livekitRoomProperty") ??
        properties.find((property) => property.type === "jitsiRoomProperty") ??
        properties.find((property) => property.type === "speakerMegaphone");
    if (!parent) return;

    const usedIds = new Set(properties.map((property) => property.id));
    const base = `${parent.id}-lock`;
    let id = base;
    for (let suffix = 2; usedIds.has(id); suffix++) {
        id = `${base}-${suffix}`;
    }
    properties.push({ id, type: "lockableAreaPropertyData" });
}

class WamFileMigration {
    public migrate(input: unknown): WAMFileFormat {
        if (!isRecord(input)) return WAMFileFormat.parse(input);
        const version = input.version ?? "1.0.0";
        if (version !== "1.0.0" && version !== "2.0.0") return WAMFileFormat.parse(input);

        // Preserve invalid values for the schema to report at their original paths.
        const areas =
            version === "1.0.0" && Array.isArray(input.areas) ? input.areas.map(migrateLegacyArea) : input.areas;
        const map = WAMFileFormat.parse({ ...input, version: latestVersion, areas });
        for (const area of map.areas) addMeetingLock(area.properties);
        return map;
    }

    public getLatestVersion(): string {
        return latestVersion;
    }
}

export const wamFileMigration = new WamFileMigration();
