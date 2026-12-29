import type { Request, Response } from "express";
import Debug from "debug";
import { adminService } from "../services/AdminService";
import { SaveCompanionTexture, SaveName, SaveTextures } from "../services/UserChoiceSchemas";
import { validatePostQuery } from "../services/QueryValidator";
import type { ResponseWithUserIdentifier } from "../middlewares/Authenticated";
import { authenticated } from "../middlewares/Authenticated";
import { BaseHttpController } from "./BaseHttpController";

const debug = Debug("pusher:requests");

export class UserController extends BaseHttpController {
    routes(): void {
        this.saveName();
        this.saveTextures();
        this.saveCompanionTexture();
    }

    /**
     * @openapi
     * /save-name:
     *   post:
     *     description: Save the user's display name.
     *     requestBody:
     *       required: true
     *       content:
     *         application/json:
     *           schema:
     *             $ref: '#/components/schemas/SaveName'
     *     responses:
     *       204:
     *         description: Request accepted.
     *       400:
     *         description: Invalid request body.
     *       401:
     *         description: Missing user identity.
     */
    private saveName(): void {
        this.app.options("/save-name", (req: Request, res: Response) => {
            res.status(200).send("");
            return;
        });

        this.app.post("/save-name", [authenticated], async (req: Request, res: ResponseWithUserIdentifier) => {
            debug(`UserController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
            const body = validatePostQuery(req, res, SaveName);

            if (body === undefined) {
                return;
            }

            if (!res.userIdentifier) {
                res.status(401).send("Undefined userIdentifier");
                return;
            }

            // Not logged? Nothing to save!
            if (res.isLogged) {
                await adminService.saveName(res.userIdentifier, body.name, body.roomUrl);
            }

            res.status(204).send("");
            return;
        });
    }

    /**
     * @openapi
     * /save-textures:
     *   post:
     *     description: Save the user's character textures.
     *     requestBody:
     *       required: true
     *       content:
     *         application/json:
     *           schema:
     *             $ref: '#/components/schemas/SaveTextures'
     *     responses:
     *       204:
     *         description: Request accepted.
     *       400:
     *         description: Invalid request body.
     *       401:
     *         description: Missing user identity.
     */
    private saveTextures(): void {
        this.app.options("/save-textures", (req: Request, res: Response) => {
            res.status(200).send("");
            return;
        });

        this.app.post("/save-textures", [authenticated], async (req: Request, res: ResponseWithUserIdentifier) => {
            debug(`UserController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
            const body = validatePostQuery(req, res, SaveTextures);

            if (body === undefined) {
                return;
            }

            if (!res.userIdentifier) {
                res.status(401).send("Undefined userIdentifier");
                return;
            }

            // Not logged? Nothing to save!
            if (res.isLogged) {
                await adminService.saveTextures(res.userIdentifier, body.textures, body.roomUrl);
            }

            res.status(204).send("");
            return;
        });
    }

    /**
     * @openapi
     * /save-companion-texture:
     *   post:
     *     description: Save the user's companion texture or clear it with null.
     *     requestBody:
     *       required: true
     *       content:
     *         application/json:
     *           schema:
     *             $ref: '#/components/schemas/SaveCompanionTexture'
     *     responses:
     *       204:
     *         description: Request accepted.
     *       400:
     *         description: Invalid request body.
     *       401:
     *         description: Missing user identity.
     */
    private saveCompanionTexture(): void {
        this.app.options("/save-companion-texture", (req: Request, res: Response) => {
            res.status(200).send("");
            return;
        });

        this.app.post(
            "/save-companion-texture",
            [authenticated],
            async (req: Request, res: ResponseWithUserIdentifier) => {
                debug(`UserController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`);
                const body = validatePostQuery(req, res, SaveCompanionTexture);

                if (body === undefined) {
                    return;
                }

                if (!res.userIdentifier) {
                    res.status(401).send("Undefined userIdentifier");
                    return;
                }

                // Not logged? Nothing to save!
                if (res.isLogged) {
                    await adminService.saveCompanionTexture(res.userIdentifier, body.texture, body.roomUrl);
                }

                res.status(204).send("");
                return;
            },
        );
    }
}
