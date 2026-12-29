import { Metadata } from "@grpc/grpc-js";
import type { Application, Request, Response } from "express";
import { z } from "zod";
import Debug from "debug";
import { liveRoomCounts } from "../services/LiveRooms";
import { apiClientRepository } from "../services/ApiClientRepository";
import { adminToken } from "../middlewares/AdminToken";
import { validatePostQuery } from "../services/QueryValidator";
import { BaseHttpController } from "./BaseHttpController";

const debug = Debug("pusher:requests");

export class AdminController extends BaseHttpController {
    constructor(
        app: Application,
        private readonly GRPC_MAX_MESSAGE_SIZE: number,
    ) {
        super(app);
    }

    routes(): void {
        this.receiveGlobalMessagePrompt();
        this.receiveRoomEditionPrompt();
        this.getRoomsList();
        this.dispatchGlobalEvent();
        this.dispatchExternalModuleEvent();
    }

    /**
     * @openapi
     * /room/refresh:
     *   post:
     *     description: Forces anyone out of the room. The request must be authenticated with the "admin-token" header.
     *     tags:
     *      - Admin endpoint
     *     parameters:
     *      - name: "authorization"
     *        in: "header"
     *        required: true
     *        type: "string"
     *        description: The token to be allowed to access this API (in ADMIN_API_TOKEN environment variable)
     *      - name: "roomId"
     *        in: "body"
     *        description: "The ID (full URL) to the room"
     *        required: true
     *        type: "string"
     *     responses:
     *       200:
     *         description: Will always return "ok".
     *         example: "ok"
     */
    receiveRoomEditionPrompt(): void {
        this.app.post("/room/refresh", [adminToken], async (req: Request, res: Response) => {
            debug(`AdminController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
            const body = req.body;

            if (typeof body.roomId !== "string") {
                throw new Error("Incorrect roomId parameter");
            }
            const roomId: string = body.roomId;

            await apiClientRepository.getClient(roomId, this.GRPC_MAX_MESSAGE_SIZE).then((roomClient) => {
                return new Promise<void>((res, rej) => {
                    roomClient.sendRefreshRoomPrompt(
                        {
                            roomId,
                        },
                        (err) => {
                            if (err) {
                                rej(err);
                                return;
                            }
                            res();
                        },
                    );
                });
            });

            res.send("ok");

            return;
        });
    }

    /**
     * @openapi
     * /message:
     *   post:
     *     description: Sends an announcement or capacity warning once per distinct room ID in this request.
     *     tags:
     *       - Admin endpoint
     *     parameters:
     *       - name: authorization
     *         in: header
     *         required: true
     *         schema:
     *           type: string
     *     requestBody:
     *       required: true
     *       content:
     *         application/json:
     *           schema:
     *             type: object
     *             required: [text, type, targets]
     *             properties:
     *               text:
     *                 type: string
     *               type:
     *                 type: string
     *                 enum: [message, capacity]
     *               targets:
     *                 type: array
     *                 items:
     *                   type: string
     *                   example: "https://play.workadventu.re/@/foo/bar/baz"
     *     responses:
     *       200:
     *         description: Returns "ok" after dispatch.
     *       400:
     *         description: Invalid message body. No rooms have been notified.
     */
    receiveGlobalMessagePrompt(): void {
        const announcement = z.object({
            text: z.string(),
            type: z.enum(["message", "capacity"]),
            targets: z.array(z.string()),
        });
        this.app.post("/message", [adminToken], async (req: Request, res: Response) => {
            debug(`AdminController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
            const body = announcement.safeParse(req.body);
            if (!body.success) {
                res.status(400).send("Incorrect text, type or targets parameter");
                return;
            }
            const { text, type, targets } = body.data;
            await Promise.all(
                [...new Set(targets)].map(async (roomId) => {
                    const client = await apiClientRepository.getClient(roomId, this.GRPC_MAX_MESSAGE_SIZE);
                    await new Promise<void>((resolve, reject) => {
                        const done = (error: Error | null) => (error ? reject(error) : resolve());
                        if (type === "capacity") {
                            client.sendWorldFullWarningToRoom({ roomId }, done);
                            return;
                        }
                        client.sendAdminMessageToRoom(
                            {
                                message: text,
                                roomId,
                                type,
                                senderName: "",
                                senderTextures: [],
                                broadcastToWorld: false,
                                joinUrl: "",
                            },
                            done,
                        );
                    });
                }),
            );

            res.send("ok");
        });
    }

    /**
     * @openapi
     * /rooms:
     *   get:
     *     description: Returns the list of all rooms, along the number of users in each room.
     *     tags:
     *      - Admin endpoint
     *     parameters:
     *      - name: "Authorization"
     *        in: "header"
     *        required: true
     *        type: "string"
     *        description: The token to be allowed to access this API (in ADMIN_API_TOKEN environment variable)
     *     responses:
     *       200:
     *         description: Will always return "ok".
     *         example: "{\"https://workadventu.re/@/company/world/room\": 24}"
     *         content:
     *           application/json:
     *             schema:
     *               type: object
     *               additionalProperties:
     *                 type: integer
     */
    getRoomsList(): void {
        this.app.get("/rooms", [adminToken], async (req: Request, res: Response) => {
            debug(`AdminController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
            const rooms = Object.fromEntries(await liveRoomCounts(this.GRPC_MAX_MESSAGE_SIZE));
            res.setHeader("Content-Type", "application/json").send(JSON.stringify(rooms));
            return;
        });
    }

    /**
     * @openapi
     * /global/event:
     *   post:
     *     description: Sends a scripting API event to ALL rooms.
     *     tags:
     *      - Admin endpoint
     *     parameters:
     *      - name: "authorization"
     *        in: "header"
     *        required: true
     *        type: "string"
     *        description: The token to be allowed to access this API (in ADMIN_API_TOKEN environment variable)
     *      - name: "name"
     *        in: "body"
     *        description: "The name of the event"
     *        required: true
     *        type: "string"
     *      - name: "data"
     *        in: "body"
     *        description: "The payload of the event"
     *        required: false
     *        type:
     *          oneOf:
     *          - type: "string"
     *            nullable: true
     *          - type: "object"
     *          - type: "array"
     *          - type: "number"
     *          - type: "boolean"
     *          - type: "integer"
     *     responses:
     *       200:
     *         description: Will always return "ok".
     *         example: "ok"
     */
    dispatchGlobalEvent(): void {
        this.app.post("/global/event", [adminToken], async (req: Request, res: Response) => {
            debug(`AdminController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
            const body = validatePostQuery(
                req,
                res,
                z.object({
                    name: z.string(),
                    data: z.unknown().optional(),
                }),
            );

            if (body === undefined) {
                return;
            }

            const roomClients = await apiClientRepository.getAllClients(this.GRPC_MAX_MESSAGE_SIZE);

            const promises: Promise<void>[] = [];
            for (const roomClient of roomClients) {
                promises.push(
                    new Promise<void>((resolve, reject) => {
                        roomClient.dispatchGlobalEvent(
                            {
                                name: body.name,
                                value: body.data,
                            },
                            new Metadata(),
                            {
                                deadline: Date.now() + 1000,
                            },
                            (error, result) => {
                                if (error) {
                                    console.error("Error while dispatching global event: ", error);
                                    reject(error);
                                } else {
                                    resolve();
                                }
                            },
                        );
                    }),
                );
            }

            // Note: this call will take at most 1 second because we won't wait more for all the promises to resolve.
            const results = await Promise.allSettled(promises);

            for (const roomsListResult of results) {
                if (roomsListResult.status === "rejected") {
                    console.warn(
                        "One back server did not respond within one second to the call to 'dispatchGlobalEvent': ",
                        roomsListResult.reason,
                    );
                }
            }

            res.send("ok");
            return;
        });
    }

    dispatchExternalModuleEvent(): void {
        this.app.post("/external-module/event", [adminToken], async (req: Request, res: Response) => {
            debug(`AdminController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
            const body = req.body;
            try {
                if (typeof body.data.moduleId !== "string") {
                    throw new Error("Incorrect roomId parameter");
                }
                if (typeof body.data.message !== "object") {
                    throw new Error("Incorrect message parameter");
                }
                if (typeof body.data.recipientUuid !== "string") {
                    throw new Error("Incorrect recipientUuid parameter");
                }
                if (typeof body.data.moduleId !== "string") {
                    throw new Error("Incorrect moduleId parameter");
                }

                const roomId: string = body.data.roomId;
                const moduleId: string = body.data.moduleId;
                const recipientUuid: string = body.data.recipientUuid;
                const message: unknown = body.data.message;

                await apiClientRepository.getClient(roomId, this.GRPC_MAX_MESSAGE_SIZE).then((roomClient) => {
                    return new Promise<void>((res, rej) => {
                        roomClient.dispatchExternalModuleMessage(
                            {
                                moduleId,
                                roomId,
                                recipientUuid,
                                message,
                            },
                            (err) => {
                                if (err) {
                                    rej(err);
                                    return;
                                }
                                res();
                            },
                        );
                    });
                });
            } catch (err) {
                console.error("dispatchExternalModuleEvent => error: " + err, { cause: err });
                res.status(500).send({ cause: err });
                return;
            }

            res.send("ok");
            return;
        });
    }
}
