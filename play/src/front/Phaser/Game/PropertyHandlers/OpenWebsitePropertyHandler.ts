import { get } from "svelte/store";
import { v4 as uuidv4 } from "uuid";
import type { OpenWebsitePropertyData } from "@workadventure/map-editor";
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
import PopupCowebsite from "../../../Components/PopUp/PopupCowebsite.svelte";
import PopUpTab from "../../../Components/PopUp/PopUpTab.svelte";
import type { OpenCoWebsite } from "../GameMapPropertiesListener";
import type { AreaContext } from "./AreaPropertyHandler";
import { CoWebsitePropertyHandler } from "./CoWebsitePropertyHandler";

export class OpenWebsitePropertyHandler extends CoWebsitePropertyHandler<OpenWebsitePropertyData> {
    /** An entity was activated: the click is the trigger, so the website opens right away. */
    public activate(property: OpenWebsitePropertyData): void {
        if (!property.link) {
            return;
        }
        if (property.newTab) {
            scriptUtils.openTab(property.link);
            return;
        }
        this.openEntityCoWebsite(property, new URL(property.link));
    }

    public onEnter(property: OpenWebsitePropertyData, { areaData }: AreaContext): void {
        if (!property.link) {
            return;
        }
        const link = property.link;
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
                            scriptUtils.openTab(link);
                        },
                        userInputManager: this.scene.userInputManager,
                    },
                    actionId,
                );
            } else {
                scriptUtils.openTab(link);
            }
            return;
        }

        if (this.openedByAreas.has(property.id)) {
            return;
        }

        const coWebsiteOpen: OpenCoWebsite = { actionId };
        this.openedByAreas.set(property.id, coWebsiteOpen);
        const analyticsContext: CowebsiteOpenedAnalyticsContext = {
            targetUrl: this.toCanonicalCowebsiteTargetUrl(link),
            triggerProperty: "openWebsite",
            areaId: areaData.id,
            areaName: areaData.name,
        };

        if (showPopup) {
            this.triggerPopups.set(property.id, actionId);
            popupStore.addPopup(
                PopupCowebsite,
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
}
