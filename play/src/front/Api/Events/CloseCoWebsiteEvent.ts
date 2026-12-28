import { z } from "zod";

export const isCloseCoWebsite = z.object({
    id: z.optional(z.string()),
});

/**
 * A message sent from the iFrame to the game to close a co-website.
 */
export type CloseCoWebsiteEvent = z.infer<typeof isCloseCoWebsite>;
