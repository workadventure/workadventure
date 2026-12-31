import { once } from "node:events";
import { createServer } from "node:http";
import { expect, it, vi } from "vitest";
import { mock } from "vitest-mock-extended";
import { SocketManager } from "../../src/pusher/services/SocketManager";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";

vi.mock("../../src/pusher/enums/EnvironmentVariable", async () => ({
    ...(await import("./mocks/pusherEnvironmentVariableMock")),
    FRONT_URL: "/play",
}));

it("compares the room origin to the final page after a redirect", async () => {
    const page = createServer((_request, response) => {
        response.writeHead(200, { "Content-Security-Policy": "frame-ancestors 'self'" }).end();
    });
    const redirect = createServer((_request, response) => {
        response.writeHead(302, { Location: origin(page) + "/page" }).end();
    });
    function origin(server: typeof page) {
        const address = server.address();
        if (!address || typeof address === "string") throw new Error("Missing HTTP listener");
        return "http://127.0.0.1:" + address.port;
    }
    try {
        await Promise.all([page, redirect].map((server) => once(server.listen(0, "127.0.0.1"), "listening")));
        const manager = new SocketManager();
        const url = origin(redirect) + "/redirect";
        const check = async (room: typeof page) => {
            const send = vi.fn();
            const socket = mock<PusherWebSocket>({
                send,
                getUserData: vi.fn().mockReturnValue({ roomId: origin(room) + "/~/office.wam" }),
            });
            await manager.handleEmbeddableWebsiteQuery(socket, {
                id: 42,
                query: { $case: "embeddableWebsiteQuery", embeddableWebsiteQuery: { url } },
            });
            expect(send).toHaveBeenCalledWith({
                message: {
                    $case: "answerMessage",
                    answerMessage: {
                        id: 42,
                        answer: {
                            $case: "embeddableWebsiteAnswer",
                            embeddableWebsiteAnswer: {
                                url,
                                state: true,
                                embeddable: room === page,
                                message: undefined,
                            },
                        },
                    },
                },
            });
        };
        await Promise.all([check(page), check(redirect)]);
    } finally {
        redirect.close();
        page.close();
    }
});
