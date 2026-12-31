import type { ClientReadableStream, ServerWritableStream, ServiceError } from "@grpc/grpc-js";
import type { RoomManagerClient } from "@workadventure/messages/src/ts-proto-generated/services";
import { roomManagerService } from "@workadventure/messages/src/VariableStream";
import type { RoomApiServer as RoomApiServerInterface } from "@workadventure/messages/src/ts-proto-generated/room-api";
import { Status } from "@grpc/grpc-js/build/src/constants";
import * as Sentry from "@sentry/node";
import { apiClientRepository } from "../pusher/services/ApiClientRepository";
import { GRPC_MAX_MESSAGE_SIZE } from "./../pusher/enums/EnvironmentVariable";
import AuthenticationGuard from "./guards/AuthenticationGuard";
import { GuardError } from "./types/GuardError";

function proxySubscription<Request extends { room: string }, Response>(
    call: ServerWritableStream<Request, Response>,
    subscribe: (client: RoomManagerClient) => ClientReadableStream<Response>,
): void {
    AuthenticationGuard(call.metadata, call.request.room)
        .then(async () => {
            if (call.cancelled || call.destroyed) return;
            const client = await apiClientRepository.getClient(call.request.room, GRPC_MAX_MESSAGE_SIZE);
            if (call.cancelled || call.destroyed) return;

            const source = subscribe(client);
            function forward(response: Response) {
                if (call.cancelled || call.destroyed) return;
                if (!call.write(response)) {
                    source.pause();
                    call.once("drain", () => source.resume());
                }
            }
            call.once("close", () => {
                source.off("data", forward);
                if (!source.readableEnded && !source.destroyed) source.cancel();
            });
            source.once("error", (error: ServiceError) => {
                if (call.cancelled || call.destroyed) return;
                // grpc-js translates the error event into a status before ending the response.
                call.emit("error", { code: error.code, details: error.details });
            });
            source.on("data", forward);
            source.once("end", () => {
                if (!call.destroyed && !call.writableEnded) call.end();
            });
        })
        .catch((error: unknown) => {
            if (call.cancelled || call.destroyed) return;
            if (error instanceof GuardError) {
                call.emit("error", error);
                return;
            }
            Sentry.captureException(error);
            call.emit("error", { code: Status.INTERNAL, details: "Internal error, please contact us!" });
        });
}

export default {
    readVariable: function (call, callback) {
        AuthenticationGuard(call.metadata, call.request.room)
            .then(() => {
                apiClientRepository
                    .getClient(call.request.room, GRPC_MAX_MESSAGE_SIZE)
                    .then((apiClient) => {
                        apiClient.readVariable(call.request, (error, response) => {
                            if (error) {
                                return callback(error);
                            }
                            return callback(null, response);
                        });
                    })
                    .catch((error) => {
                        console.error("Internal authentication error:", error);
                        return callback({
                            code: Status.INTERNAL,
                            details: "Internal error, please contact us!",
                        });
                    });
            })
            .catch((error) => {
                if (error instanceof GuardError) {
                    return callback({
                        code: error.code,
                        details: error.details,
                    });
                }

                if ("code" in error && "details" in error) {
                    return callback({
                        code: error.code,
                        details: error.details,
                    });
                }

                console.error("Internal authentication error:", error);
                return callback({
                    code: Status.INTERNAL,
                    details: "Internal error, please contact us!",
                });
            });
    },
    listenVariable: (call) =>
        proxySubscription(call, (client) => {
            const method = roomManagerService.listenVariable;
            return client.makeServerStreamRequest(
                method.path,
                method.requestSerialize,
                method.responseDeserialize,
                call.request,
            );
        }),
    saveVariable: (call, callback) => {
        AuthenticationGuard(call.metadata, call.request.room)
            .then((authentication) => {
                apiClientRepository
                    .getClient(call.request.room, GRPC_MAX_MESSAGE_SIZE)
                    .then((apiClient) => {
                        apiClient.saveVariable(call.request, (error, response) => {
                            if (error) {
                                return callback(error);
                            }

                            callback(null, response);
                        });
                    })
                    .catch((error) => {
                        console.error("Error on creating api client!", error);
                        return callback({
                            code: Status.INTERNAL,
                            details: "Internal error, please contact us!",
                        });
                    });
            })
            .catch((error) => {
                if (error instanceof GuardError) {
                    return callback({
                        code: error.code,
                        details: error.details,
                    });
                }

                if ("code" in error && "details" in error) {
                    return callback({
                        code: error.code,
                        details: error.details,
                    });
                }

                console.error("Internal authentication error:", error);
                return callback({
                    code: Status.INTERNAL,
                    details: "Internal error, please contact us!",
                });
            });
    },
    broadcastEvent: (call, callback) => {
        AuthenticationGuard(call.metadata, call.request.room)
            .then((authentication) => {
                apiClientRepository
                    .getClient(call.request.room, GRPC_MAX_MESSAGE_SIZE)
                    .then((apiClient) => {
                        apiClient.dispatchEvent(call.request, (error, response) => {
                            if (error) {
                                return callback(error);
                            }

                            callback(null, response);
                        });
                    })
                    .catch((error) => {
                        console.error("Error on creating api client!", error);
                        return callback({
                            code: Status.INTERNAL,
                            details: "Internal error, please contact us!",
                        });
                    });
            })
            .catch((error) => {
                if (error instanceof GuardError) {
                    return callback({
                        code: error.code,
                        details: error.details,
                    });
                }

                if ("code" in error && "details" in error) {
                    return callback({
                        code: error.code,
                        details: error.details,
                    });
                }

                console.error("Internal authentication error:", error);
                return callback({
                    code: Status.INTERNAL,
                    details: "Internal error, please contact us!",
                });
            });
    },
    listenToEvent: (call) => proxySubscription(call, (client) => client.listenEvent(call.request)),
} satisfies RoomApiServerInterface;
