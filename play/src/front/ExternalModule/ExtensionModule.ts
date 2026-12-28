import type { AvailabilityStatus, ExternalModuleMessage, OauthRefreshToken } from "@workadventure/messages";
import type { Readable, Updater } from "svelte/store";
import type { CalendarEventInterface, CalendarSourceInterface, TodoListInterface } from "@workadventure/shared-utils";
import type { AreaData, AreaDataProperties } from "@workadventure/map-editor";
import type { Observable } from "rxjs";
import { z } from "zod";
import type { OpenCoWebsiteObject } from "../Chat/Utils";
import type { SpaceRegistryInterface } from "../Space/SpaceRegistry/SpaceRegistryInterface";
import type { ExternalComponentZones } from "../Stores/Utils/externalSvelteComponentService";
import type { HasPlayerMovedInterface } from "../Api/Events/HasPlayerMovedInterface";
import type { WorkAdventureComponent, WorkAdventureComponentProps } from "../../types/component";

export interface ExternalSvelteComponentServiceInterface {
    addComponentToZone(
        zone: ExternalComponentZones,
        key: string,
        componentType: WorkAdventureComponent,
        props?: WorkAdventureComponentProps,
    ): void;
    removeComponentFromZone(zone: ExternalComponentZones, key: string): void;
}

export interface ExtensionModuleOptions {
    workadventureStatusStore: Readable<AvailabilityStatus>;
    userAccessToken: string;
    roomId: string;
    externalModuleMessage: Observable<ExternalModuleMessage>;
    externalSvelteComponent: ExternalSvelteComponentServiceInterface;
    onExtensionModuleStatusChange: (workAdventureNewStatus: AvailabilityStatus) => void;
    openCoWebSite: (openCoWebsiteObject: OpenCoWebsiteObject, source: MessageEventSource | null) => { id: string };
    closeCoWebsite: (id: string) => unknown;
    adminUrl?: string;
    getOauthRefreshToken?: (
        tokenToRefresh: string,
        provider?: string,
        userIdentifier?: string,
    ) => Promise<OauthRefreshToken>;
    spaceRegistry?: SpaceRegistryInterface;
    calendarEventsStoreUpdate?: (this: void, updater: Updater<Map<string, CalendarEventInterface>>) => void;
    /** Publishes the calendars of the user's account, so the agenda can list them and the user pick the ones shown. */
    calendarSourcesStoreUpdate?: (this: void, updater: Updater<Map<string, CalendarSourceInterface>>) => void;
    /**
     * The user's choice of calendars (see isCalendarShown). A module reads only the calendars shown, and reads again
     * when the choice changes.
     */
    calendarSelectionStore?: Readable<Record<string, boolean>>;
    todoListStoreUpdate?: (this: void, updater: Updater<Map<string, TodoListInterface>>) => void;
    openErrorScreen?(error: Error): void;
    logoutCallback?(): void;
    showComponentInChat(component: WorkAdventureComponent, props?: WorkAdventureComponentProps): void;
    onPlayerMovementEnded?: (callback: (event: HasPlayerMovedInterface) => void) => void;
}

export interface ExtensionModuleAreaProperty {
    AreaPropertyEditor: WorkAdventureComponent;
    AddAreaPropertyButton: WorkAdventureComponent;
    handleAreaPropertyOnEnter: (area: AreaData, signal: AbortSignal) => void;
    handleAreaPropertyOnLeave: (area?: AreaData) => void;
    shouldDisplayButton: (areaProperties: AreaDataProperties) => boolean;
    /** This area property opens a meeting: an area holds only one. */
    isMeeting?: boolean;
}

export interface ExtensionModule {
    id: string;
    init: (roomMetadata: unknown, options: ExtensionModuleOptions) => void;
    destroy: () => void;
    areaMapEditor?: () => { [key: string]: ExtensionModuleAreaProperty } | undefined;
    components?: () => WorkAdventureComponent[];
    calendarSynchronised: boolean;
    todoListSynchronized: boolean;
}

export const RoomMetadataType = z.object({
    player: z
        .object({
            accessTokens: z
                .array(
                    z.object({
                        token: z.string(),
                        provider: z.string(),
                        scopes: z
                            .string()
                            .optional()
                            .nullable()
                            .describe("Scopes associated with the token, separated by spaces"),
                    }),
                )
                .optional(),
        })
        .optional(),
    modules: z.string().array(),
});

export type RoomMetadataType = z.infer<typeof RoomMetadataType>;
