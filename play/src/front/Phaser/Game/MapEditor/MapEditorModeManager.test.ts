import { describe, expect, it, vi } from "vitest";
import { WamFile, type EntityDataProperties } from "@workadventure/map-editor";
import { Deferred } from "@workadventure/shared-utils";
import { Subject } from "rxjs";
import type { EditMapCommandMessage } from "@workadventure/messages";
import type { GameScene } from "../GameScene";
import type { EntitiesManager } from "../GameMap/EntitiesManager";
import type { RoomConnection } from "../../../Connection/RoomConnection";
import type { GameMapFrontWrapper } from "../GameMap/GameMapFrontWrapper";
import type { AreaEditorTool } from "./Tools/AreaEditorTool";
import { UpdateAreaFrontCommand } from "./Commands/Area/UpdateAreaFrontCommand";
import { CreateEntityFrontCommand } from "./Commands/Entity/CreateEntityFrontCommand";
import { DeleteEntityFrontCommand } from "./Commands/Entity/DeleteEntityFrontCommand";
import { UpdateEntityFrontCommand } from "./Commands/Entity/UpdateEntityFrontCommand";
import { MapEditorModeManager } from "./MapEditorModeManager";
import type { FrontCommand } from "./Commands/FrontCommand";
import { VoidFrontCommand } from "./Commands/VoidFrontCommand";

vi.mock("../../../Stores/MapEditorStore", () => ({}));
vi.mock("../../../Stores/MenuStore", () => ({}));
vi.mock("../../../Connection/LocalUserStore", () => ({}));
vi.mock("../../../../i18n/i18n-svelte", async () => ({
    default: (await import("svelte/store")).readable({ mapEditor: { map: { editionFailed: () => "Rejected" } } }),
}));
vi.mock("../GameManager", () => ({}));
vi.mock("../../../Stores/PersonalDeskStore", () => ({}));
vi.mock("../../../Administration/AnalyticsClient", () => ({ analyticsClient: { trackAdminEvent: vi.fn() } }));
const { warn } = vi.hoisted(() => ({ warn: vi.fn() }));
vi.mock("../../../Stores/ErrorStore", () => ({ warningMessageStore: { addWarningMessage: warn } }));
vi.mock("./Tools/AreaEditorTool", () => ({}));
vi.mock("./Tools/FloorEditorTool", () => ({}));
vi.mock("./Tools/EntityEditorTool", () => ({}));
vi.mock("./Tools/WAMSettingsEditorTool", () => ({}));
vi.mock("./Tools/TrashEditorTool", () => ({}));
vi.mock("./Tools/ExplorerTool", () => ({}));
vi.mock("./Tools/CloseTool", () => ({}));

function setup(connection = {}, history: EditMapCommandMessage[] = []) {
    const manager: MapEditorModeManager = Object.create(MapEditorModeManager.prototype);
    const messages = new Subject<EditMapCommandMessage>();
    const handleIncomingCommandMessage = vi.fn<AreaEditorTool["handleIncomingCommandMessage"]>();
    const updateLastCommandIdProperty = vi.fn();
    Object.assign(manager, {
        editorTools: { AreaEditor: { handleIncomingCommandMessage, destroy: vi.fn() } },
        scene: { connection, getGameMap: () => ({ getWamFile: () => ({ updateLastCommandIdProperty }) }) },
        localCommandsHistory: [],
        pendingCommands: [],
        currentCommandIndex: -1,
        currentRunningCommand: Promise.resolve(),
        isReverting: Promise.resolve(),
    });

    const replay = manager.subscribeToRoomConnection(
        { editMapCommandMessageStream: messages.asObservable() } as RoomConnection,
        history,
    );
    async function receiveRemoteEdit() {
        messages.next({ id: "remote", editMapMessage: undefined });
        await vi.waitFor(() => expect(handleIncomingCommandMessage).toHaveBeenCalledOnce());
    }

    const sent: string[] = [];
    async function acknowledge() {
        for (const id of sent.splice(0)) messages.next({ id, editMapMessage: undefined });
        await vi.waitFor(() => expect(manager["pendingCommands"]).toHaveLength(0));
    }
    async function reject() {
        warn.mockClear();
        messages.next({
            id: sent.shift() ?? "",
            editMapMessage: { message: { $case: "errorCommandMessage", errorCommandMessage: { reason: "Rejected" } } },
        });
        await vi.waitFor(() => expect(warn).toHaveBeenCalledOnce());
    }

    let value = 0;
    function setValue(before: number, after: number): FrontCommand {
        const commandId = crypto.randomUUID();
        return {
            commandId,
            execute: () => {
                value = after;
                return Promise.resolve();
            },
            emitEvent: (_connection, id = commandId) => sent.push(id),
            getUndoCommand: () => setValue(after, before),
        };
    }
    const command = setValue(0, 1);
    return {
        manager,
        replay,
        messages,
        command,
        sent,
        updateLastCommandIdProperty,
        handleIncomingCommandMessage,
        receiveRemoteEdit,
        acknowledge,
        reject,
        setValue,
        value: () => value,
    };
}

describe("pending map editor commands", () => {
    it("queues live edits behind the entire room history while a tool is busy", async () => {
        const edit = (id: string): EditMapCommandMessage => ({ id, editMapMessage: undefined });
        const { messages, replay, handleIncomingCommandMessage } = setup({}, [edit("first"), edit("second")]);
        const busy = new Deferred<void>();
        const live = new Deferred<void>();
        const ready = vi.fn();
        const joined = replay.then(ready);
        handleIncomingCommandMessage
            .mockReturnValueOnce(busy.promise)
            .mockResolvedValueOnce(undefined)
            .mockReturnValueOnce(live.promise);
        await vi.waitFor(() => expect(handleIncomingCommandMessage).toHaveBeenCalledWith(edit("first")));
        messages.next(edit("during"));
        busy.resolve();
        await vi.waitFor(() => expect(handleIncomingCommandMessage).toHaveBeenCalledTimes(3));
        expect(ready).not.toHaveBeenCalled();
        live.resolve();
        await joined;
        messages.next(edit("after"));
        await vi.waitFor(() => expect(handleIncomingCommandMessage).toHaveBeenCalledTimes(4));
        expect(handleIncomingCommandMessage.mock.calls.map(([message]) => message.id)).toEqual([
            "first",
            "second",
            "during",
            "after",
        ]);
    });

    it("skips queued history and live edits when the scene closes during replay", async () => {
        const edit = (id: string): EditMapCommandMessage => ({ id, editMapMessage: undefined });
        const { manager, messages, replay, handleIncomingCommandMessage } = setup({}, [edit("first"), edit("second")]);
        const busy = new Deferred<void>();
        handleIncomingCommandMessage.mockReturnValueOnce(busy.promise);
        await vi.waitFor(() => expect(handleIncomingCommandMessage).toHaveBeenCalledOnce());
        messages.next(edit("queued"));
        manager.destroy();
        busy.resolve();
        await replay;
        expect(handleIncomingCommandMessage).toHaveBeenCalledOnce();
    });

    it("matches delayed acknowledgements by transmission without changing the history entry", async () => {
        const { manager, command, sent, acknowledge, updateLastCommandIdProperty, handleIncomingCommandMessage } =
            setup();
        await manager.executeCommand(command);
        await manager.undoCommand();
        await manager.redoCommand();
        const [original, , redo] = sent;
        expect(original).toBe(command.commandId);
        expect(new Set(sent).size).toBe(3);
        expect(updateLastCommandIdProperty).not.toHaveBeenCalled();
        await acknowledge();
        expect(updateLastCommandIdProperty).toHaveBeenLastCalledWith(redo);
        expect(handleIncomingCommandMessage).not.toHaveBeenCalled();
        expect(manager["localCommandsHistory"]).toEqual([command]);
    });

    it("records the server cursor when a remote command has its own local ID", async () => {
        const { manager, command, updateLastCommandIdProperty } = setup();
        await manager.executeLocalCommand(command, "remote");
        expect(updateLastCommandIdProperty).toHaveBeenCalledWith("remote");
    });

    it("keeps source links for redo while applying Matrix and file acknowledgements to the live area", async () => {
        const emitMapEditorModifyArea = vi.fn<RoomConnection["emitMapEditorModifyArea"]>();
        const { manager, messages, updateLastCommandIdProperty } = setup({ emitMapEditorModifyArea });
        const area = { id: "lobby", name: "Lobby", x: 0, y: 0, width: 32, height: 32, visible: true, properties: [] };
        const wam = new WamFile({
            version: "1.0.0",
            mapUrl: "http://play.test/map.tmj",
            entityCollections: [],
            entities: {},
            areas: [area],
        });
        const file = {
            type: "openFile" as const,
            id: "doc",
            name: "report.pdf",
            link: "source",
            newTab: false,
            hideUrl: false,
        };
        const chat = {
            type: "matrixRoomPropertyData" as const,
            id: "chat",
            displayName: "Lobby",
            shouldOpenAutomatically: false,
        };
        const command = new UpdateAreaFrontCommand(
            wam,
            { id: area.id, properties: [file, chat] },
            "attach",
            undefined,
            { handleAreaUpdate: vi.fn() } as unknown as AreaEditorTool,
            { recomputeAreasCollisionGrid: vi.fn() } as unknown as GameMapFrontWrapper,
        );
        const areas = wam.getGameMapAreas();
        async function confirm(index: number, copy: string) {
            const [id] = emitMapEditorModifyArea.mock.calls[index];
            messages.next({
                id,
                editMapMessage: {
                    message: {
                        $case: "modifyAreaMessage",
                        modifyAreaMessage: {
                            id: area.id,
                            modifyProperties: true,
                            modifyServerData: true,
                            properties: [
                                { ...file, link: copy },
                                { ...chat, serverData: { matrixRoomId: copy } },
                            ],
                        },
                    },
                },
            });
            await vi.waitFor(() => expect(updateLastCommandIdProperty).toHaveBeenLastCalledWith(id));
        }
        await manager.executeCommand(command);
        areas.updateArea({ id: area.id, properties: [{ ...file, newTab: true }, chat] });
        await confirm(0, "first");
        expect(areas.getArea(area.id)?.properties).toMatchObject([
            { link: "first", newTab: true },
            { serverData: { matrixRoomId: "first" } },
        ]);
        await manager.undoCommand();
        messages.next({ id: emitMapEditorModifyArea.mock.calls[1][0], editMapMessage: undefined });
        await vi.waitFor(() => expect(manager["pendingCommands"]).toHaveLength(0));
        expect(areas.getArea(area.id)?.properties).toEqual([]);
        await manager.redoCommand();
        expect(emitMapEditorModifyArea.mock.calls[2][1].properties).toEqual([file, chat]);
        await confirm(2, "second");
        expect(areas.getArea(area.id)?.properties).toMatchObject([
            { link: "second" },
            { serverData: { matrixRoomId: "second" } },
        ]);
    });

    it("does not wait for an acknowledgement when undo sends no command", async () => {
        const { manager, command, acknowledge, sent } = setup();
        vi.spyOn(command, "getUndoCommand").mockReturnValue(new VoidFrontCommand());
        await manager.executeCommand(command);
        await acknowledge();
        await manager.undoCommand();
        expect(sent).toEqual([]);
        expect(manager["pendingCommands"]).toHaveLength(0);
        expect(manager["currentCommandIndex"]).toBe(-1);
    });

    it("recreates the deleted instance with its original dimensions on undo and rejection", async () => {
        const emitMapEditorCreateEntity = vi.fn<RoomConnection["emitMapEditorCreateEntity"]>();
        const emitMapEditorDeleteEntity = vi.fn<RoomConnection["emitMapEditorDeleteEntity"]>();
        const { manager, sent, acknowledge, reject } = setup({ emitMapEditorCreateEntity, emitMapEditorDeleteEntity });
        const data = { x: 16, y: 32, prefabRef: { id: "chair", collectionName: "office" }, properties: [] };
        const wam = new WamFile({
            version: "1.0.0",
            mapUrl: "http://play.test/map.tmj",
            entityCollections: [],
            entities: { seat: data },
            areas: [],
        });
        const dimensions = { width: 48, height: 72 };
        const rendered = new Map([["seat", dimensions]]);
        const entities = {
            getEntities: () => rendered,
            deleteEntity: (id: string) => rendered.delete(id),
            addEntity: (id: string) => rendered.set(id, dimensions),
        } as unknown as EntitiesManager;
        emitMapEditorCreateEntity.mockImplementation((id) => {
            sent.push(id);
        });
        emitMapEditorDeleteEntity.mockImplementation((id) => {
            sent.push(id);
        });
        await manager.executeCommand(new DeleteEntityFrontCommand(wam, "seat", "delete", entities));
        await acknowledge();
        expect(wam.getGameMapEntities().getEntity("seat")).toBeUndefined();
        await manager.undoCommand();
        expect(emitMapEditorCreateEntity).toHaveBeenCalledWith(expect.any(String), "seat", data, dimensions);
        await acknowledge();
        await manager.redoCommand();
        await reject();
        expect(wam.getGameMapEntities().getEntity("seat")).toEqual(data);
        expect(rendered.get("seat")).toEqual(dimensions);
        expect(manager["pendingCommands"]).toHaveLength(0);
    });

    it("preserves later entity edits when the server acknowledges creation", async () => {
        const connection = { emitMapEditorCreateEntity: vi.fn() };
        const { manager, messages } = setup(connection);
        const wam = new WamFile({
            version: "1.0.0",
            mapUrl: "http://play.test/map.tmj",
            entityCollections: [],
            entities: {},
            areas: [],
        });
        const entities = { addEntity: vi.fn(), getEntities: () => new Map() } as unknown as EntitiesManager;
        Object.assign(manager, {
            scene: {
                connection,
                getGameMap: () => ({ getWamFile: () => wam }),
                getGameMapFrontWrapper: () => ({ getEntitiesManager: () => entities }),
            },
        });
        const audio = { type: "playAudio" as const, id: "sound", audioName: "music.mp3", audioLink: "source" };
        const prefabRef = { id: "desk", collectionName: "basic" };
        const dimensions = { width: 32, height: 32 };
        const command = new CreateEntityFrontCommand(
            wam,
            "desk",
            { x: 0, y: 0, prefabRef, properties: [audio] },
            "create",
            entities,
            dimensions,
        );
        await manager.executeCommand(command);
        const newer = { ...audio, audioLink: "newer" };
        wam.getGameMapEntities().updateEntity("desk", { properties: [newer] });
        messages.next({
            id: "create",
            editMapMessage: {
                message: {
                    $case: "createEntityMessage",
                    createEntityMessage: {
                        id: "desk",
                        x: 0,
                        y: 0,
                        ...dimensions,
                        prefabId: prefabRef.id,
                        collectionName: prefabRef.collectionName,
                        modifyServerData: true,
                        properties: [{ ...audio, audioLink: "copied" }],
                    },
                },
            },
        });
        await vi.waitFor(() => expect(wam.getLastCommandId()).toBe("create"));
        expect(wam.getGameMapEntities().getEntity("desk")?.properties).toEqual([newer]);
    });

    it("applies copied file links to the sender without replaying stale edits", async () => {
        const { manager, messages } = setup();
        const file = {
            type: "openFile" as const,
            id: "doc",
            name: "report.pdf",
            link: "original",
            newTab: false,
            hideUrl: false,
        };
        const audio = { type: "playAudio" as const, id: "sound", audioName: "music.mp3", audioLink: "old" };
        const entity: { properties: EntityDataProperties } = { properties: [file, audio] };
        const updateEntity = vi.fn((id: string, config: { properties: EntityDataProperties }) =>
            Object.assign(entity, config),
        );
        const entities = { getEntity: () => entity, updateEntity };
        const wam = { getGameMapEntities: () => entities, getWam: () => ({}) } as unknown as WamFile;
        const command = new UpdateEntityFrontCommand(
            wam,
            "desk",
            entity,
            "attach",
            undefined,
            { getEntities: () => new Map() } as unknown as EntitiesManager,
            {} as GameScene,
        );
        const emit = vi.spyOn(command, "emitEvent").mockImplementation(() => undefined);
        await manager.executeCommand(command);
        updateEntity("desk", {
            properties: [
                { ...file, newTab: true },
                { ...audio, audioLink: "newer" },
            ],
        });
        messages.next({
            id: "attach",
            editMapMessage: {
                message: {
                    $case: "modifyEntityMessage",
                    modifyEntityMessage: {
                        id: "desk",
                        x: 0,
                        y: 0,
                        width: 32,
                        height: 32,
                        modifyProperties: true,
                        properties: [
                            { ...file, link: "copied" },
                            { ...audio, audioLink: "copy" },
                        ],
                    },
                },
            },
        });
        await vi.waitFor(() => expect(manager["pendingCommands"]).toHaveLength(0));
        expect(entity.properties).toEqual([
            { ...file, newTab: true, link: "copied" },
            { ...audio, audioLink: "newer" },
        ]);
        expect(emit).toHaveBeenCalledOnce();
        await command.getUndoCommand().execute();
        await command.execute();
        expect(entity.properties).toEqual([file, audio]);
    });

    it("removes a rejected execute and restores its redo tail", async () => {
        const { manager, command, acknowledge, reject, setValue, value } = setup();
        await manager.executeCommand(command);
        await manager.undoCommand();
        await acknowledge();
        await manager.executeCommand(setValue(0, 2));
        await reject();
        expect(value()).toBe(0);
        expect(manager["currentCommandIndex"]).toBe(-1);
        expect(manager["localCommandsHistory"]).toEqual([command]);
        await manager.redoCommand();
        expect(value()).toBe(1);
    });

    it("keeps history retryable when local undo or redo fails before sending", async () => {
        const { manager, command, sent, acknowledge, value } = setup();
        await manager.executeCommand(command);
        await acknowledge();
        const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
        try {
            const undo = command.getUndoCommand();
            vi.spyOn(undo, "execute").mockRejectedValueOnce(new Error("Undo unavailable"));
            vi.spyOn(command, "getUndoCommand").mockReturnValueOnce(undo);
            await manager.undoCommand();
            expect(sent).toEqual([]);
            expect(value()).toBe(1);
            await manager.undoCommand();
            await acknowledge();
            expect(value()).toBe(0);

            vi.spyOn(command, "execute").mockRejectedValueOnce(new Error("Redo unavailable"));
            await manager.redoCommand();
            expect(sent).toEqual([]);
            expect(value()).toBe(0);
            await manager.redoCommand();
            await acknowledge();
            expect(value()).toBe(1);
            expect(log).toHaveBeenCalledTimes(2);
        } finally {
            log.mockRestore();
        }
    });

    it("restores the cursor after a rejected undo", async () => {
        const { manager, command, acknowledge, reject, value } = setup();
        await manager.executeCommand(command);
        await acknowledge();
        await manager.undoCommand();
        await reject();
        expect(value()).toBe(1);
        expect(manager["localCommandsHistory"]).toEqual([command]);
        expect(manager["currentCommandIndex"]).toBe(0);
        await manager.undoCommand();
        expect(value()).toBe(0);
    });

    it("keeps a rejected redo available to retry", async () => {
        const { manager, command, acknowledge, reject, value, sent, updateLastCommandIdProperty } = setup();
        await manager.executeCommand(command);
        await manager.undoCommand();
        await acknowledge();
        await manager.redoCommand();
        const rejected = sent[0];
        await reject();
        expect(updateLastCommandIdProperty).not.toHaveBeenCalledWith(rejected);
        expect(value()).toBe(0);
        expect(manager["currentCommandIndex"]).toBe(-1);
        expect(manager["localCommandsHistory"]).toEqual([command]);
        await manager.redoCommand();
        expect(sent[0]).not.toBe(rejected);
        await acknowledge();
        expect(value()).toBe(1);
    });

    it("rolls back pending execute and undo in reverse order", async () => {
        const { manager, command, receiveRemoteEdit, value } = setup();
        await manager.executeCommand(command);
        await manager.undoCommand();
        await receiveRemoteEdit();
        expect(value()).toBe(0);
        expect(manager["localCommandsHistory"]).toEqual([]);
        expect(manager["currentCommandIndex"]).toBe(-1);
    });
});
