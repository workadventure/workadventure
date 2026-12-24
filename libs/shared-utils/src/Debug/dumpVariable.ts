/* eslint-disable @typescript-eslint/no-unsafe-member-access, @typescript-eslint/no-explicit-any */

export function dumpVariable(variable: unknown, customReplacer?: (value: unknown, path: string) => unknown): string {
    type QueueItem = {
        value: unknown;
        path: string;
        depth: number;
        parentNode: OutputNode | null;
    };

    interface OutputNode {
        line: string;
        children: OutputNode[];
        depth: number;
    }

    const queue: QueueItem[] = [{ value: variable, path: "root", depth: 0, parentNode: null }];
    const visited = new Map<unknown, string>();
    let rootNode = null as OutputNode | null;

    while (queue.length > 0) {
        const { value: originalValue, path, depth, parentNode } = queue.shift()!;

        let value = originalValue;
        if (customReplacer) {
            value = customReplacer(value, path);
        }

        if (typeof value === "function") {
            // Handle functions by outputting a placeholder without the body
            const functionName = value.name ? `: ${value.name}` : "";
            addNode(`${path}: [Function${functionName}]`, depth, parentNode);
        } else if (value !== null && typeof value === "object") {
            if (visited.has(value)) {
                const originalPath = visited.get(value);
                addNode(`${path}: [Circular Reference to ${originalPath}]`, depth, parentNode);
            } else {
                visited.set(value, path);
                const typeName = getTypeName(value);
                const currentNode = addNode(`${path}: ${typeName}`, depth, parentNode);

                // Enqueue child properties based on type
                if (value instanceof Map) {
                    let index = 0;
                    for (const [key, val] of value) {
                        let keyPath: string;
                        if (typeof key === "string") {
                            keyPath = `${path}.${key}`;
                        } else {
                            keyPath = `${path}[entry${index}]`;
                            // Add key representation as a child node
                            const keyNode: OutputNode = {
                                line: `${keyPath}.key: ${String(key)}`,
                                children: [],
                                depth: depth + 1,
                            };
                            currentNode.children.push(keyNode);
                            // Update the path for the value
                            keyPath = `${keyPath}.value`;
                        }

                        queue.push({
                            value: val,
                            path: keyPath,
                            depth: depth + 1,
                            parentNode: currentNode,
                        });
                        index++;
                    }
                } else if (value instanceof Set) {
                    let index = 0;
                    for (const item of value) {
                        queue.push({
                            value: item,
                            path: `${path}[${index}]`,
                            depth: depth + 1,
                            parentNode: currentNode,
                        });
                        index++;
                    }
                } else if (isIterable(value) && !(value instanceof String)) {
                    let index = 0;
                    for (const item of value) {
                        queue.push({
                            value: item,
                            path: `${path}[${index}]`,
                            depth: depth + 1,
                            parentNode: currentNode,
                        });
                        index++;
                    }
                } else {
                    // Regular object properties
                    for (const key in value) {
                        if (Object.prototype.hasOwnProperty.call(value, key)) {
                            queue.push({
                                value: (value as any)[key],
                                path: `${path}.${key}`,
                                depth: depth + 1,
                                parentNode: currentNode,
                            });
                        }
                    }
                }
            }
        } else {
            // Handle primitive values
            addNode(`${path}: ${String(value)}`, depth, parentNode);
        }
    }

    // Depth-first traversal to produce output lines
    const outputLines: string[] = [];

    function traverse(node: OutputNode) {
        const indent = "  ".repeat(node.depth);
        outputLines.push(indent + node.line);
        for (const child of node.children) {
            traverse(child);
        }
    }

    if (rootNode) {
        traverse(rootNode);
    }

    return outputLines.join("\n");

    // Helper functions
    function addNode(line: string, depth: number, parentNode: OutputNode | null): OutputNode {
        const node: OutputNode = { line, children: [], depth };
        if (parentNode) {
            parentNode.children.push(node);
        } else {
            rootNode = node;
        }
        return node;
    }

    function isIterable(obj: unknown): obj is Iterable<unknown> {
        return obj != null && typeof (obj as any)[Symbol.iterator] === "function";
    }

    function getTypeName(obj: unknown): string {
        if (obj instanceof Map) {
            return "Map";
        } else if (obj instanceof Set) {
            return "Set";
        } else if (Array.isArray(obj)) {
            return "Array";
        } else if (obj !== null && typeof obj === "object" && obj.constructor && obj.constructor.name) {
            return obj.constructor.name;
        } else {
            return typeof obj;
        }
    }
}
