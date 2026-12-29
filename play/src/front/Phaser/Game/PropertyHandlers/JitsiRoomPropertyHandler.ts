import { get } from "svelte/store";
import type { JitsiRoomPropertyData } from "@workadventure/map-editor";
import { Jitsi } from "@workadventure/shared-utils";
import { LL } from "../../../../i18n/i18n-svelte";
import { analyticsClient } from "../../../Administration/AnalyticsClient";
import { localUserStore } from "../../../Connection/LocalUserStore";
import { JITSI_PRIVATE_MODE, JITSI_URL } from "../../../Enum/EnvironmentVariable";
import { coWebsites } from "../../../Stores/CoWebsiteStore";
import { inJitsiStore } from "../../../Stores/MediaStore";
import { popupStore } from "../../../Stores/PopupStore";
import { touchScreenManager } from "../../../Touch/TouchScreenManager";
import { JitsiCoWebsite } from "../../../WebRtc/CoWebsite/JitsiCoWebsite";
import { jitsiMeetingEnded, jitsiMeetingStarted } from "../../../WebRtc/JitsiMeetingAnalytics";
import { ON_ACTION_TRIGGER_BUTTON } from "../../../WebRtc/LayoutManager";
import JitsiPopup from "../../../Components/PopUp/PopUpJitsi.svelte";
import { gameManager } from "../GameManager";
import type { GameScene } from "../GameScene";
import type { AreaPropertyHandler } from "./AreaPropertyHandler";
import type { EntityPropertyHandler } from "./EntityPropertyHandler";

type Meeting = Omit<JitsiRoomPropertyData, "type" | "id"> & { jitsiInterfaceConfig?: object };

export class JitsiRoomPropertyHandler
    implements AreaPropertyHandler<JitsiRoomPropertyData>, EntityPropertyHandler<JitsiRoomPropertyData>
{
    private pending?: { roomName: string; controller: AbortController };

    constructor(private readonly scene: GameScene) {}

    /** An entity was activated: the click is the trigger, so the player joins the meeting right away. */
    public activate(property: JitsiRoomPropertyData): void {
        this.join(property);
    }

    private join(property: Meeting): void {
        const roomName = Jitsi.slugifyJitsiRoomName(property.roomName, this.scene.roomUrl, property.noPrefix);
        if (
            roomName === this.pending?.roomName ||
            get(coWebsites).some((coWebsite) => coWebsite instanceof JitsiCoWebsite && coWebsite.roomName === roomName)
        ) {
            popupStore.removePopup("jitsi");
            return;
        }
        this.closeMeetings();
        const controller = new AbortController();
        this.pending = { roomName, controller };
        this.openRoom(property, roomName, controller.signal)
            .catch((error) => {
                if (!controller.signal.aborted) {
                    console.error(error);
                }
            })
            .finally(() => {
                if (this.pending?.controller === controller) {
                    this.pending = undefined;
                }
            });
    }

    public canActivate(): boolean {
        return true;
    }

    public onEnter(property: Meeting): void {
        if (localUserStore.getForceCowebsiteTrigger() || property.trigger === ON_ACTION_TRIGGER_BUTTON) {
            popupStore.addPopup(
                JitsiPopup,
                {
                    message:
                        property.triggerMessage ??
                        (touchScreenManager.detectPrimaryTouchDevice()
                            ? get(LL).trigger.mobile.jitsiRoom()
                            : get(LL).trigger.jitsiRoom()),
                    click: () => {
                        this.join(property);
                    },
                    userInputManager: this.scene.userInputManager,
                },
                "jitsi",
            );
        } else {
            this.join(property);
        }
    }

    public onLeave(): void {
        popupStore.removePopup("jitsi");
        this.closeMeetings();
    }

    public cancelPendingJoin(): void {
        this.pending?.controller.abort();
        this.pending = undefined;
    }

    private closeMeetings(): void {
        this.cancelPendingJoin();
        coWebsites.keepOnly((coWebsite) => !(coWebsite instanceof JitsiCoWebsite));
        inJitsiStore.set(false);
        jitsiMeetingEnded();
    }

    private async openRoom(property: Meeting, roomName: string, signal: AbortSignal): Promise<void> {
        let jitsiUrl = property.jitsiUrl;

        let jwt: string | undefined;
        if (JITSI_PRIVATE_MODE && !jitsiUrl) {
            if (!this.scene.connection) {
                console.info("Cannot connect to Jitsi. No connection to Pusher server.");
                return;
            }
            const answer = await this.scene.connection.queryJitsiJwtToken(roomName, signal);
            if (signal.aborted) {
                return;
            }
            jwt = answer.jwt;
            jitsiUrl = answer.url;
        }

        jitsiUrl = jitsiUrl || JITSI_URL;
        if (jitsiUrl === undefined) {
            throw new Error("Missing JITSI_URL environment variable or jitsiUrl parameter in the map.");
        }

        if (!jitsiUrl.startsWith("http://") && !jitsiUrl.startsWith("https://")) {
            jitsiUrl = `https://${jitsiUrl}`;
        }

        let parsedUrl: URL;
        try {
            parsedUrl = new URL(jitsiUrl);
        } catch (error) {
            console.error("Invalid Jitsi URL:", jitsiUrl, error);
            throw new Error(`Invalid Jitsi URL: ${jitsiUrl}`, { cause: error });
        }

        inJitsiStore.set(true);
        jitsiMeetingStarted(roomName);

        coWebsites.add(
            new JitsiCoWebsite(
                parsedUrl,
                property.width,
                property.closable,
                roomName,
                gameManager.getPlayerName() ?? "unknown",
                jwt,
                property.jitsiRoomConfig,
                property.jitsiInterfaceConfig,
                property.jitsiRoomAdminTag ?? null,
            ),
        );

        analyticsClient.trackAdminEvent("meeting.area_entered", {
            roomId: this.scene.roomUrl,
            meetingProvider: "jitsi",
        });

        popupStore.removePopup("jitsi");
    }
}
