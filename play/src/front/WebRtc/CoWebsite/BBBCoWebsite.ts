import { get } from "svelte/store";
import { coWebsites } from "../../Stores/CoWebsiteStore";
import LL from "../../../i18n/i18n-svelte";
import meetingIcon from "../../Components/images/meeting.svg";
import { SimpleCoWebsite } from "./SimpleCoWebsite";

export class BBBCoWebsite extends SimpleCoWebsite {
    public onRemoved?: () => void;

    constructor(url: URL, allowApi?: boolean, allowPolicy?: string, widthPercent?: number, closable?: boolean) {
        // Remove all other BBB coWebsites
        coWebsites.keepOnly((coWebsite) => !(coWebsite instanceof BBBCoWebsite));

        // The signed join URL is personal. Keep it out of the tab and its sharing controls.
        super(url, allowApi, allowPolicy, widthPercent, closable, true);
        this.id = "bbb-meeting-" + this.id;
    }

    public getTitle(): string {
        return get(LL).cowebsite.bigBlueButton();
    }

    public getIcon(): string {
        return meetingIcon;
    }
}
