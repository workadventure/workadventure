import type {
    LoadVariablesReturn,
    PlayersVariablesRepositoryInterface,
    VariableWithScope,
} from "./PlayersVariablesRepositoryInterface";

export class VoidPlayersVariablesRepository implements PlayersVariablesRepositoryInterface {
    loadVariables(): LoadVariablesReturn {
        return Promise.resolve(new Map<string, VariableWithScope>());
    }

    saveVariable(): Promise<void> {
        return Promise.resolve();
    }
}
