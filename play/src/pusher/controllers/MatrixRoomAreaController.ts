import { MatrixRoomPropertyData } from "@workadventure/map-editor";
import type { Request, Response } from "express";
import Debug from "debug";
import { matrixProvider } from "../services/MatrixProvider";
import { mapStorageToken } from "../middlewares/MapStorageToken";
import { BaseHttpController } from "./BaseHttpController";

const debug = Debug("pusher:requests");

/** Map storage calls this resource whenever a Matrix area changes. */
export class MatrixRoomAreaController extends BaseHttpController {
    routes(): void {
        /**
         * @openapi
         * /roomArea:
         *   post:
         *     summary: Create a Matrix room for an area
         *     tags: [MatrixRoomArea]
         *     requestBody:
         *       required: true
         *       content:
         *         application/json:
         *           schema:
         *             $ref: '#/components/schemas/MatrixRoomPropertyData'
         *     responses:
         *       201:
         *         description: Area property with the new Matrix room ID.
         *         content:
         *           application/json:
         *             schema:
         *               $ref: '#/components/schemas/MatrixRoomPropertyData'
         *       400:
         *         description: Invalid room property.
         *       500:
         *         description: Matrix room creation failed.
         *   patch:
         *     summary: Rename the Matrix room if provisioned
         *     tags: [MatrixRoomArea]
         *     requestBody:
         *       required: true
         *       content:
         *         application/json:
         *           schema:
         *             $ref: '#/components/schemas/MatrixRoomPropertyData'
         *     responses:
         *       200:
         *         description: Room name updated successfully.
         *       400:
         *         description: Invalid room property.
         *       500:
         *         description: Matrix room rename failed.
         *   delete:
         *     summary: Remove the Matrix room if provisioned
         *     tags: [MatrixRoomArea]
         *     requestBody:
         *       required: true
         *       content:
         *         application/json:
         *           schema:
         *             $ref: '#/components/schemas/MatrixRoomPropertyData'
         *     responses:
         *       204:
         *         description: Room removed or already unprovisioned.
         *       400:
         *         description: Invalid room property.
         *       500:
         *         description: Matrix room removal failed.
         */
        const change = async (req: Request, res: Response) => {
            debug(
                `MatrixRoomAreaController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`,
            );
            const property = MatrixRoomPropertyData.safeParse(req.body);
            if (!property.success) {
                res.status(400).send(req.method === "POST" ? "Invalid Request Body" : "Invalid request body");
                return;
            }
            const { displayName, serverData } = property.data;
            const roomId = serverData?.matrixRoomId;
            try {
                if (req.method !== "POST" && roomId) await matrixProvider.requireAreaRoom(roomId);
                if (req.method === "POST") {
                    const matrixRoomId = await matrixProvider.createRoomForArea();
                    res.status(201).json({ ...property.data, serverData: { matrixRoomId } });
                } else if (req.method === "PATCH") {
                    if (roomId) await matrixProvider.changeRoomName(roomId, displayName);
                    res.status(200).send("Room name updated successfully");
                } else {
                    if (roomId) await matrixProvider.deleteRoom(roomId);
                    res.status(204).end();
                }
            } catch (error) {
                console.error("Internal Server Error:", error);
                res.status(500).send("Internal Server Error");
            }
        };
        this.app.post("/roomArea", mapStorageToken, change);
        this.app.patch("/roomArea", mapStorageToken, change);
        this.app.delete("/roomArea", mapStorageToken, change);
    }
}
