import { z } from "zod";

export const isLoadPageEvent = z.object({
    url: z.string(),
});

/**
 * A message sent from the iFrame to the game to load another map.
 */
export type LoadPageEvent = z.infer<typeof isLoadPageEvent>;
