import { z } from "zod";
import Debug from "debug";
import { openIDClient } from "../services/OpenIDClient";
import { OPID_CLIENT_ISSUER } from "../enums/EnvironmentVariable";
import { validateQuery } from "../services/QueryValidator";
import { BaseHttpController } from "./BaseHttpController";

const debug = Debug("pusher:requests");

function escapeHtml(value: string): string {
    return value
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/'/g, "&#39;")
        .replace(/`/g, "&#96;");
}

function sanitizeImageUrl(url: string | undefined): string {
    const fallback = "/static/images/logo-WA-min.png";
    if (!url) {
        return fallback;
    }
    const trimmed = url.trim();
    if (trimmed.startsWith("/") && !trimmed.startsWith("//")) {
        return escapeHtml(trimmed);
    }
    try {
        const parsed = new URL(trimmed);
        if (parsed.protocol === "http:" || parsed.protocol === "https:") {
            return escapeHtml(parsed.toString());
        }
    } catch {
        return fallback;
    }
    return fallback;
}

export class OpenIdProfileController extends BaseHttpController {
    routes(): void {
        this.app.get("/profile", async (req, res) => {
            debug(
                `OpenIdProfileController => [${req.method}] ${req.originalUrl} — IP: ${req.ip} — Time: ${Date.now()}`,
            );
            if (!OPID_CLIENT_ISSUER || OPID_CLIENT_ISSUER.trim() === "") {
                res.status(404).send("OpenID Connect is not configured");
                return;
            }
            const query = validateQuery(
                req,
                res,
                z.object({
                    accessToken: z.string(),
                }),
            );
            if (query === undefined) {
                return;
            }

            const { accessToken } = query;

            const { email, name, profile, tags } = await openIDClient.checkTokenAuth(accessToken);
            res.setHeader("Content-Type", "text/html");
            res.send(
                this.buildHtml(
                    OPID_CLIENT_ISSUER,
                    email as string | undefined,
                    name as string | undefined,
                    profile as string | undefined,
                    tags as string[] | undefined,
                ),
            );
            return;
        });
    }

    buildHtml(domain: string, email?: string, name?: string, pictureUrl?: string, tags?: string[]): string {
        const safeDomain = escapeHtml(domain);
        const safePictureUrl = sanitizeImageUrl(pictureUrl);
        const safeEmail = email != undefined ? escapeHtml(email) : undefined;
        const safeName = name != undefined ? escapeHtml(name) : undefined;
        const safeTags = tags?.map((tag) => escapeHtml(tag));

        return `
                <!DOCTYPE>
                <html>
                    <head>
                        <style>
                            *{
                                font-family: Roboto, monospace;
                            }
                            body{
                                text-align: center;
                            }
                            section{
                                margin: 20px;
                            }
                        </style>
                    </head>
                    <body>
                        <div class="container">
                            <section>
                                <img src="${safePictureUrl}">
                            </section>
                            <section>
                                Profile validated by domain: <span style="font-weight: bold">${safeDomain}</span>
                            </section>
                            <section>
                                ${
                                    safeEmail != undefined
                                        ? `<p style="margin: 0;font-size: 12px;">Your email or application id:</p><p style="margin: 0 0 5px 0;font-weight: bold;">${safeEmail}</p>`
                                        : ""
                                }
                                ${
                                    safeName != undefined
                                        ? `<p style="margin: 0;font-size: 12px;">Your name:</p><p style="margin: 0 0 5px 0;font-weight: bold;">${safeName}</p>`
                                        : ""
                                }
                                ${
                                    safeTags != undefined
                                        ? `<p style="margin: 0;font-size: 12px;">Your access right:</p><p style="margin: 0 0 5px 0;font-weight: bold;">${safeTags.join(
                                              ", ",
                                          )}</p>`
                                        : ""
                                }
                                ${
                                    safeEmail == undefined && safeName == undefined && safeTags == undefined
                                        ? `<p style="margin: 0;">No information about your profile provided 😱</p>`
                                        : ""
                                }
                            </section>
                        </div>
                    </body>
                </html>
            `;
    }
}
