import type { SpaceUser } from "@workadventure/messages";
import type { Space } from "./Space";

/**
 * What a space-state manager (RaiseHandManager, ProximityPollManager, ProximityQAManager) sees of its Space:
 * enough to read and change the state, and to react to users leaving -- nothing that would let it grow back into
 * the Space class.
 */
export type SpaceStateHost = Pick<
    Space,
    "filterType" | "userRemoved$" | "userUpdated$" | "getUser" | "getState" | "updateState"
>;

/** The identity polls and questions are attributed to: the user's uuid, or their spaceUserId when they have none. */
export function voterIdOf(user: SpaceUser): string {
    return user.uuid || user.spaceUserId;
}

/** Apply the schema's UTF-16 limit without cutting a code point in half. */
export function senderNameOf(user: SpaceUser, limit: number): string {
    if (user.name.length <= limit) return user.name;
    let end = 0;
    for (const character of user.name) {
        if (end + character.length > limit) break;
        end += character.length;
    }
    return user.name.slice(0, end);
}

export function isAdmin(user: SpaceUser): boolean {
    return user.tags.includes("admin");
}
