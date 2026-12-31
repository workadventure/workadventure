import { WAMVersionHash } from "@workadventure/map-editor/src/WAMVersionHash";
import { expect, it, vi } from "vitest";
import { DiskFileSystem } from "../../Upload/DiskFileSystem";
import { MapListService } from "../MapListService";
import { WebHookService } from "../WebHookService";

vi.mock("../../Enum/EnvironmentVariable", () => ({
    MAX_SIMULTANEOUS_FS_READS: 1,
    USE_DOMAIN_NAME_IN_PATH: false,
}));

const paths = ["office/main.wam", "office.wam", "Ｍ.wam", "🌍.wam"];

it.each([
    { source: "bucket listing", keys: [...paths].sort((a, b) => Buffer.from(a).compare(Buffer.from(b))) },
    { source: "incremental cache update", keys: [...paths].reverse() },
])("preserves directory order for the default exit after a $source", async ({ keys }) => {
    const disk = new DiskFileSystem(".");
    const maps = Object.fromEntries(keys.map((key) => [key, { mapUrl: key + ".tmj" }]));
    vi.spyOn(disk, "readFileAsString").mockResolvedValue(JSON.stringify({ version: WAMVersionHash, maps }));
    const service = new MapListService(disk, new WebHookService(undefined));

    const result = await service.readCacheFile("play.test");

    expect(Object.keys(result.maps)).toEqual(paths);
    expect(result.maps).toEqual(maps);
});
