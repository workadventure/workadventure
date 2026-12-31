import jsonpatch, { type Operation } from "fast-json-patch";

function pointerExists(document: unknown, path: string): boolean {
    if (path === "") {
        return true;
    }
    if (!path.startsWith("/") || /~(?![01])/.test(path)) {
        throw new Error("Invalid JSON pointer");
    }
    let current = document;
    for (const token of path.substring(1).split("/")) {
        const key = token.replaceAll("~1", "/").replaceAll("~0", "~");
        if (Array.isArray(current) && key !== "-" && (!/^(0|[1-9][0-9]*)$/.test(key) || Number(key) > current.length)) {
            throw new Error("Invalid array index");
        }
        if (current === null || typeof current !== "object" || !Object.hasOwn(current, key)) {
            return false;
        }
        current = (current as Record<string, unknown>)[key];
    }
    return true;
}

export function applyWamPatch<T>(document: T, operations: Operation[]): T {
    let result = structuredClone(document);
    for (const [index, operation] of operations.entries()) {
        pointerExists(result, operation.path);
        if (operation.op === "move" || operation.op === "copy") {
            if (!pointerExists(result, operation.from)) {
                throw new Error("Missing JSON Patch source");
            }
            if (operation.op === "move" && operation.from === operation.path) {
                continue;
            }
            if (operation.op === "move" && operation.path.startsWith(operation.from + "/")) {
                throw new Error("Cannot move a value into its own descendant");
            }
        }
        // Keep library validation and prototype protection enabled. Each pointer addresses the previous result.
        result = jsonpatch.applyOperation(result, operation, true, true, true, index).newDocument;
    }
    return result;
}
