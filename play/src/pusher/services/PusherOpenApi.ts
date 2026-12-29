import { generateSchema } from "@anatine/zod-openapi";
import { MatrixRoomPropertyData } from "@workadventure/map-editor";
import swaggerJsdoc from "swagger-jsdoc";
import { SaveCompanionTexture, SaveName, SaveTextures } from "./UserChoiceSchemas";

// Shared by the TypeScript endpoint and the Rust build's embedded document.
export function pusherOpenApi() {
    return swaggerJsdoc({
        swaggerDefinition: {
            openapi: "3.0.0",
            info: { title: "WorkAdventure Pusher", version: "1.0.0" },
            components: {
                schemas: {
                    MatrixRoomPropertyData: generateSchema(MatrixRoomPropertyData, false, "3.0"),
                    SaveName: generateSchema(SaveName, false, "3.0"),
                    SaveTextures: generateSchema(SaveTextures, false, "3.0"),
                    SaveCompanionTexture: generateSchema(SaveCompanionTexture, false, "3.0"),
                },
            },
        },
        apis: ["./src/pusher/controllers/*.ts"],
    });
}
