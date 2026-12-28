import { sendToWorkadventure, IframeApiContribution } from "../IframeApiContribution";
import type { BannerEvent } from "./../../Events/Ui/BannerEvent";

export class WorkadventureBannerCommands extends IframeApiContribution<WorkadventureBannerCommands> {
    callbacks = [];

    /**
     * Open banner message with link
     *
     * {@link https://docs.workadventu.re/developer/map-scripting/references/api-ui/#open-the-banner | Website documentation}
     * @param bannerEvent
     * @returns
     */
    public openBanner(bannerEvent: BannerEvent): void {
        sendToWorkadventure({
            type: "openBanner",
            data: bannerEvent,
        });
    }

    /**
     * Close banner message
     * {@link https://docs.workadventu.re/developer/map-scripting/references/api-ui/#close-the-banner | Website documentation}
     * @returns
     */
    public closeBanner() {
        sendToWorkadventure({
            type: "closeBanner",
        });
    }
}

export default new WorkadventureBannerCommands();
