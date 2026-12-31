import { Gauge } from "prom-client";
import type { Space } from "../Model/Space";
import { clientEventsEmitter } from "./ClientEventsEmitter";

type MediaCounts = { publishers: number; watchers: number };

class GaugeManager {
    private nbClientsGauge: Gauge<string>;
    private nbClientsPerRoomGauge: Gauge<string>;
    private nbRoomsGauge: Gauge<string>;
    private nbSpacesGauge: Gauge<string>;
    private nbPublishersPerWorldGauge: Gauge<string>;
    private nbWatchersPerWorldGauge: Gauge<string>;

    private readonly spaceStats = new WeakMap<Space, MediaCounts>();
    private readonly worldStats = new Map<string, MediaCounts>();
    private clientsPerRoom: Map<string, number> = new Map();

    constructor() {
        this.nbRoomsGauge = new Gauge({
            name: "workadventure_nb_rooms",
            help: "Number of active rooms",
        });
        this.nbClientsGauge = new Gauge({
            name: "workadventure_nb_sockets",
            help: "Number of connected sockets",
            labelNames: [],
        });
        this.nbClientsPerRoomGauge = new Gauge({
            name: "workadventure_nb_clients_per_room",
            help: "Number of clients per room",
            labelNames: ["room"] as const,
        });

        this.nbSpacesGauge = new Gauge({
            name: "workadventure_nb_spaces",
            help: "Number of active spaces",
        });

        this.nbPublishersPerWorldGauge = new Gauge({
            name: "workadventure_nb_publishers_per_space",
            help: "Number of publishers per world",
            labelNames: ["world"] as const,
        });

        this.nbWatchersPerWorldGauge = new Gauge({
            name: "workadventure_nb_watchers_per_world",
            help: "Number of watchers per world",
            labelNames: ["world"] as const,
        });

        // It's ok to never unsubscribe from these subjects, as they live as long as the server
        /* eslint rxjs/no-ignored-subscription: "off", svelte/no-ignored-unsubscribe: "off" */

        clientEventsEmitter.spaceUpdatedSubject.subscribe((space: Space) => {
            this.updateWorldMetrics(space, space.nbPublishers, space.nbWatchers);
        });

        clientEventsEmitter.newSpaceSubject.subscribe(() => {
            this.nbSpacesGauge.inc();
        });

        clientEventsEmitter.deleteSpaceSubject.subscribe((space: Space) => {
            this.nbSpacesGauge.dec();
            this.updateWorldMetrics(space, 0, 0);
        });

        clientEventsEmitter.clientJoinSubject.subscribe(({ clientUUid, roomId }) => {
            this.nbClientsGauge.inc();
            this.nbClientsPerRoomGauge.inc({ room: roomId });

            // Track the count internally
            const currentCount = this.clientsPerRoom.get(roomId) ?? 0;
            this.clientsPerRoom.set(roomId, currentCount + 1);
        });

        clientEventsEmitter.clientLeaveSubject.subscribe(({ clientUUid, roomId }) => {
            this.nbClientsGauge.dec();

            // Track the count internally
            const currentCount = this.clientsPerRoom.get(roomId) ?? 0;
            const newCount = Math.max(0, currentCount - 1);

            if (newCount === 0) {
                // Remove the gauge label when it reaches 0
                this.clientsPerRoom.delete(roomId);
                this.nbClientsPerRoomGauge.remove({ room: roomId });
            } else {
                this.clientsPerRoom.set(roomId, newCount);
                this.nbClientsPerRoomGauge.dec({ room: roomId });
            }
        });
    }

    private updateWorldMetrics(space: Space, publishers: number, watchers: number): void {
        const previous = this.spaceStats.get(space);
        const publisherDelta = publishers - (previous?.publishers ?? 0);
        const watcherDelta = watchers - (previous?.watchers ?? 0);
        if (!publisherDelta && !watcherDelta) return;

        if (publishers || watchers) {
            this.spaceStats.set(space, { publishers, watchers });
        } else {
            this.spaceStats.delete(space);
        }

        const { world } = space;
        const totals = this.worldStats.get(world) ?? { publishers: 0, watchers: 0 };
        totals.publishers += publisherDelta;
        totals.watchers += watcherDelta;
        if (totals.publishers === 0 && totals.watchers === 0) {
            this.worldStats.delete(world);
            this.nbPublishersPerWorldGauge.remove({ world });
            this.nbWatchersPerWorldGauge.remove({ world });
            return;
        }

        this.worldStats.set(world, totals);
        this.nbPublishersPerWorldGauge.set({ world }, totals.publishers);
        this.nbWatchersPerWorldGauge.set({ world }, totals.watchers);
    }

    incNbRoomGauge(): void {
        this.nbRoomsGauge.inc();
    }
    decNbRoomGauge(): void {
        this.nbRoomsGauge.dec();
    }
}

export const gaugeManager = new GaugeManager();
