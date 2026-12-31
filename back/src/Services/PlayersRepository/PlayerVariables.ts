/**
 * The list of variables attached to a user
 */
import { PLAYER_VARIABLES_MAX_TTL } from "../../Enum/EnvironmentVariable";
import type { PlayersVariablesRepositoryInterface, VariableWithScope } from "./PlayersVariablesRepositoryInterface";

type WriteContext = { author: boolean; now: number };

export class PlayerVariables {
    private roomVariables!: Map<string, VariableWithScope>;
    private worldVariables: Map<string, VariableWithScope> | undefined;
    // This is a map of worldVariables + roomVariables. Can be undefined if it needs to be recomputed.
    private allVariables: Map<string, VariableWithScope> | undefined;
    private readonly roomKey: string;
    private readonly worldKey: string | undefined;

    constructor(
        subject: string,
        roomUrl: string,
        worldUrl: string | undefined,
        private repository: PlayersVariablesRepositoryInterface,
        private isLogged: boolean,
    ) {
        this.roomKey = `pr_${subject}_|@|_${roomUrl}`;
        if (worldUrl) {
            this.worldKey = `pw_${subject}_|@|_${worldUrl}`;
        }
    }

    public async load(): Promise<void> {
        if (!this.isLogged) {
            this.allVariables = undefined;
            this.roomVariables = new Map();
            this.worldVariables = this.worldKey ? new Map() : undefined;
            return;
        }
        [this.roomVariables, this.worldVariables] = await Promise.all([
            this.repository.loadVariables(this.roomKey),
            this.worldKey ? this.repository.loadVariables(this.worldKey) : undefined,
        ]);
        // A field can expire while the other hash is still loading. Resolve both scopes at admission.
        const now = Date.now();
        for (const variables of [this.roomVariables, this.worldVariables]) {
            if (!variables) continue;
            for (const [name, variable] of variables) {
                if (variable.expiresAt !== undefined && variable.expiresAt <= now) variables.delete(name);
            }
        }
        this.allVariables = undefined;
    }

    public getVariable(name: string): VariableWithScope | undefined {
        return this.roomVariables.get(name) ?? this.worldVariables?.get(name);
    }

    public overridesWorld(name: string): boolean {
        return this.worldVariables !== undefined && this.roomVariables.has(name);
    }

    public getVariables(): Map<string, VariableWithScope> {
        if (this.allVariables === undefined) {
            if (this.worldVariables === undefined) {
                this.allVariables = this.roomVariables;
            } else {
                this.allVariables = new Map([...this.worldVariables.entries(), ...this.roomVariables.entries()]);
            }
        }
        return this.allVariables;
    }

    public async saveRoomVariable(
        key: string,
        value: string,
        isPublic: boolean,
        ttl: number | undefined,
        persist: boolean,
        context: WriteContext = { author: true, now: Date.now() },
    ): Promise<void> {
        return this.save(this.roomVariables, this.roomKey, key, value, isPublic, ttl, persist, context);
    }

    public async saveWorldVariable(
        key: string,
        value: string,
        isPublic: boolean,
        ttl: number | undefined,
        persist: boolean,
        context: WriteContext = { author: true, now: Date.now() },
    ): Promise<void> {
        if (this.worldKey === undefined || this.worldVariables === undefined) {
            // We are not part of a world. We shall fallback to the room.
            return this.saveRoomVariable(key, value, isPublic, ttl, persist, context);
        }

        return this.save(this.worldVariables, this.worldKey, key, value, isPublic, ttl, persist, context);
    }

    private async save(
        variables: Map<string, VariableWithScope>,
        hash: string,
        key: string,
        value: string,
        isPublic: boolean,
        ttl: number | undefined,
        persist: boolean,
        { author, now }: WriteContext,
    ): Promise<void> {
        // Keep the previous visibility until a write resolves the two scopes.
        const other = variables === this.roomVariables ? this.worldVariables : this.roomVariables;
        const deadline = other?.get(key)?.expiresAt;
        if (deadline !== undefined && deadline <= now) other?.delete(key);

        const expiresAt = persist && this.isLogged ? this.expiration(ttl, now) : undefined;
        if (value === "") {
            variables.delete(key);
        } else {
            variables.set(key, { value, isPublic, expiresAt });
        }
        this.allVariables = undefined;
        if (author && persist && this.isLogged) {
            await this.repository.saveVariable(hash, key, value, isPublic, expiresAt);
        }
    }

    private expiration(ttl: number | undefined, now: number): number | undefined {
        if (PLAYER_VARIABLES_MAX_TTL >= 0) {
            ttl = Math.min(ttl ?? PLAYER_VARIABLES_MAX_TTL, PLAYER_VARIABLES_MAX_TTL);
        }
        return ttl === undefined
            ? undefined
            : Math.min(Number.MAX_SAFE_INTEGER, now + Math.floor(Math.max(0, ttl) * 1000));
    }
}
