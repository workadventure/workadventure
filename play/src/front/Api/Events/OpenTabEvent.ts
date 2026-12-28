import { z } from "zod";

export const isOpenTabEvent = z.object({
    url: z.string(),
});

/**
 * A message sent from the iFrame to the game to open a web page in a new tab.
 */
export type OpenTabEvent = z.infer<typeof isOpenTabEvent>;
