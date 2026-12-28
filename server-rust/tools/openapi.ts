// Writes the two OpenAPI documents of the pusher (SwaggerController: /openapi/pusher and /openapi/admin) as a
// pair of JSON files (pusher.json, admin.json, in the directory given), from the TypeScript sources, so that the Rust server serves the same documents. Run from play/.
import fs from "fs";
import path from "node:path";
import { brotliCompressSync, brotliDecompressSync } from "node:zlib";
import swaggerJsdoc from "swagger-jsdoc";
import SwaggerGenerator from "../../play/src/pusher/services/SwaggerGenerator";

const pusher = swaggerJsdoc({
    swaggerDefinition: { openapi: "3.0.0", info: { title: "WorkAdventure Pusher", version: "1.0.0" } },
    apis: ["./src/pusher/controllers/*.ts"],
});
const admin = swaggerJsdoc({
    swaggerDefinition: {
        swagger: "2.0",
        info: {
            title: "WorkAdventure Admin API",
            version: "1.0.0",
            description:
                "This is a documentation about the endpoints of the admin API called by WorkAdventure. Most are called by the pusher, a few by the back. \n You can find out more about WorkAdventure on [github](https://github.com/thecodingmachine/workadventure).",
            contact: { email: "hello@workadventu.re" },
        },
        tags: [{ name: "AdminAPI", description: "Access to end points of the admin from WorkAdventure (pusher and back)" }],
        securityDefinitions: { Bearer: { type: "apiKey", name: "Authorization", in: "header" } },
        ...SwaggerGenerator.definitions(null),
    },
    apis: ["./src/pusher/services/*.ts"],
} as swaggerJsdoc.Options);
// swagger-jsdoc prints its warnings on stdout (the pusher has the same ones): the documents go to files.
const out = process.argv[2];
fs.writeFileSync(`${out}/pusher.json`, JSON.stringify(pusher, null, 2) + "\n");
fs.writeFileSync(`${out}/admin.json`, JSON.stringify(admin, null, 2) + "\n");

// Embed the same distribution as the pusher, including its third-party notices.
const dist = process.argv[3];
const ui = path.join(out, "ui");
fs.mkdirSync(ui, { recursive: true });
for (const file of [
    "LICENSE",
    "NOTICE",
    "swagger-ui-bundle.js.LICENSE.txt",
    "swagger-ui-standalone-preset.js.LICENSE.txt",
    "favicon-16x16.png",
    "favicon-32x32.png",
    "index.css",
    "oauth2-redirect.html",
    "oauth2-redirect.js",
]) {
    fs.copyFileSync(path.join(dist, file), path.join(ui, file));
}
for (const file of ["swagger-ui-bundle.js", "swagger-ui-standalone-preset.js", "swagger-ui.css"]) {
    const source = fs.readFileSync(path.join(dist, file));
    const target = path.join(ui, file + ".br");
    // Brotli versions can produce different streams for the same file.
    if (!fs.existsSync(target) || !brotliDecompressSync(fs.readFileSync(target)).equals(source)) {
        fs.writeFileSync(target, brotliCompressSync(source));
    }
}
