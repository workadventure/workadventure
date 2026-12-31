export interface VariableWithScope {
    value: string;
    isPublic: boolean;
    expiresAt?: number;
}

export type LoadVariablesReturn = Promise<Map<string, VariableWithScope>>;

export interface PlayersVariablesRepositoryInterface {
    loadVariables(hashKey: string): LoadVariablesReturn;

    /** An empty value deletes the field. Expiry is an absolute Unix timestamp in milliseconds. */
    saveVariable(redisKey: string, key: string, value: string, isPublic: boolean, expire?: number): Promise<void>;
}
