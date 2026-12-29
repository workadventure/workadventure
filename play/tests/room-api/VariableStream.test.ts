import type { ServerWritableStream } from "@grpc/grpc-js";
import { Client, Server, ServerCredentials, credentials } from "@grpc/grpc-js";
import type { VariableRequest } from "@workadventure/messages";
import { RoomManagerClient, RoomManagerService } from "@workadventure/messages/src/ts-proto-generated/services";
import { RoomApiService } from "@workadventure/messages/src/ts-proto-generated/room-api";
import { expect, it, vi } from "vitest";
import { roomApiService, roomManagerService } from "@workadventure/messages/src/VariableStream";
import RoomApiServer from "../../src/room-api/RoomApiServer";

const { getClient } = vi.hoisted(() => ({ getClient: vi.fn() }));
vi.mock("../../src/room-api/guards/AuthenticationGuard", () => ({ default: async () => {} }));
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

it("streams null, deletion and subsequent updates through both gRPC hops", async () => {
    const back = new Server();
    const proxy = new Server();
    const values = [false, null, undefined, "", { level: 2 }];
    const method = RoomManagerService.listenVariable;
    back.addService(
        { listenVariable: roomManagerService.listenVariable },
        {
            listenVariable(call: ServerWritableStream<VariableRequest, Buffer>) {
                for (const value of values) call.write(method.responseSerialize(value));
                call.end();
            },
        },
    );
    proxy.addService(roomApiService, RoomApiServer);
    const upstream = new RoomManagerClient(await bind(back), credentials.createInsecure());
    const client = new Client(await bind(proxy), credentials.createInsecure());
    getClient.mockResolvedValue(upstream);
    try {
        const listen = RoomApiService.listenVariable;
        const stream = client.makeServerStreamRequest(
            listen.path,
            listen.requestSerialize,
            (bytes) => bytes,
            { room: "room", name: "score" },
            { deadline: Date.now() + 3000 },
        );
        const received: unknown[] = [];
        for await (const bytes of stream) received.push(listen.responseDeserialize(bytes));
        expect(received).toStrictEqual(values);
    } finally {
        client.close();
        upstream.close();
        proxy.forceShutdown();
        back.forceShutdown();
    }
});
