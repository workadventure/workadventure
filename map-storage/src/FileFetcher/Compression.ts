import { constants, createBrotliCompress, createGzip } from "zlib";
import type { BrotliCompress, Gzip } from "zlib";
import * as path from "path";
import type { NextFunction, Request, Response } from "express";
import { mime } from "../Services/Mime";

/**
 * Compresses the text files map-storage serves (maps, collections, scripts...) on their way out.
 *
 * It is a middleware instead of a step of each storage back end: the disk and the S3 back ends both end up writing
 * the file to the response, so one wrapper around the response covers both, and a file is stored once, as uploaded
 * (what the editor, the zip export and the map list read).
 *
 * Only `zlib` is used. Brotli comes first, at a quality made for on-the-fly work (5 compresses a 2.4 MB JSON in a
 * fraction of a second; 11 would take seconds and block the answer), then gzip.
 */

export type ContentEncoding = "br" | "gzip";

/** In order of preference when the client weighs them the same. */
const SUPPORTED_ENCODINGS: readonly ContentEncoding[] = ["br", "gzip"];

const BROTLI_QUALITY = 5;
const GZIP_LEVEL = 6;
/** Under this size, the headers and the encoder cost more than they save. */
const MIN_COMPRESSIBLE_BYTES = 1024;

const QUALITY_PARAM_PATTERN = /^q\s*=\s*(\d+(?:\.\d+)?|\.\d+)$/i;
const NO_TRANSFORM_PATTERN = /(^|,)\s*no-transform\s*(,|$)/i;

const COMPRESSIBLE_TYPES = new Set([
    "application/json",
    "application/xml",
    "application/javascript",
    "text/javascript",
    "text/xml",
    "text/css",
    "text/html",
    "text/plain",
    "image/svg+xml",
]);

export function isCompressibleContentType(contentType: string | undefined): boolean {
    if (!contentType) {
        return false;
    }
    const type = contentType.split(";")[0]?.trim().toLowerCase() ?? "";
    return COMPRESSIBLE_TYPES.has(type) || type.endsWith("+json") || type.endsWith("+xml");
}

function parseQuality(parameters: string[]): number {
    let weight = 1;
    for (const parameter of parameters) {
        const match = QUALITY_PARAM_PATTERN.exec(parameter.trim());
        if (match?.[1] !== undefined) {
            weight = Number(match[1]);
        }
    }
    return weight;
}

/**
 * The encoding to answer an Accept-Encoding header with: the best weighted one we support, `br` before `gzip` on a
 * tie. An encoding weighted 0 is refused, `*` stands for the ones that are not named. No match: undefined (identity).
 */
export function negotiateEncoding(acceptEncoding: string | undefined): ContentEncoding | undefined {
    if (!acceptEncoding) {
        return undefined;
    }
    const weights = new Map<string, number>();
    for (const part of acceptEncoding.split(",")) {
        const [name, ...parameters] = part.split(";");
        const coding = name?.trim().toLowerCase();
        if (coding) {
            weights.set(coding, parseQuality(parameters));
        }
    }

    const identityWeight = weights.get("identity") ?? 0;
    let best: ContentEncoding | undefined;
    let bestWeight = 0;
    for (const encoding of SUPPORTED_ENCODINGS) {
        const weight = weights.get(encoding) ?? weights.get("*") ?? 0;
        if (weight > bestWeight) {
            best = encoding;
            bestWeight = weight;
        }
    }
    return bestWeight >= identityWeight ? best : undefined;
}

/** A compressed body is not byte-identical to the file, so its validator must be weak. */
function weakenEtag(res: Response): void {
    const etag = res.getHeader("ETag");
    if (typeof etag === "string" && !etag.startsWith("W/")) {
        res.setHeader("ETag", `W/${etag}`);
    }
}

type RawWriteHead = (statusCode: number, ...args: unknown[]) => Response;
type RawWrite = (chunk: unknown, encodingOrCallback?: unknown, callback?: unknown) => boolean;
type RawEnd = (chunk?: unknown, encodingOrCallback?: unknown, callback?: unknown) => Response;
type HeaderValue = Parameters<Response["setHeader"]>[1];
type CompressionStream = BrotliCompress | Gzip;

interface CompressionPlan {
    encoding: ContentEncoding;
    sizeHint: number;
}

/**
 * The type the file is served with. A 304 has none when `send` answered it (it drops the `Content-*` headers), so
 * the extension decides there, the same way both back ends pick their Content-Type.
 */
function servedContentType(req: Request, res: Response): string | undefined {
    const header = res.getHeader("Content-Type");
    if (typeof header === "string") {
        return header;
    }
    return mime.getType(path.extname(req.path)) ?? undefined;
}

function applyWriteHeadHeaders(res: Response, headers: object): void {
    if (Array.isArray(headers)) {
        const grouped = new Map<string, { name: string; values: string[] }>();
        for (let i = 0; i + 1 < headers.length; i += 2) {
            const name = String(headers[i]);
            const key = name.toLowerCase();
            const value = String(headers[i + 1]);
            const entry = grouped.get(key);
            if (entry) {
                entry.values.push(value);
            } else {
                grouped.set(key, { name, values: [value] });
            }
        }
        for (const { name, values } of grouped.values()) {
            res.setHeader(name, values.length === 1 ? values[0] : values);
        }
        return;
    }
    for (const [name, value] of Object.entries(headers)) {
        res.setHeader(name, value as HeaderValue);
    }
}

/** Decides, once, just before the headers go out. Returns the compression plan to apply to the body, if any. */
function prepareCompression(
    req: Request,
    res: Response,
    encoding: ContentEncoding | undefined,
): CompressionPlan | undefined {
    // Errors and redirects are left as they are; 206 and 304 still carry the Vary header of a 200.
    if (res.statusCode !== 200 && res.statusCode !== 206 && res.statusCode !== 304) {
        return undefined;
    }
    if (!isCompressibleContentType(servedContentType(req, res))) {
        return undefined;
    }
    // Whatever the client accepts, the answer depends on it.
    res.vary("Accept-Encoding");

    if (
        res.statusCode === 206 ||
        !encoding ||
        req.headers.range !== undefined ||
        res.getHeader("Content-Encoding") !== undefined
    ) {
        return undefined;
    }
    if (NO_TRANSFORM_PATTERN.test(String(res.getHeader("Cache-Control") ?? ""))) {
        return undefined;
    }
    const contentLengthHeader = res.getHeader("Content-Length");
    const contentLength = contentLengthHeader !== undefined ? Number(contentLengthHeader) : Number.NaN;
    if (contentLength < MIN_COMPRESSIBLE_BYTES) {
        return undefined;
    }

    weakenEtag(res);
    res.removeHeader("Content-Length");
    res.removeHeader("Accept-Ranges");
    if (res.statusCode === 304) {
        return undefined;
    }
    res.setHeader("Content-Encoding", encoding);
    return { encoding, sizeHint: Number.isFinite(contentLength) ? contentLength : 0 };
}

function createCompressionStream({ encoding, sizeHint }: CompressionPlan): CompressionStream {
    if (encoding === "br") {
        return createBrotliCompress({
            params: {
                [constants.BROTLI_PARAM_MODE]: constants.BROTLI_MODE_TEXT,
                [constants.BROTLI_PARAM_QUALITY]: BROTLI_QUALITY,
                [constants.BROTLI_PARAM_SIZE_HINT]: sizeHint,
            },
        });
    }
    return createGzip({ level: GZIP_LEVEL });
}

function attachEncoder(res: Response, plan: CompressionPlan, rawWrite: RawWrite, rawEnd: RawEnd): CompressionStream {
    const stream = createCompressionStream(plan);
    const rawEmit = res.emit.bind(res);
    // Keep the two drain channels separate: socket drains resume the encoder without waking the upstream
    // producer, while encoder drains are forwarded to upstream listeners on `res`.
    res.emit = function (event: string | symbol, ...args: unknown[]): boolean {
        if (event === "drain") {
            stream.resume();
            return true;
        }
        return rawEmit(event, ...args);
    } as typeof res.emit;
    const restoreEmit = () => {
        res.emit = rawEmit;
    };

    stream.on("data", (chunk: Buffer) => {
        if (!rawWrite(chunk)) {
            stream.pause();
        }
    });
    stream.on("drain", () => {
        rawEmit("drain");
    });
    stream.on("end", () => {
        restoreEmit();
        rawEnd();
    });
    stream.on("error", (error) => {
        restoreEmit();
        res.destroy(error);
    });
    // One more "close" listener on the response (see S3FileSystem.serveStaticFile, which counts them).
    res.setMaxListeners(res.getMaxListeners() + 1);
    res.once("close", () => {
        restoreEmit();
        stream.destroy();
    });
    return stream;
}

function endThroughEncoder(
    encoder: CompressionStream,
    res: Response,
    chunk?: unknown,
    encodingOrCallback?: unknown,
    callback?: unknown,
): void {
    const onFinish = [chunk, encodingOrCallback, callback].find((arg): arg is () => void => typeof arg === "function");
    if (onFinish) {
        res.once("finish", onFinish);
    }
    if (chunk === undefined || chunk === null || typeof chunk === "function") {
        encoder.end();
        return;
    }
    if (typeof encodingOrCallback === "string") {
        encoder.end(chunk, encodingOrCallback as BufferEncoding);
        return;
    }
    encoder.end(chunk);
}

/** A request can cross several routes that all carry the middleware: the response is wrapped once. */
const wrappedResponses = new WeakSet<Response>();

export function compressFiles(req: Request, res: Response, next: NextFunction): void {
    if ((req.method !== "GET" && req.method !== "HEAD") || wrappedResponses.has(res)) {
        next();
        return;
    }
    wrappedResponses.add(res);

    const encoding = negotiateEncoding(req.get("Accept-Encoding"));
    const rawWriteHead = res.writeHead.bind(res) as RawWriteHead;
    const rawWrite = res.write.bind(res) as RawWrite;
    const rawEnd = res.end.bind(res) as RawEnd;
    let encoder: CompressionStream | undefined;

    res.writeHead = function (statusCode: number, ...args: unknown[]): Response {
        res.writeHead = rawWriteHead;
        // Headers handed to writeHead win over setHeader: make them visible to prepareCompression().
        const last = args[args.length - 1];
        if (last !== null && typeof last === "object") {
            applyWriteHeadHeaders(res, last);
            args.pop();
        }
        res.statusCode = statusCode;
        const plan = prepareCompression(req, res, encoding);
        if (plan && req.method === "GET") {
            encoder = attachEncoder(res, plan, rawWrite, rawEnd);
        }
        return rawWriteHead(statusCode, ...args);
    } as typeof res.writeHead;

    res.write = function (chunk: unknown, encodingOrCallback?: unknown, callback?: unknown): boolean {
        if (!res.headersSent) {
            res.writeHead(res.statusCode);
        }
        if (!encoder) {
            return rawWrite(chunk, encodingOrCallback, callback);
        }
        return encoder.write(chunk, encodingOrCallback as BufferEncoding, callback as () => void);
    } as typeof res.write;

    res.end = function (chunk?: unknown, encodingOrCallback?: unknown, callback?: unknown): Response {
        if (!res.headersSent) {
            res.writeHead(res.statusCode);
        }
        if (!encoder) {
            return rawEnd(chunk, encodingOrCallback, callback);
        }
        endThroughEncoder(encoder, res, chunk, encodingOrCallback, callback);
        return res;
    } as typeof res.end;

    next();
}
