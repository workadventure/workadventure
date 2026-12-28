import { coWebsites } from "../Stores/CoWebsiteStore";
import { inBbbStore } from "../Stores/MediaStore";
import { BBBCoWebsite } from "./CoWebsite/BBBCoWebsite";

class BBBFactory {
    private current?: symbol;

    public async join(
        meetingId: string,
        query: (id: string) => Promise<{ clientURL: string }>,
        signal: AbortSignal,
    ): Promise<void> {
        if (signal.aborted) return;
        const attempt = Symbol();
        this.current = attempt;
        const clearAvailability = () => {
            if (this.current !== attempt) return;
            this.current = undefined;
            inBbbStore.set(false);
        };
        const leave = () => {
            if (this.current !== attempt) return;
            clearAvailability();
            coWebsites.keepOnly((site) => !(site instanceof BBBCoWebsite));
        };
        signal.addEventListener("abort", leave, { once: true });
        inBbbStore.set(true);
        try {
            const id = await this.parametrizeMeetingId(meetingId);
            if (this.current !== attempt) return;
            const { clientURL } = await query(id);
            if (this.current !== attempt) return;
            this.open(clientURL, clearAvailability);
        } catch (error) {
            if (this.current !== attempt) return;
            leave();
            throw error;
        }
    }

    private open(clientURL: string, onRemoved: () => void) {
        const coWebsite = new BBBCoWebsite(
            new URL(clientURL),
            false,
            "microphone *; camera *; display-capture *; clipboard-read *; clipboard-write *; screen-wake-lock *;  fullscreen *; geolocation *; speaker-selection *;",
        );
        coWebsite.onRemoved = onRemoved;
        coWebsites.add(coWebsite);
    }

    /* Hashes a string with domain, instance and meetingId to get a unique
       meetingId for different server configurations without needing to edit
       bbbMeeting in the map properties.
    */
    public parametrizeMeetingId(meetingId: string) {
        const encoder = new TextEncoder();
        const domain = window.location.host;

        const match = /\/[_@]\/([^/]+)\//.exec(window.location.pathname);
        const instance = match?.[1] || "";

        const parametrizedMeetingId = domain + "/" + instance + "/" + meetingId;
        const encodedMeetingId = encoder.encode(parametrizedMeetingId);

        return crypto.subtle.digest("SHA-256", encodedMeetingId).then((hashBuffer) => {
            const hashedMeetingId = Array.from(new Uint8Array(hashBuffer))
                .map((b) => b.toString(16).padStart(2, "0"))
                .join("");
            return hashedMeetingId;
        });
    }
}

export const bbbFactory = new BBBFactory();
