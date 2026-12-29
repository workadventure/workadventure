import { setImmediate } from "node:timers/promises";
import { EventEmitter, once } from "node:events";
import { PassThrough } from "node:stream";
import type { ServerWritableStream } from "@grpc/grpc-js";
import { Client, Metadata, Server, ServerCredentials, credentials, status } from "@grpc/grpc-js";
import type { VariableRequest } from "@workadventure/messages";
import { RoomManagerClient, RoomManagerService } from "@workadventure/messages/src/ts-proto-generated/services";
import { RoomApiService } from "@workadventure/messages/src/ts-proto-generated/room-api";
import { beforeEach, expect, it, vi } from "vitest";
import { roomApiService, roomManagerService } from "@workadventure/messages/src/VariableStream";
import { GuardError } from "../../src/room-api/types/GuardError";
import RoomApiServer from "../../src/room-api/RoomApiServer";

const { getClient, guard } = vi.hoisted(() => ({ getClient: vi.fn(), guard: vi.fn() }));
vi.mock("../../src/room-api/guards/AuthenticationGuard", () => ({ default: guard }));
vi.mock("../../src/pusher/services/ApiClientRepository", () => ({ apiClientRepository: { getClient } }));
vi.mock("../../src/pusher/enums/EnvironmentVariable", () => ({ GRPC_MAX_MESSAGE_SIZE: 1024 }));

function bind(server: Server): Promise<string> {
    return new Promise((resolve, reject) => {
        server.bindAsync("127.0.0.1:0", ServerCredentials.createInsecure(), (error, port) => {
            if (error) reject(error);
            else resolve(`127.0.0.1:${port}`);
        });
    });
}

const subscribe = vi.fn<(call: ServerWritableStream<VariableRequest, unknown>) => void>();
let client: Client;

beforeEach(async () => {
    const back = new Server();
    const proxy = new Server();
    back.addService(
        { listenVariable: roomManagerService.listenVariable, listenEvent: roomManagerService.listenEvent },
        { listenVariable: subscribe, listenEvent: subscribe },
    );
    proxy.addService(roomApiService, RoomApiServer);
    const upstream = new RoomManagerClient(await bind(back), credentials.createInsecure());
    client = new Client(await bind(proxy), credentials.createInsecure());
    getClient.mockReset().mockResolvedValue(upstream);
    guard.mockReset().mockResolvedValue(undefined);
    subscribe.mockReset();
    return () => {
        client.close();
        upstream.close();
        proxy.forceShutdown();
        back.forceShutdown();
    };
});

type Subscription = "listenVariable" | "listenToEvent";

function listen(name: Subscription) {
    const method = RoomApiService[name];
    return client.makeServerStreamRequest(
        method.path,
        method.requestSerialize,
        (bytes) => bytes,
        { room: "room", name: "score" },
        { deadline: Date.now() + 3000 },
    );
}

async function collect(name: Subscription) {
    const received: unknown[] = [];
    for await (const bytes of listen(name)) received.push(RoomApiService[name].responseDeserialize(bytes));
    return received;
}

it("streams null, deletion and subsequent updates through both gRPC hops", async () => {
    const values = [false, null, undefined, "", { level: 2 }];
    subscribe.mockImplementation((call) => {
        for (const value of values) call.write(RoomManagerService.listenVariable.responseSerialize(value));
        call.end();
    });
    expect(await collect("listenVariable")).toStrictEqual(values);
});

it("completes after the last event without waiting for the client deadline", async () => {
    const event = { data: { level: 2 }, senderId: 7 };
    subscribe.mockImplementation((call) => {
        call.write(event);
        call.end();
    });
    expect(await collect("listenToEvent")).toStrictEqual([event]);
});

it.each(["listenVariable", "listenToEvent"] as const)("forwards an upstream %s failure", async (name) => {
    const failure = { code: status.DATA_LOSS, details: "Invalid room data" };
    subscribe.mockImplementation((call) => {
        call.emit("error", failure);
    });
    await expect(collect(name)).rejects.toMatchObject(failure);
});

it("returns a guard rejection before looking up the room", async () => {
    guard.mockRejectedValue(new GuardError(status.UNAUTHENTICATED, "Missing key"));
    await expect(collect("listenVariable")).rejects.toMatchObject({
        code: status.UNAUTHENTICATED,
        details: "Missing key",
    });
    expect(getClient).not.toHaveBeenCalled();
});

it("returns an internal status when the room client cannot be created", async () => {
    getClient.mockRejectedValue(new Error("lookup failed"));
    await expect(collect("listenVariable")).rejects.toMatchObject({
        code: status.INTERNAL,
        details: "Internal error, please contact us!",
    });
});

it.each(["listenVariable", "listenToEvent"] as const)("cancels the active %s subscription", async (name) => {
    const cancelled = new Promise<void>((resolve) => {
        subscribe.mockImplementation((call) => {
            call.once("cancelled", resolve);
            call.write(
                name === "listenVariable" ? RoomManagerService.listenVariable.responseSerialize(1) : { data: 1 },
            );
        });
    });
    const stream = listen(name);
    await once(stream, "data");
    const error = once(stream, "error");
    stream.cancel();
    await error;
    await cancelled;
});

it("skips room lookup when the client cancels during authentication", async () => {
    let finishGuard!: () => void;
    guard.mockReturnValue(
        new Promise<void>((resolve) => {
            finishGuard = resolve;
        }),
    );
    const call = {
        request: { room: "room", name: "score" },
        metadata: new Metadata(),
        cancelled: false,
    } as ServerWritableStream<VariableRequest, Buffer>;
    RoomApiServer.listenVariable(call);
    call.cancelled = true;
    finishGuard();
    await setImmediate();
    expect(getClient).not.toHaveBeenCalled();
});

it("skips subscription when the client cancels during room lookup", async () => {
    const listenEvent = vi.fn();
    const call = {
        request: { room: "room", name: "score" },
        metadata: new Metadata(),
        cancelled: false,
    } as ServerWritableStream<VariableRequest, unknown>;
    getClient.mockImplementation(() => {
        call.cancelled = true;
        return Promise.resolve({ listenEvent });
    });
    RoomApiServer.listenToEvent(call);
    await setImmediate();
    expect(getClient).toHaveBeenCalledOnce();
    expect(listenEvent).not.toHaveBeenCalled();
});

it("pauses upstream delivery until the subscriber drains its write buffer", async () => {
    const source = new PassThrough({ objectMode: true });
    getClient.mockResolvedValue({ makeServerStreamRequest: () => source });
    const write = vi.fn().mockReturnValueOnce(false).mockReturnValue(true);
    const call = Object.assign(new EventEmitter(), {
        request: { room: "room", name: "score" },
        metadata: new Metadata(),
        write,
        end: vi.fn(),
    });
    RoomApiServer.listenVariable(call as unknown as ServerWritableStream<VariableRequest, Buffer>);
    await setImmediate();
    const first = Buffer.from([1]);
    const second = Buffer.from([2]);
    source.write(first);
    source.write(second);
    expect(source.isPaused()).toBe(true);
    expect(write.mock.calls).toEqual([[first]]);
    call.emit("drain");
    source.end();
    await setImmediate();
    expect(write.mock.calls).toEqual([[first], [second]]);
    expect(call.end).toHaveBeenCalledOnce();
});
