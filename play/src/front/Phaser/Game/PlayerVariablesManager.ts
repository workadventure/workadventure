import { SetPlayerVariableMessage_Scope } from "@workadventure/messages";
import type { SetPlayerVariableMessage } from "@workadventure/messages";
import { RoomConnection } from "../../Connection/RoomConnection";
import { iframeListener } from "../../Api/IframeListener";
import type { SetPlayerVariableEvent } from "../../Api/Events/SetPlayerVariableEvent";
import { localUserStore } from "../../Connection/LocalUserStore";
import type { PlayerVariable } from "../../Connection/LocalUserStore";

/**
 * Stores variables and provides a bridge between scripts and the pusher server.
 */
export class PlayerVariablesManager {
    private readonly guest?: {
        room: Map<string, PlayerVariable & { transient?: boolean }>;
        worldOverrides: Map<string, PlayerVariable | undefined>;
    };

    constructor(
        private roomConnection: Pick<RoomConnection, "emitPlayerSetVariable">,
        private _variables: Map<string, unknown>,
        private roomId: string,
        private worldId: string | undefined,
    ) {
        if (!localUserStore.isLogged()) {
            const room = localUserStore.getAllUserProperties(roomId);
            const world = worldId ? localUserStore.getAllUserProperties(worldId) : new Map<string, PlayerVariable>();
            this.guest = { room, worldOverrides: new Map() };
            // Resolve both scopes before broadcasting anything, including on reconnect.
            for (const [key, variable] of new Map([...world, ...room])) {
                this._variables.set(key, variable.value);
                if (variable.isPublic) {
                    this.roomConnection.emitPlayerSetVariable({
                        key,
                        value: variable.value,
                        persist: false,
                        public: true,
                        scope: room.has(key) ? "room" : "world",
                    });
                }
            }
        }
        iframeListener.registerAnswerer("setPlayerVariable", (event, source) => this.setVariable(event, source));
    }

    private setVariable(event: SetPlayerVariableEvent, source: MessageEventSource | null): void {
        const { key, value } = event;
        let effective = value;
        if (this.guest) {
            const world = event.scope === "world" ? this.worldId : undefined;
            const variable = value === undefined ? undefined : { value, isPublic: event.public };
            if (world) {
                if (event.persist) this.guest.worldOverrides.delete(key);
                else this.guest.worldOverrides.set(key, variable);
            } else if (variable) {
                this.guest.room.set(key, { ...variable, transient: !event.persist });
            } else {
                this.guest.room.delete(key);
            }
            if (event.persist) {
                const expire = event.ttl === undefined ? undefined : Date.now() + event.ttl * 1000;
                localUserStore.setUserProperty(key, value, world || this.roomId, event.public, expire);
            }
            const override = world ? this.guest.room.get(key) : undefined;
            if (override) {
                // Other tabs need the world write unless a saved room value also masks it there.
                if (override.transient && event.persist && !localUserStore.getUserProperty(key, this.roomId)) {
                    this.roomConnection.emitPlayerSetVariable(event);
                }
                if (source) iframeListener.correctPlayerVariable(source, key, override.value);
                return;
            }
            if (event.scope === "room" && value === undefined && this.worldId) {
                // Replace a stale public world value before removing the room override.
                const fallback = this.worldFallback(key);
                effective = fallback?.value;
                if (source && fallback) iframeListener.correctPlayerVariable(source, key, effective);
                this.publishWorldFallback(key, fallback);
            }
        }

        // A visibility, scope or TTL change must reach the server even for an identical value.
        this.roomConnection.emitPlayerSetVariable(event);
        this.applyValue(key, effective, source);
    }

    private worldFallback(key: string): PlayerVariable | undefined {
        // A hidden write in another tab changes storage without sending a room message.
        if (this.guest?.worldOverrides.has(key)) return this.guest.worldOverrides.get(key);
        return this.worldId ? localUserStore.getUserProperty(key, this.worldId) : undefined;
    }

    private publishWorldFallback(key: string, fallback: PlayerVariable | undefined): void {
        this.roomConnection.emitPlayerSetVariable({
            key,
            value: fallback?.isPublic ? fallback.value : undefined,
            public: !!fallback?.isPublic,
            persist: false,
            scope: "world",
        });
    }

    private applyValue(key: string, value: unknown, source: MessageEventSource | null): void {
        if (JSON.stringify(value) === JSON.stringify(this._variables.get(key))) return;
        this._variables.set(key, value);
        iframeListener.dispatchPlayerVariableToOtherIframes(key, value, source);
    }

    public updateVariable(setVariable: SetPlayerVariableMessage): void {
        const key = setVariable.name;
        const value = RoomConnection.unserializeVariable(setVariable.value);
        if (this.guest && setVariable.persist) {
            // Guest tabs receive raw writes. Authenticated tabs receive the server's resolved value.
            const variable = value === undefined ? undefined : { value, isPublic: setVariable.public };
            if (this.worldId && setVariable.scope === SetPlayerVariableMessage_Scope.WORLD) {
                // A connected guest outside this storage context can also send a world value.
                if (variable && !localUserStore.getUserProperty(key, this.worldId)) {
                    this.guest.worldOverrides.set(key, variable);
                } else {
                    this.guest.worldOverrides.delete(key);
                }
                this.applyValue(key, (this.guest.room.get(key) ?? variable)?.value, null);
            } else if (variable) {
                this.guest.room.set(key, variable);
                this.applyValue(key, value, null);
            } else {
                const removed = this.guest.room.delete(key);
                const fallback = this.worldFallback(key);
                if (removed && this.worldId) this.publishWorldFallback(key, fallback);
                this.applyValue(key, fallback?.value, null);
            }
            return;
        }
        this.applyValue(key, value, null);
    }

    public close(): void {
        iframeListener.unregisterAnswerer("setPlayerVariable");
    }

    get variables(): Map<string, unknown> {
        return this._variables;
    }

    /**
     * Set a player variable from the app (e.g. onboarding).
     * Same effect as WA.player.state.saveVariable() from the scripting API.
     */
    public setVariableFromApp(
        key: string,
        value: unknown,
        options: { persist?: boolean; public?: boolean; scope?: "room" | "world" } = {},
    ): void {
        const event: SetPlayerVariableEvent = {
            key,
            value,
            public: options.public ?? false,
            persist: options.persist ?? true,
            scope: options.scope ?? "world",
        };
        this.setVariable(event, null);
    }
}
