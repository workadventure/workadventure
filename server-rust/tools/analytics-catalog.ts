// Generate only rules applied to socket input. Server-generated rows never come from a client.
import { z } from "zod";
import { ANALYTICS_EVENTS } from "../../libs/messages/src/JsonMessages/AnalyticsEventCatalog";

function field(schema: z.ZodTypeAny): Record<string, unknown> {
    if (schema instanceof z.ZodOptional) return { ...field(schema.unwrap()), optional: true };
    if (schema instanceof z.ZodNullable) return { ...field(schema.unwrap()), nullable: true };
    if (schema instanceof z.ZodBoolean) return { type: "boolean" };
    if (schema instanceof z.ZodEnum) return { type: "enum", values: schema.options };
    if (schema instanceof z.ZodLiteral) return { type: "literal", value: schema.value };
    if (schema instanceof z.ZodString && schema._def.checks.every((check) => check.kind === "max")) {
        return { type: "string", maxLength: schema.maxLength ?? undefined };
    }
    if (schema instanceof z.ZodNumber) {
        const rule: Record<string, unknown> = { type: "number" };
        for (const check of schema._def.checks) {
            if (check.kind === "int") rule.integer = true;
            else if (check.kind === "min") rule[check.inclusive ? "minimum" : "exclusiveMinimum"] = check.value;
            else if (check.kind === "max" && check.inclusive) rule.maximum = check.value;
            else throw new Error(`Unsupported numeric check: ${check.kind}`);
        }
        return rule;
    }
    throw new Error(`Unsupported analytics field: ${schema._def.typeName}`);
}

function fields(schema: z.AnyZodObject) {
    return Object.fromEntries(Object.entries<z.ZodTypeAny>(schema.shape).map(([key, value]) => [key, field(value)]));
}

const out: Record<string, unknown> = {};
for (const [name, d] of Object.entries(ANALYTICS_EVENTS)) {
    out[name] = {
        source: d.source,
        ...(d.source !== "pusher" ? { properties: fields(d.properties) } : {}),
        ...("openProperties" in d
            ? {
                  openableBy: d.openableBy,
                  opensWith: d.opensWith ?? null,
                  minDurationMs: d.minDurationMs,
                  intervalFields: d.intervalFields,
                  ...(d.openableBy === "client" ? { openProperties: fields(d.openProperties) } : {}),
              }
            : {}),
    };
}
process.stdout.write(JSON.stringify(out, null, 1) + "\n");
