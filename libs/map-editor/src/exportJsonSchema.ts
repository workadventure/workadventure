import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";
import { zodToJsonSchema } from "zod-to-json-schema";
import { EntityCollection, WAMFileFormat } from "./types";
import { wamFileMigration } from "./Migrations/WamFileMigration";
import { entitiesFileMigration } from "./Migrations/EntitiesFileMigration";

function exportJsonSchema(schema: Parameters<typeof zodToJsonSchema>[0], name: string, file: string) {
    const filePath = fileURLToPath(new URL(`../../../docs/schema/${file}`, import.meta.url));
    fs.mkdirSync(path.dirname(filePath), { recursive: true });
    fs.writeFileSync(filePath, JSON.stringify(zodToJsonSchema(schema, { name }), null, 2));
}

exportJsonSchema(WAMFileFormat, "WAMFileFormat", `${wamFileMigration.getLatestVersion()}/wam.json`);
exportJsonSchema(
    EntityCollection,
    "EntityCollection",
    `entity-collection/${entitiesFileMigration.getLatestVersion()}/entity-collection.json`,
);
