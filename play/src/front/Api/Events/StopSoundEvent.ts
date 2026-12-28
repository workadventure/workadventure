import { z } from "zod";

export const isStopSoundEvent = z.object({
    url: z.string(),
});

/**
 * A message sent from the iFrame to the game to stop a sound.
 */
export type StopSoundEvent = z.infer<typeof isStopSoundEvent>;
