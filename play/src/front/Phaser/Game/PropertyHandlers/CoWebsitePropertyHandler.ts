import type { OpenFilePropertyData, OpenWebsitePropertyData } from "@workadventure/map-editor";
import { scriptUtils } from "../../../Api/ScriptUtils";
import type { CowebsiteOpenedAnalyticsContext } from "../../../Administration/CowebsiteAnalyticsProperties";
import { coWebsites } from "../../../Stores/CoWebsiteStore";
import { inOpenWebsite } from "../../../Stores/MediaStore";
import { popupStore } from "../../../Stores/PopupStore";
import type { CoWebsite } from "../../../WebRtc/CoWebsite/CoWebsite";
import { getImageCoWebsiteTitle, ImageCoWebsite, isImageCoWebsiteUrl } from "../../../WebRtc/CoWebsite/ImageCoWebsite";
import { SimpleCoWebsite } from "../../../WebRtc/CoWebsite/SimpleCoWebsite";
import { ON_ACTION_TRIGGER_ENTER } from "../../../WebRtc/LayoutManager";
import type { OpenCoWebsite } from "../GameMapPropertiesListener";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";
import type { EntityPropertyHandler } from "./EntityPropertyHandler";

/**
 * What openWebsite and openFile have in common: both open a link in a new tab or in a cowebsite, and an area
 * holding one closes the cowebsite it opened when the player leaves it.
 */
export abstract class CoWebsitePropertyHandler<Property extends OpenWebsitePropertyData | OpenFilePropertyData>
    implements AreaPropertyHandler<Property>, EntityPropertyHandler<Property>
{
    /** The cowebsites opened by the areas the player is in, by property id. */
    protected readonly openedByAreas = new Map<string, OpenCoWebsite>();
    /** The "press SPACE to open" popups shown by those areas, by property id. */
    protected readonly triggerPopups = new Map<string, string>();

    constructor(protected readonly scene: GameScene) {}

    public abstract onEnter(property: Property, context: AreaContext, abortSignal: AbortSignal): void;

    public abstract activate(property: Property): void | Promise<void>;

    /** An entity holding a property without a link has no button for it: there is nothing to open. */
    public canActivate(property: Property): boolean {
        return Boolean(property.link);
    }

    public onLeave(property: Property): void {
        if (!property.link) {
            return;
        }

        const coWebsite = this.openedByAreas.get(property.id)?.coWebsite;
        if (coWebsite) {
            coWebsites.remove(coWebsite);
        }
        this.openedByAreas.delete(property.id);
        inOpenWebsite.set(false);

        if (property.trigger == undefined || property.trigger === ON_ACTION_TRIGGER_ENTER) {
            return;
        }

        const popupId = this.triggerPopups.get(property.id);
        if (popupId === undefined) {
            return;
        }
        popupStore.removePopup(popupId);
        this.triggerPopups.delete(property.id);
    }

    /**
     * Closes what the areas opened. The handler outlives the areas listener, which is rebuilt when a tileset is
     * added to the map, so this does not end the handler.
     */
    public leaveAll(): void {
        for (const { coWebsite } of this.openedByAreas.values()) {
            if (coWebsite) {
                coWebsites.remove(coWebsite);
            }
        }
        this.openedByAreas.clear();
        this.triggerPopups.clear();
    }

    /**
     * Opens the cowebsite of an entity. The link is used as stored: areas run theirs through getWebsiteUrl(),
     * which adds the room token to Cards links but also strips Google's embedded=true, and entities never did.
     */
    protected openEntityCoWebsite(property: Property, url: URL): void {
        const coWebsite = this.createCoWebsite(property, url);
        try {
            coWebsites.add(coWebsite);
        } catch (error) {
            console.error("Error during loading a co-website: " + coWebsite.getUrl(), error);
        }
    }

    /** Opens the cowebsite of an area, once the player entered it, clicked its icon or accepted its popup. */
    protected openAreaCoWebsite(
        property: Property,
        coWebsiteOpen: OpenCoWebsite,
        analyticsContext: CowebsiteOpenedAnalyticsContext,
    ): void {
        let link = property.link ?? "";
        try {
            link = scriptUtils.getWebsiteUrl(link);
        } catch (e) {
            console.error("Error on getWebsiteUrl: ", e);
        }

        const coWebsite = this.createCoWebsite(property, new URL(link, this.scene.mapUrlFile));
        coWebsiteOpen.coWebsite = coWebsite;
        coWebsites.add(coWebsite, undefined, analyticsContext);
        popupStore.removePopup(coWebsiteOpen.actionId);

        //user in a zone with cowebsite opened or pressed SPACE to enter is a zone
        inOpenWebsite.set(true);
    }

    protected toCanonicalCowebsiteTargetUrl(link: string): string {
        let normalizedLink = link;
        try {
            normalizedLink = scriptUtils.getWebsiteUrl(link);
        } catch (error) {
            console.error("Error on getWebsiteUrl: ", error);
        }

        return new URL(normalizedLink, this.scene.mapUrlFile).toString();
    }

    private createCoWebsite(property: OpenWebsitePropertyData | OpenFilePropertyData, url: URL): CoWebsite {
        if (property.type === "openFile") {
            return isImageCoWebsiteUrl(url)
                ? new ImageCoWebsite(
                      url,
                      property.name ?? getImageCoWebsiteTitle(url),
                      property.width,
                      property.closable,
                      property.hideUrl,
                  )
                : new SimpleCoWebsite(url, false, property.policy, property.width, property.closable, property.hideUrl);
        }
        return new SimpleCoWebsite(
            url,
            property.allowAPI ?? false,
            property.policy,
            property.width,
            property.closable,
            property.hideUrl,
        );
    }
}
