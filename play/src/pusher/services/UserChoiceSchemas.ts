import { z } from "zod";

export const SaveName = z.object({ name: z.string(), roomUrl: z.string() });
export const SaveTextures = z.object({ textures: z.array(z.string()), roomUrl: z.string() });
export const SaveCompanionTexture = z.object({ texture: z.string().nullable(), roomUrl: z.string() });
