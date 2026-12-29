import { z } from "zod";
import {
    AbsoluteOrRelativeUrl,
    BoolAsString,
    emptyStringToDefault,
    emptyStringToUndefined,
    PositiveIntAsString,
    SentryTracesSampleRate,
    toBool,
    toNumber,
} from "@workadventure/shared-utils/src/EnvironmentVariables/EnvironmentVariableUtils";

function concurrencyLimit(fallback: number) {
    return PositiveIntAsString.optional()
        .transform((val) => toNumber(val, fallback))
        .refine((value) => Number.isSafeInteger(value) && value > 0, "Expected a positive safe integer");
}

function parseJsonBodyLimit(value: string, ctx: z.RefinementCtx): number {
    const match = /^\+?(\d+(?:\.\d*)?|\.\d+)\s*([kmgtp]?b)?$/i.exec(value.trim());
    if (match) {
        const unit = match[2]?.toLowerCase() ?? "b";
        const exponent = ["b", "kb", "mb", "gb", "tb", "pb"].indexOf(unit);
        const bytes = Math.floor(Number(match[1]) * 1024 ** exponent);
        if (Number.isSafeInteger(bytes)) return bytes;
    }
    ctx.addIssue({
        code: z.ZodIssueCode.custom,
        message: "Expected a nonnegative size in bytes, KB, MB, GB, TB or PB within the safe integer range",
    });
    return z.NEVER;
}

export const EnvironmentVariables = z.object({
    API_URL: z.string().min(1).describe("The URI(s) of the back server"),
    AWS_ACCESS_KEY_ID: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("AWS access key ID for S3 storage. If empty, local storage is used instead."),
    AWS_SECRET_ACCESS_KEY: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("AWS secret access key for S3 storage. If empty, local storage is used instead."),
    AWS_DEFAULT_REGION: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("AWS region for S3 storage (e.g., 'us-east-1', 'eu-west-1')"),
    AWS_BUCKET: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("S3 bucket name for map storage. If empty, local storage is used instead."),
    AWS_URL: z
        .string()
        .url()
        .or(z.literal(""))
        .optional()
        .transform(emptyStringToUndefined)
        .describe("URL of the S3 endpoint."),
    S3_MAX_PARALLEL_REQUESTS: concurrencyLimit(50).describe(
        "Maximum concurrent S3 requests. Must be a positive safe integer. Defaults to 50.",
    ),
    S3_CONNECTION_TIMEOUT: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 5000))
        .describe("The timeout in milliseconds for the S3 connection in milliseconds. Defaults to 5000 (5 seconds)."),
    S3_REQUEST_TIMEOUT: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 60000))
        .describe("The timeout in milliseconds for the S3 requests in milliseconds. Defaults to 60000 (60 seconds)."),
    //UPLOADER_AWS_SIGNED_URL_EXPIRATION: PositiveIntAsString.optional(),
    S3_UPLOAD_CONCURRENCY_LIMIT: concurrencyLimit(100).describe(
        "Maximum concurrent S3 uploads. Must be a positive safe integer. Defaults to 100.",
    ),
    MAX_UNCOMPRESSED_SIZE: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 1024 * 1024 * 1024))
        .describe(
            "The maximum size of an uploaded file. This the total size of the uncompressed file (not the ZIP file). Defaults to 1GB",
        ),
    USE_DOMAIN_NAME_IN_PATH: BoolAsString.optional()
        .transform((val) => toBool(val, false))
        .describe("If true, the domain name will be used as a top level directory when fetching/storing files"),
    PATH_PREFIX: z
        .string()
        .optional()
        .describe(
            "The prefix to strip if a reverse proxy is proxying calls to the map-storage from a path, e.g. /map-storage",
        )
        .transform((value) => value?.replace(/\/+$/, "") || undefined),
    GRPC_BIND_HOST: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe(
            "Bind host for the map-storage gRPC server. Defaults to `[::]` (all IPv6 and IPv4 addresses). Set to `0.0.0.0` if the kernel of the host has no IPv6, or the server fails to start. This server has no authentication: its port must not be reachable from outside your internal network, over IPv6 as well as IPv4.",
        ),
    STORAGE_DIRECTORY: z
        .string()
        .optional()
        .transform(emptyStringToDefault("./public"))
        .describe("Storage directory for the maps on physical disk. Used if S3 storage is not configured."),
    CACHE_CONTROL: z
        .string()
        .optional()
        .transform(emptyStringToDefault("public, s-max-age=10"))
        .describe(
            'The cache-control HTTP header to be used for "normal" resources. Note: resources containing a hash in the name will be set to "immutable", whatever this setting is.',
        ),
    ENABLE_WEB_HOOK: BoolAsString.optional()
        .transform((val) => toBool(val, true))
        .describe("If true, the webhook will be called when a WAM file is created"),
    WEB_HOOK_URL: z
        .string()
        .optional()
        .describe(
            "The URL of the webhook to call when a WAM file is created / updated / deleted. The URL will be called using POST.",
        )
        .transform(emptyStringToUndefined),
    WEB_HOOK_API_TOKEN: z
        .string()
        .optional()
        .describe(
            "The (optional) API token to use when calling the webhook. The token will be sent in the Authorization header of the POST request.",
        )
        .transform(emptyStringToUndefined),
    MAX_SIMULTANEOUS_FS_READS: concurrencyLimit(100).describe(
        "Maximum concurrent local or S3 reads when rebuilding the cache. Must be a positive safe integer. Defaults to 100.",
    ),
    SENTRY_DSN: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("If set, WorkAdventure will send errors to Sentry"),
    SENTRY_RELEASE: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("The Sentry release we target. Only used if SENTRY_DSN is configured."),
    SENTRY_ENVIRONMENT: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("The Sentry environment we target. Only used if SENTRY_DSN is configured."),
    SENTRY_TRACES_SAMPLE_RATE: SentryTracesSampleRate.describe(
        "The sampling rate for Sentry traces. Only used if SENTRY_DSN is configured. Defaults to 0.1",
    ),
    AUTHENTICATION_STRATEGY: z
        .union([z.literal("Bearer"), z.literal("Basic"), z.literal("Digest"), z.literal("")])
        .optional()
        .describe(
            "Deprecated. Use ENABLE_BEARER_AUTHENTICATION, ENABLE_BASIC_AUTHENTICATION or ENABLE_DIGEST_AUTHENTICATION instead",
        )
        .transform(emptyStringToUndefined),
    ENABLE_BEARER_AUTHENTICATION: BoolAsString.optional()
        .transform((val) => toBool(val, false))
        .describe(
            "Enables bearer authentication. When true, you need to set either AUTHENTICATION_TOKEN or AUTHENTICATION_VALIDATOR_URL",
        ),
    AUTHENTICATION_TOKEN: z
        .string()
        .optional()
        .describe("The hard-coded bearer token to use for authentication")
        .transform(emptyStringToUndefined),
    AUTHENTICATION_VALIDATOR_URL: z
        .string()
        .url()
        .or(z.literal(""))
        .optional()
        .describe("The URL that will be used to remotely validate a bearer token")
        .transform(emptyStringToUndefined),
    ENABLE_BASIC_AUTHENTICATION: BoolAsString.optional()
        .transform((val) => toBool(val, false))
        .describe(
            "Enables basic authentication. When true, you need to set both AUTHENTICATION_USER and AUTHENTICATION_PASSWORD",
        ),
    ENABLE_DIGEST_AUTHENTICATION: BoolAsString.optional()
        .transform((val) => toBool(val, false))
        .describe(
            "Enables basic authentication. When true, you need to set both AUTHENTICATION_USER and AUTHENTICATION_PASSWORD",
        ),
    AUTHENTICATION_USER: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("Username for Basic or Digest authentication"),
    AUTHENTICATION_PASSWORD: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("Password for Basic or Digest authentication"),
    WAM_TEMPLATE_URL: z
        .string()
        .refine((value) => httpUrl(value) !== undefined, "Expected an HTTP or HTTPS URL")
        .or(z.literal(""))
        .optional()
        .describe("HTTP or HTTPS URL for the template used to create each missing WAM.")
        .transform(emptyStringToUndefined),
    ENTITY_COLLECTION_URLS: z
        .string()
        .optional()
        .describe(
            "Comma-separated HTTP or HTTPS collection URLs for new WAMs. Empty entries are skipped. WAM_TEMPLATE_URL takes precedence.",
        )
        .transform(emptyStringToUndefined),
    MAP_STORAGE_API_TOKEN: z.string().describe("API token to access the map-storage REST API"),
    DIRECT_UPLOAD_URL: z
        .string()
        .url()
        .or(z.literal(""))
        .optional()
        .describe(
            "Absolute URL of the /upload endpoint reached without going through a proxy that limits request body size (e.g. Cloudflare's 100MB limit). Advertised to the map uploader via GET /upload-endpoint. If empty, the uploader keeps using the URL it was configured with.",
        )
        .transform(emptyStringToUndefined),
    PUSHER_URL: AbsoluteOrRelativeUrl.describe("URL of the pusher service"),
    WHITELISTED_RESOURCE_URLS: z
        .string()
        .optional()
        .transform((val) => (val && val.trim().length > 0 ? val.split(",") : []))
        .describe("Comma-separated list of allowed URLs for loading external resources"),
    SECRET_KEY: z
        .string()
        .optional()
        .describe(
            "The JWT token to use when the map-storage is used as a file server. This token will be used to authenticate the user when accessing files.",
        ),
    GRPC_MAX_MESSAGE_SIZE: PositiveIntAsString.optional()
        .or(z.string().max(0))
        .transform((val) => toNumber(val, 20 * 1024 * 1024)) // Default to 20 MB
        .describe("The maximum size of a gRPC message. Defaults to 20 MB."),
    BODY_PARSER_JSON_SIZE_LIMIT: z
        .string()
        .optional()
        .transform(emptyStringToDefault("100mb"))
        .transform(parseJsonBodyLimit)
        .describe(
            "Maximum decoded JSON body size. Use bytes or binary units KB, MB, GB, TB or PB. Fractional sizes round down to whole bytes. Defaults to 100mb.",
        ),
});

function httpUrl(value: string): string | undefined {
    const url = URL.parse(value);
    return url?.protocol === "http:" || url?.protocol === "https:" ? url.href : undefined;
}

// Keep the object schema available to the documentation generator.
export const ValidatedEnvironmentVariables = EnvironmentVariables.transform((env, ctx) => {
    const collections: string[] = [];
    if (!env.WAM_TEMPLATE_URL) {
        env.ENTITY_COLLECTION_URLS?.split(",").forEach((entry, index) => {
            const value = entry.trim();
            if (!value) return;
            const url = httpUrl(value);
            if (url) {
                collections.push(url);
            } else {
                ctx.addIssue({
                    code: z.ZodIssueCode.custom,
                    path: ["ENTITY_COLLECTION_URLS"],
                    message: `Entry [${index}]: expected an HTTP or HTTPS URL`,
                });
            }
        });
    }
    return { ...env, ENTITY_COLLECTION_URLS: collections };
});

export type EnvironmentVariables = z.infer<typeof ValidatedEnvironmentVariables>;
