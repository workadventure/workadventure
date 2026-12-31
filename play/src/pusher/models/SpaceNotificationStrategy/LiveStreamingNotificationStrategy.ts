import * as Sentry from "@sentry/node";
import debug from "debug";
import type { PusherWebSocket } from "../../services/PusherWebSocket";
import type { SpaceUserExtended, PartialSpaceUser } from "../Space";
import type { SpaceNotificationContext, SpaceNotificationStrategy } from "./SpaceNotificationStrategy";

/**
 * User role for LIVE_STREAMING_USERS_WITH_FEEDBACK filter.
 */
type UserRole = "speaker" | "listener" | "none";

/**
 * Notification strategy for LIVE_STREAMING_USERS_WITH_FEEDBACK filter type.
 *
 * Visibility rules:
 * - Speakers (megaphoneState=true) see speakers and listeners
 * - Listeners (attendeesState=true, megaphoneState=false) only see speakers
 * - None (megaphoneState=false, attendeesState=false) only see speakers
 *
 * This strategy handles complex role transitions and ensures proper visibility
 * when users change their megaphoneState or attendeesState.
 */
export class LiveStreamingNotificationStrategy implements SpaceNotificationStrategy {
    private readonly log = debug("LiveStreamingNotificationStrategy");

    // ==================== Public Interface ====================

    onUserAdded(context: SpaceNotificationContext, user: SpaceUserExtended): void {
        this.handleRoleChange(context, user, "none", this.getUserRole(user), []);
    }

    onUserUpdated(
        context: SpaceNotificationContext,
        user: SpaceUserExtended,
        _partialUser: PartialSpaceUser,
        updateMask: string[],
    ): void {
        const subMessage = context.createUpdateUserMessage(user, updateMask);

        this.forEachWatcher(context, (_watcherId, watcher, observer) => {
            if (this.shouldObserverSeeUser(observer, user)) {
                context.notifyMe(watcher, subMessage);
            }
        });
    }

    /**
     * Handle a role transition explicitly.
     * SpaceToFrontDispatcher calls it instead of onUserUpdated when a role changes.
     */
    handleRoleChange(
        context: SpaceNotificationContext,
        user: SpaceUserExtended,
        previousRole: UserRole,
        newRole: UserRole,
        updateMask: string[],
    ): void {
        this.log(`${context.spaceName} : user ${user.spaceUserId} role change ${previousRole} -> ${newRole}`);

        this.forEachWatcher(context, (watcherId, watcher, observer) => {
            const self = watcherId === user.spaceUserId;
            const role = this.getUserRole(observer);
            const wasVisible = this.couldRoleSeeRole(self ? previousRole : role, previousRole);
            const isVisible = this.couldRoleSeeRole(self ? newRole : role, newRole);

            if (!wasVisible && isVisible) {
                context.notifyMe(watcher, context.createAddUserMessage(user));
            } else if (wasVisible && !isVisible) {
                context.notifyMe(watcher, context.createRemoveUserMessage(user.spaceUserId));
            } else if (isVisible) {
                context.notifyMe(watcher, context.createUpdateUserMessage(user, updateMask));
            }

            if (self) {
                this.handleSelfRoleChange(context, watcher, user, previousRole, newRole);
            }
        });
    }

    onUserRemoved(context: SpaceNotificationContext, user: SpaceUserExtended): void {
        this.handleRoleChange(context, user, this.getUserRole(user), "none", []);
        // The back also sends a removal when a connected member stops publishing.
        // The local observer survives that removal and can request another snapshot.
        user.megaphoneState = false;
        user.attendeesState = false;
    }

    filterUsersForObserver(
        _context: SpaceNotificationContext,
        observer: SpaceUserExtended,
        users: SpaceUserExtended[],
    ): SpaceUserExtended[] {
        return users.filter((user) => this.shouldObserverSeeUser(observer, user));
    }

    shouldObserverSeeUser(observer: SpaceUserExtended, targetUser: SpaceUserExtended): boolean {
        const observerRole = this.getUserRole(observer);
        const targetRole = this.getUserRole(targetUser);
        return this.couldRoleSeeRole(observerRole, targetRole);
    }

    // ==================== Role Helpers ====================

    /**
     * Determines the role of a user.
     */
    getUserRole(user: SpaceUserExtended): UserRole {
        if (user.megaphoneState === true) return "speaker";
        if (user.attendeesState === true) return "listener";
        return "none";
    }

    /**
     * Determines if an observer with a given role could see a target with a given role.
     * Rules:
     * - speakers see everyone (speakers + listeners, but not "none")
     * - listeners only see speakers
     * - "none" only see speakers
     */
    private couldRoleSeeRole(observerRole: UserRole, targetRole: UserRole): boolean {
        // "none" targets are not visible to anyone
        if (targetRole === "none") {
            return false;
        }

        // Speakers see everyone (speakers + listeners)
        if (observerRole === "speaker") {
            return true;
        }

        // Listeners and "none" only see speakers
        return targetRole === "speaker";
    }

    // ==================== Private Helpers ====================

    private forEachWatcher(
        context: SpaceNotificationContext,
        callback: (watcherId: string, watcher: PusherWebSocket, observer: SpaceUserExtended) => void,
    ) {
        context.localWatchers.forEach((watcherId) => {
            const watcher = context.localConnectedUser.get(watcherId);
            if (!watcher) {
                console.error(`Watcher ${watcherId} not found`);
                Sentry.captureException(`Watcher ${watcherId} not found`);
                return;
            }

            const observer = context.localConnectedUserWithSpaceUser.get(watcher);
            if (!observer) {
                console.error(`Observer not found for watcher ${watcherId}`);
                return;
            }

            callback(watcherId, watcher, observer);
        });
    }

    private handleSelfRoleChange(
        context: SpaceNotificationContext,
        watcher: PusherWebSocket,
        user: SpaceUserExtended,
        previousRole: UserRole,
        newRole: UserRole,
    ) {
        this.log(`${context.spaceName} : handleSelfRoleChange for ${user.spaceUserId}`);

        for (const existingUser of context.users.values()) {
            if (existingUser.spaceUserId === user.spaceUserId) {
                continue;
            }
            const existingUserRole = this.getUserRole(existingUser);
            const wasVisible = this.couldRoleSeeRole(previousRole, existingUserRole);
            const isVisible = this.couldRoleSeeRole(newRole, existingUserRole);

            if (!wasVisible && isVisible) {
                context.notifyMe(watcher, context.createAddUserMessage(existingUser));
            } else if (wasVisible && !isVisible) {
                context.notifyMe(watcher, context.createRemoveUserMessage(existingUser.spaceUserId));
            }
        }
    }
}
