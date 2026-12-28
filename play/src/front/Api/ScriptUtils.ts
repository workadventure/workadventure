import { CardsService, GoogleWorkSpaceService, KlaxoonService } from "@workadventure/shared-utils";
import { analyticsClient } from "../Administration/AnalyticsClient";
import { stripUrlToOrigin } from "../Administration/CowebsiteAnalyticsProperties";
import { gameManager } from "../Phaser/Game/GameManager";

class ScriptUtils {
    public openTab(url: string) {
        // Get URL from the website
        url = this.getWebsiteUrl(url);

        // Open the url in a new tab
        window.open(url);

        // Analytics tracking for opening a new tab
        analyticsClient.trackAdminEvent("scripting.website_opened", { url: stripUrlToOrigin(url) });
    }

    public goToPage(url: string) {
        // Test if the url is a valid URL
        // eslint-disable-next-line
        const urlPattern = /(?:https?):\/\/(\w+:?\w*)?(\S+)(:\d+)?(\/|\/([\w#!:.?+=&%!\-\/]))?/g;
        let urlToTrack = url;
        if (!urlPattern.test(url)) {
            // Update the url with the current origin
            urlToTrack = `${this.inIframe() ? window.parent.location.origin : window.location.origin}${urlToTrack}`;
        }
        // Analytics tracking for opening a new tab
        if (urlPattern.test(urlToTrack)) {
            analyticsClient.trackAdminEvent("scripting.website_opened", { url: stripUrlToOrigin(urlToTrack) });
        }

        window.location.href = url;
    }

    private inIframe() {
        try {
            return window.self !== window.top;
        } catch (e) {
            console.info("Error in checking if in iframe", e);
            return true;
        }
    }

    public getWebsiteUrl(url: string, destination: "browser" | "iframe" = "browser") {
        if (!url.startsWith("http://") && !url.startsWith("https://")) {
            // Relative URL, let's return right away.
            return url;
        }
        const urlApi = new URL(url);
        // Only links copied or opened outside the map should lose their embed parameters.
        if (destination === "browser") {
            if (KlaxoonService.isKlaxoonLink(urlApi)) {
                url = KlaxoonService.getKlaxoonBasicUrl(urlApi);
            }
            if (GoogleWorkSpaceService.isEmbedableGooglWorkSapceLink(urlApi)) {
                url = GoogleWorkSpaceService.getGoogleWorkSpaceBasicUrl(urlApi);
            }
        }

        if (CardsService.isCardsLink(urlApi)) {
            let userRoomToken: string | undefined;
            try {
                userRoomToken = gameManager.getCurrentGameScene().connection?.userRoomToken;
            } catch (error) {
                // No game scene mid-transition. A Cards link without its token beats throwing:
                console.info("Could not resolve the room token of a Cards link", error);
            }
            url = CardsService.getCardsLink(urlApi, userRoomToken);
        }

        return url;
    }
}

export const scriptUtils = new ScriptUtils();
