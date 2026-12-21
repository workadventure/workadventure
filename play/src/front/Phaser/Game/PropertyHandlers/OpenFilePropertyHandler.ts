import { get } from "svelte/store";
import { v4 as uuidv4 } from "uuid";
import type { AreaData, OpenFilePropertyData } from "@workadventure/map-editor";
import { LL } from "../../../../i18n/i18n-svelte";
import { scriptUtils } from "../../../Api/ScriptUtils";
import type { CowebsiteOpenedAnalyticsContext } from "../../../Administration/CowebsiteAnalyticsProperties";
import { localUserStore } from "../../../Connection/LocalUserStore";
import { popupStore } from "../../../Stores/PopupStore";
import { touchScreenManager } from "../../../Touch/TouchScreenManager";
import {
    ON_ACTION_TRIGGER_BUTTON,
    ON_ACTION_TRIGGER_ENTER,
    ON_ICON_TRIGGER_BUTTON,
} from "../../../WebRtc/LayoutManager";
import FilePopup from "../../../Components/PopUp/FilePopup.svelte";
import PopUpTab from "../../../Components/PopUp/PopUpTab.svelte";
import type { OpenCoWebsite } from "../GameMapPropertiesListener";
import type { AreaContext } from "./AreaPropertyHandler";
import { CoWebsitePropertyHandler } from "./CoWebsitePropertyHandler";

export class OpenFilePropertyHandler extends CoWebsitePropertyHandler<OpenFilePropertyData> {
    /** An entity was activated: the click is the trigger, so the file opens right away. */
    public async activate(property: OpenFilePropertyData): Promise<void> {
        if (!property.link) {
            return;
        }
        const url = await this.withToken(property.link);
        if (property.newTab) {
            scriptUtils.openTab(url.toString());
            return;
        }
        this.openEntityCoWebsite(property, url);
    }

    public onEnter(property: OpenFilePropertyData, { areaData }: AreaContext, abortSignal: AbortSignal): void {
        this.enter(property, areaData, abortSignal).catch((error) => console.error("Error opening file:", error));
    }

    private async enter(
        initialProperty: OpenFilePropertyData,
        areaData: AreaData,
        abortSignal: AbortSignal,
    ): Promise<void> {
        if (!initialProperty.link) {
            return;
        }

        if (!this.scene.connection) {
            console.info("Cannot open file. No connection to Pusher server.");
            return;
        }

        const url = await this.withToken(initialProperty.link, abortSignal);
        const property = { ...initialProperty, link: url.toString() };
        const actionId = "openWebsite-" + uuidv4();
        const showPopup = localUserStore.getForceCowebsiteTrigger() || property.trigger === ON_ACTION_TRIGGER_BUTTON;

        if (property.newTab) {
            if (showPopup) {
                this.triggerPopups.set(property.id, actionId);
                popupStore.addPopup(
                    PopUpTab,
                    {
                        message:
                            property.triggerMessage ??
                            (touchScreenManager.detectPrimaryTouchDevice()
                                ? get(LL).trigger.mobile.newTab()
                                : get(LL).trigger.newTab()),
                        click: () => {
                            popupStore.removePopup(actionId);
                            scriptUtils.openTab(url.toString());
                        },
                        userInputManager: this.scene.userInputManager,
                    },
                    actionId,
                );
            } else {
                scriptUtils.openTab(url.toString());
            }
            return;
        }

        if (this.openedByAreas.has(property.id)) {
            return;
        }

        const coWebsiteOpen: OpenCoWebsite = { actionId };
        this.openedByAreas.set(property.id, coWebsiteOpen);
        const analyticsContext: CowebsiteOpenedAnalyticsContext = {
            targetUrl: this.toCanonicalCowebsiteTargetUrl(initialProperty.link),
            triggerProperty: "openLink",
            areaId: areaData.id,
            areaName: areaData.name,
        };

        if (showPopup) {
            this.triggerPopups.set(property.id, actionId);
            popupStore.addPopup(
                FilePopup,
                {
                    message:
                        property.triggerMessage ||
                        (touchScreenManager.detectPrimaryTouchDevice()
                            ? get(LL).trigger.mobile.cowebsite()
                            : get(LL).trigger.cowebsite()),
                    click: () => this.openAreaCoWebsite(property, coWebsiteOpen, analyticsContext),
                    userInputManager: this.scene.userInputManager,
                },
                actionId,
            );
        } else if (property.trigger === ON_ICON_TRIGGER_BUTTON) {
            this.openAreaCoWebsite(property, coWebsiteOpen, analyticsContext);
        }
        if (property.trigger == undefined || property.trigger === ON_ACTION_TRIGGER_ENTER) {
            this.openAreaCoWebsite(property, coWebsiteOpen, analyticsContext);
        }
    }

    /** Files are served by the map-storage, which wants the token of the player in the URL. */
    private async withToken(link: string, abortSignal?: AbortSignal): Promise<URL> {
        const url = new URL(link);
        const answer = await this.scene.connection?.queryMapStorageJwtToken(abortSignal);
        if (answer?.jwt) {
            url.searchParams.set("token", answer.jwt);
        }
        return url;
    }
}
