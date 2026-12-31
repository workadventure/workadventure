import { z } from "zod";
import { get } from "svelte/store";
import type { JitsiRoomConfigData } from "@workadventure/map-editor";
import { inJitsiStore, requestedCameraState, requestedMicrophoneState } from "../../Stores/MediaStore";
import { jitsiMeetingEnded } from "../JitsiMeetingAnalytics";
import LL from "../../../i18n/i18n-svelte";
import jitsiIcon from "../../Components/images/jitsi.png";
import type { CoWebsite } from "./CoWebsite";
import { SimpleCoWebsite } from "./SimpleCoWebsite";

export const JitsiConfig = z
    .object({
        startWithAudioMuted: z.boolean().optional(),
        startWithVideoMuted: z.boolean().optional(),
        prejoinPageEnabled: z.boolean().optional(),
        prejoinConfig: z
            .object({
                enabled: z.boolean().optional(),
            })
            .passthrough()
            .optional(),
        disableDeepLinking: z.boolean().optional(),
        gravatar: z
            .object({
                baseUrl: z.string().optional(),
                disabled: z.boolean().optional(),
            })
            .optional(),
    })
    .passthrough();

type JitsiConfig = z.infer<typeof JitsiConfig>;

export interface JitsiOptions {
    jwt?: string;
    roomName: string;
    width: string;
    height: string;
    parentNode: HTMLElement;
    configOverwrite: JitsiConfig;
    interfaceConfigOverwrite: typeof defaultInterfaceConfig;
    onload?: () => void;
}

export interface JitsiApi {
    executeCommand: (command: string, ...args: Array<unknown>) => void;
    addListener: (type: string, callback: Function) => void; // eslint-disable-line @typescript-eslint/no-unsafe-function-type
    removeListener: (type: string, callback: Function) => void; //eslint-disable-line @typescript-eslint/no-unsafe-function-type
    getParticipantsInfo(): { displayName: string; participantId: string }[];
    dispose: () => void;
}

declare global {
    interface Window {
        JitsiMeetExternalAPI: new (domain: string, options: JitsiOptions) => JitsiApi;
    }
}

const getDefaultConfig = (): JitsiConfig => {
    return {
        startWithAudioMuted: !get(requestedMicrophoneState),
        startWithVideoMuted: !get(requestedCameraState),
        // Older Jitsi Meet versions read prejoinPageEnabled, newer ones read prejoinConfig.enabled.
        prejoinPageEnabled: false,
        prejoinConfig: {
            enabled: false,
        },
        disableDeepLinking: false,
        gravatar: {
            disabled: true,
        },
    };
};

export const mergeConfig = (config?: object) => {
    const currentDefaultConfig = getDefaultConfig();
    if (!config) {
        return currentDefaultConfig;
    }

    const parsedConfig = JitsiConfig.parse(config);
    // A map enabling the prejoin page through either option enables it on every Jitsi Meet version.
    const prejoinEnabled = parsedConfig.prejoinPageEnabled === true || parsedConfig.prejoinConfig?.enabled === true;

    return {
        ...currentDefaultConfig,
        ...config,
        startWithAudioMuted: parsedConfig.startWithAudioMuted ? true : currentDefaultConfig.startWithAudioMuted,
        startWithVideoMuted: parsedConfig.startWithVideoMuted ? true : currentDefaultConfig.startWithVideoMuted,
        prejoinPageEnabled: prejoinEnabled,
        // Keeps the map's other prejoin settings, such as hideDisplayName.
        prejoinConfig: { ...parsedConfig.prejoinConfig, enabled: prejoinEnabled },
    };
};

export const defaultInterfaceConfig = {
    SHOW_CHROME_EXTENSION_BANNER: false,
    MOBILE_APP_PROMO: false,

    HIDE_INVITE_MORE_HEADER: true,
    DISABLE_JOIN_LEAVE_NOTIFICATIONS: true,
    DISABLE_VIDEO_BACKGROUND: true,

    // Note: hiding brand does not seem to work, we probably need to put this on the server side.
    SHOW_BRAND_WATERMARK: false,
    SHOW_JITSI_WATERMARK: false,
    SHOW_POWERED_BY: false,
    SHOW_PROMOTIONAL_CLOSE_PAGE: false,
    SHOW_WATERMARK_FOR_GUESTS: false,

    TOOLBAR_BUTTONS: [
        "microphone",
        "camera",
        "closedcaptions",
        "desktop",
        /*'embedmeeting',*/ "fullscreen",
        "fodeviceselection",
        "hangup",
        "profile",
        "chat",
        "recording",
        "livestreaming",
        "etherpad",
        "shareaudio",
        "noisesuppression",
        "sharedvideo",
        "settings",
        "raisehand",
        "videoquality",
        "filmstrip",
        /*'invite',*/ "feedback",
        "stats",
        "shortcuts",
        "tileview",
        "videobackgroundblur",
        "select-background",
        "download",
        "help",
        "mute-everyone" /*'security'*/,
    ],
};

export class JitsiCoWebsite extends SimpleCoWebsite {
    constructor(
        url: URL,
        widthPercent: number | undefined,
        closable: boolean | undefined,
        // FIXME: unused private variables.
        public roomName: string,
        private playerName: string,
        private _jwt: string | undefined,
        public readonly jitsiConfig: JitsiRoomConfigData | undefined,
        public readonly jitsiInterfaceConfig: object | undefined,
        public readonly jitsiRoomAdminTag: string | null,
        hideUrl?: boolean,
    ) {
        const base = new URL(url.href);
        base.pathname = base.pathname.replace(/\/?$/, "/");
        base.search = "";
        base.hash = "";
        super(base, false, undefined, widthPercent, closable, hideUrl);
    }

    public get jwt(): string | undefined {
        return this._jwt;
    }

    public getJitsiDomain(): string {
        return this.url.toString();
    }

    public getJitsiApiDomain(): string {
        // Jitsi adds its own scheme and a slash before the room name.
        return this.url.host + this.url.pathname.slice(0, -1);
    }

    public getUrl(): URL {
        const link = new URL(this.url.href);
        link.pathname += this.roomName;
        return link;
    }

    public getTitle(): string {
        return get(LL).cowebsite.jitsi();
    }

    public getIcon(): string {
        return jitsiIcon;
    }

    public shouldCloseOnOpenInNewTab(): boolean {
        return true;
    }

    public onRemoved(remaining: ReadonlyArray<CoWebsite>): void {
        if (!remaining.some((coWebsite) => coWebsite instanceof JitsiCoWebsite)) {
            inJitsiStore.set(false);
            jitsiMeetingEnded();
        }
    }
}
