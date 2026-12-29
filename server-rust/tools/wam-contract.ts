// Generate the editor's upload diagnostics and the document that PATCH sees after migration.
import { deepStrictEqual } from "node:assert";
import { generateErrorMessage } from "zod-error";
import { wamFileMigration } from "../../libs/map-editor/src/Migrations/WamFileMigration";
import {
    AreaData,
    AreaDataProperty,
    CollectionUrl,
    EntityDataProperty,
    EntityPrefabRef,
    JitsiRoomConfigData,
    LivekitRoomConfigData,
    MatrixRoomPropertyData,
    MegaphoneRecordingSettings,
    MegaphoneSettings,
    RecordingSettings,
    WAMEntityData,
    WAMFileFormat,
    WAMMetadata,
    WAMSettings,
} from "../../libs/map-editor/src/types";

type Fields = Record<string, unknown>;
const base = { version: "2.1.0", mapUrl: "./map.tmj", areas: [], entities: {}, entityCollections: [] };
const area = { id: "a", name: "Office", x: 0, y: 0, width: 1, height: 2, visible: true, properties: [] };
const entity = { x: 0, y: 0, prefabRef: { id: "chair", collectionName: "office" } };
const probes = [undefined, null, false, true, -1, 0, 0.5, 1, 100, 101, "", "x", [], ["tag"], [null, 1], {}];

function compare(input: unknown) {
    // Omitted properties must be absent before the editor parses them.
    const document: unknown = JSON.parse(JSON.stringify(input));
    try {
        const patch = wamFileMigration.migrate(structuredClone(document));
        deepStrictEqual(wamFileMigration.migrate(patch), patch);
        patch.vendor ||= {};
        patch.metadata ||= {};
        process.stdout.write(JSON.stringify({ document, patch }) + "\n");
    } catch (error) {
        if (!(error instanceof Error && "issues" in error && Array.isArray(error.issues))) throw error;
        process.stdout.write(JSON.stringify({ document, error: generateErrorMessage(error.issues) }) + "\n");
    }
}

function vary(shape: object, seed: Fields, wrap: (value: Fields) => Fields) {
    compare(wrap(seed));
    // Multiple errors exercise the order and full paths returned by the upload API.
    for (const value of [null, {}, [0, null]]) {
        const fields: Fields = Object.fromEntries(Object.keys(shape).map((key) => [key, value]));
        if ("type" in seed) fields.type = seed.type;
        compare(wrap(fields));
    }
    for (const key of Object.keys(shape)) {
        for (const value of probes) compare(wrap({ ...seed, [key]: value }));
    }
}

const inArea = (value: Fields) => ({ ...base, areas: [value] });
const inEntity = (value: Fields) => ({ ...base, entities: { desk: value } });
const megaphone = (value: Fields) => ({ ...base, settings: { megaphone: { enabled: true, ...value } } });

for (const root of [null, false, 1, "map", []]) compare(root);
vary(WAMFileFormat.shape, base, (value) => value);
vary(WAMMetadata.shape, {}, (metadata) => ({ ...base, metadata }));
vary(WAMSettings.shape, {}, (settings) => ({ ...base, settings }));
vary(MegaphoneSettings.shape, { enabled: true }, (value) => ({ ...base, settings: { megaphone: value } }));
vary(MegaphoneRecordingSettings.shape, { enabled: true }, (recording) => megaphone({ recording }));
vary(RecordingSettings.shape, {}, (recording) => ({ ...base, settings: { recording } }));
vary(CollectionUrl.shape, { url: "items.json", type: "file" }, (value) => ({ ...base, entityCollections: [value] }));
vary(AreaData.shape, area, inArea);
vary(WAMEntityData.shape, entity, inEntity);
vary(EntityPrefabRef.shape, entity.prefabRef, (prefabRef) => inEntity({ ...entity, prefabRef }));
compare({ ...base, entities: { "desk.east": {}, "2": {}, "0": {}, "01": {}, "": {} } });

const required: Record<string, Fields> = {
    exit: { url: "exit", areaName: "Lobby" },
    jitsiRoomProperty: { roomName: "Meet", jitsiRoomConfig: {} },
    livekitRoomProperty: { roomName: "Meet" },
    playAudio: { audioLink: "audio.mp3" },
    openFile: { name: null },
    speakerMegaphone: { name: "stage" },
    listenerMegaphone: { speakerZoneName: "stage" },
    personalAreaPropertyData: { ownerId: null, accessClaimMode: "dynamic" },
    extensionModule: { subtype: "custom" },
    matrixRoomPropertyData: { displayName: "Lobby", shouldOpenAutomatically: false },
    tooltipPropertyData: { content: "Tip" },
};

for (const [schema, wrap] of [
    [AreaDataProperty, (p: Fields) => inArea({ ...area, properties: [p] })],
    [EntityDataProperty, (p: Fields) => inEntity({ ...entity, properties: [p] })],
] as const) {
    for (const option of schema.options) {
        const type = option.shape.type.value;
        const property = { id: "p", type, ...required[type] };
        option.parse(property);
        vary(option.shape, property, wrap);
        if (type === "jitsiRoomProperty") {
            vary(JitsiRoomConfigData.shape, {}, (jitsiRoomConfig) => wrap({ ...property, jitsiRoomConfig }));
        } else if (type === "livekitRoomProperty") {
            const config = { startWithAudioMuted: true, startWithVideoMuted: false };
            vary(LivekitRoomConfigData.unwrap().shape, config, (livekitRoomConfig) =>
                wrap({ ...property, livekitRoomConfig }),
            );
        } else if (type === "matrixRoomPropertyData") {
            vary(MatrixRoomPropertyData.shape.serverData.unwrap().shape, {}, (serverData) =>
                wrap({ ...property, serverData }),
            );
        }
    }
}

for (const version of [undefined, "1.0.0", "2.0.0"]) {
    for (const malformed of [null, 42, "invalid", {}, [null], [false]]) {
        compare({ ...base, version, areas: malformed });
        compare({ ...inArea({ ...area, properties: malformed }), version });
    }
    const jitsiRoomConfig = version === "2.0.0" ? {} : { jitsiRoomAdminTag: "host" };
    const properties = [
        { id: "m", type: "jitsiRoomProperty", roomName: "Meet", jitsiRoomConfig },
        { id: "m-lock", type: "silent" },
    ];
    compare({ ...inArea({ ...area, properties }), version });
    if (version !== "2.0.0") {
        const legacy = { ...properties[0], jitsiRoomConfig: { jitsiRoomAdminTag: null } };
        compare({ ...inArea({ ...area, properties: [legacy] }), version });
        const partial = { ...properties[0], jitsiRoomAdminTag: "other" };
        compare({
            ...inArea({ ...area, properties: [partial, { id: "m-lock", type: "lockableAreaPropertyData" }] }),
            version,
        });
    }
}
