import type { Subscription } from "rxjs";
import { get } from "svelte/store";
import { availabilityStatusToJSON } from "@workadventure/messages";
import type { RoomConnection } from "../../Connection/RoomConnection";
import { localUserStore } from "../../Connection/LocalUserStore";
import { followRoleStore, followStateStore, followUsersStore } from "../../Stores/FollowStore";
import { iframeListener } from "../../Api/IframeListener";
import type { RemotePlayersRepository } from "./RemotePlayersRepository";

export class FollowManager {
    private subscriptions: Subscription[] = [];
    private members: readonly number[] = [];
    private pending = new Set<number>();

    constructor(
        private connection: RoomConnection,
        private remotePlayersRepository: RemotePlayersRepository,
    ) {
        this.subscriptions.push(
            this.connection.followRequestMessageStream.subscribe((followRequestMessage) => {
                if (!localUserStore.getIgnoreFollowRequests()) {
                    if (followRequestMessage.forceFollow) {
                        // If forceFollow, we emit directly back the followConfirmationMessage
                        followUsersStore.addFollowRequest(followRequestMessage.leader);
                        followStateStore.set("active");
                        this.connection.emitFollowConfirmation(get(followUsersStore)[0]);
                    } else {
                        followUsersStore.addFollowRequest(followRequestMessage.leader);
                    }
                }
            }),
        );

        this.subscriptions.push(
            this.connection.followRequestSentMessageStream.subscribe(({ userIds }) => {
                if (get(followRoleStore) !== "leader" || get(followStateStore) !== "active") return;
                // The server can invite a player before their batched group update reaches us.
                this.pending = new Set(userIds);
                this.stopIfNobodyRemains();
            }),
        );

        this.subscriptions.push(
            this.connection.followConfirmationMessageStream.subscribe((followConfirmationMessage) => {
                // Scripted follows can start after a manual invitation was cancelled.
                if (get(followStateStore) === "off") this.pending.clear();
                this.pending.delete(followConfirmationMessage.follower);
                followUsersStore.addFollower(followConfirmationMessage.follower);
                const remoteFollower = this.remotePlayersRepository
                    .getPlayers()
                    .get(followConfirmationMessage.follower);
                if (remoteFollower) {
                    iframeListener.sendFollowedEvent({
                        playerId: followConfirmationMessage.follower,
                        name: remoteFollower.name,
                        position: remoteFollower.position,
                        availabilityStatus: availabilityStatusToJSON(remoteFollower.availabilityStatus),
                        outlineColor: remoteFollower.outlineColor,
                        userUuid: remoteFollower.userUuid,
                        variables: remoteFollower.variables,
                    });
                } else {
                    console.warn(
                        "Received followConfirmationMessage for unknown player",
                        followConfirmationMessage.follower,
                    );
                }
            }),
        );

        this.subscriptions.push(
            this.connection.followAbortMessageStream.subscribe((followAbortMessage) => {
                if (get(followRoleStore) === "follower") {
                    if (get(followUsersStore)[0] !== followAbortMessage.leader) return;
                    followUsersStore.stopFollowing();
                } else {
                    if (followAbortMessage.leader !== this.connection.getUserId()) return;
                    const { follower } = followAbortMessage;
                    this.pending.delete(follower);
                    const wasFollowing = get(followUsersStore).includes(follower);
                    if (wasFollowing) followUsersStore.removeFollower(follower);
                    this.stopIfNobodyRemains();
                    if (!wasFollowing) return;
                    const remoteFollower = this.remotePlayersRepository.getPlayers().get(followAbortMessage.follower);
                    if (remoteFollower) {
                        iframeListener.sendUnfollowedEvent({
                            playerId: followAbortMessage.follower,
                            name: remoteFollower.name,
                            position: remoteFollower.position,
                            availabilityStatus: availabilityStatusToJSON(remoteFollower.availabilityStatus),
                            outlineColor: remoteFollower.outlineColor,
                            userUuid: remoteFollower.userUuid,
                            variables: remoteFollower.variables,
                        });
                    } else {
                        console.warn("Received followAbortMessage for unknown player", followAbortMessage.follower);
                    }
                }
            }),
        );

        iframeListener.registerAnswerer("followMe", () => {
            this.connection?.emitFollowRequest(true);
        });

        iframeListener.registerAnswerer("stopLeading", () => {
            this.connection?.emitFollowAbort();
            followUsersStore.stopFollowing();
        });
    }

    public inviteGroup(): boolean {
        if (get(followStateStore) !== "off") return false;
        const leader = this.connection.getUserId();
        if (!this.members.includes(leader)) return false;
        this.pending = new Set(this.members.filter((member) => member !== leader));
        if (!this.pending.size) return false;
        this.connection.emitFollowRequest();
        followRoleStore.set("leader");
        followStateStore.set("active");
        return true;
    }

    public onGroupMembersChanged(members: readonly number[]): void {
        this.members = members;
        if (get(followRoleStore) === "leader") {
            // Players who join after the request never received an invitation.
            for (const id of this.pending) {
                if (!members.includes(id)) this.pending.delete(id);
            }
            this.stopIfNobodyRemains();
        } else if (get(followStateStore) === "requesting" && !members.includes(get(followUsersStore)[0])) {
            followUsersStore.stopFollowing();
        }
    }

    private stopIfNobodyRemains(): void {
        if (get(followStateStore) === "active" && !this.pending.size && !get(followUsersStore).length) {
            followUsersStore.stopFollowing();
        }
    }

    public close() {
        if (get(followStateStore) !== "off") {
            this.connection?.emitFollowAbort();
        }
        this.subscriptions.forEach((subscription) => subscription.unsubscribe());
        iframeListener.unregisterAnswerer("followMe");
        iframeListener.unregisterAnswerer("stopLeading");
        followUsersStore.stopFollowing();
        followStateStore.set("off");
    }
}
