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
    private readonly guest?: { room: Map<string, PlayerVariable>; world: Map<string, PlayerVariable> };

    constructor(
        private roomConnection: Pick<RoomConnection, "emitPlayerSetVariable">,
        private _variables: Map<string, unknown>,
        private roomId: string,
        private worldId: string | undefined,
    ) {
        if (!localUserStore.isLogged()) {
            const room = localUserStore.getAllUserProperties(roomId);
            const world = worldId ? localUserStore.getAllUserProperties(worldId) : new Map<string, PlayerVariable>();
            this.guest = { room, world };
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
            const scope = world ? this.guest.world : this.guest.room;
            if (value === undefined) scope.delete(key);
            else scope.set(key, { value, isPublic: event.public });
            if (event.persist) {
                const expire = event.ttl === undefined ? undefined : Date.now() + event.ttl * 1000;
                localUserStore.setUserProperty(key, value, world || this.roomId, event.public, expire);
            }
            if (world && this.guest.room.has(key)) return;
            if (event.scope === "room" && value === undefined && this.worldId) {
                // Replace a stale public world value before removing the room override.
                const fallback = this.guest.world.get(key);
                effective = fallback?.value;
                this.roomConnection.emitPlayerSetVariable({
                    key,
                    value: fallback?.isPublic ? effective : undefined,
                    public: !!fallback?.isPublic,
                    persist: false,
                    scope: "world",
                });
            }
        }

        // A visibility, scope or TTL change must reach the server even for an identical value.
        this.roomConnection.emitPlayerSetVariable(event);
        this.applyValue(key, effective, source);
    }

    private applyValue(key: string, value: unknown, source: MessageEventSource | null): void {
        if (JSON.stringify(value) === JSON.stringify(this._variables.get(key))) return;
        this._variables.set(key, value);
        iframeListener.dispatchPlayerVariableToOtherIframes(key, value, source);
    }

    public updateVariable(setVariable: SetPlayerVariableMessage): void {
        this.applyValue(setVariable.name, RoomConnection.unserializeVariable(setVariable.value), null);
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
