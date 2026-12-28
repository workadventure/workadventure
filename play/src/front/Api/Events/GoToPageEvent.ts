import { z } from "zod";

export const isGoToPageEvent = z.object({
    url: z.string(),
});

/**
 * A message sent from the iFrame to the game to open a web page in the current tab.
 */
export type GoToPageEvent = z.infer<typeof isGoToPageEvent>;
