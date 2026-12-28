import { z } from "zod";

export const isLoadSoundEvent = z.object({
    url: z.string(),
});

/**
 * A message sent from the iFrame to the game to load a sound.
 */
export type LoadSoundEvent = z.infer<typeof isLoadSoundEvent>;
