import {
    S3ServiceException,
    type GetObjectCommandInput,
    type GetObjectOutput,
    type HeadObjectOutput,
    type S3,
} from "@aws-sdk/client-s3";
import type { Response } from "express";
import { mime } from "../Services/Mime";

type Span = { start: number; end: number };

// S3 only serves a single interval. Disjoint spans fall back to the whole object.
function selectRange(header: string, size: number): Span | "whole" | "unsatisfiable" {
    const spans: Span[] = [];
    for (const part of header.slice("bytes=".length).split(",")) {
        const match = /^(\d*)\s*-\s*(\d*)$/.exec(part.trim());
        if (!match || (!match[1] && !match[2])) continue;
        const start = match[1] ? Number(match[1]) : Math.max(0, size - Number(match[2]));
        const end = match[1] && match[2] ? Math.min(size - 1, Number(match[2])) : size - 1;
        if (start <= end) spans.push({ start, end });
    }
    spans.sort((a, b) => a.start - b.start);
    const merged = spans.shift();
    if (!merged) return "unsatisfiable";
    for (const span of spans) {
        if (span.start > merged.end + 1) return "whole";
        merged.end = Math.max(merged.end, span.end);
    }
    return merged;
}

function matchesVersion(validator: string | undefined, object: HeadObjectOutput): boolean {
    return (
        validator === undefined ||
        (validator.startsWith('"') && validator === object.ETag) ||
        validator === object.LastModified?.toUTCString()
    );
}

function setMetadata(res: Response, key: string, object: HeadObjectOutput): void {
    res.set("Accept-Ranges", "bytes");
    res.set("Content-Type", mime.getType(key) ?? object.ContentType ?? "application/octet-stream");
    if (object.ETag) res.set("ETag", object.ETag);
    if (object.LastModified) res.set("Last-Modified", object.LastModified.toUTCString());
    if (object.Expires) res.set("Expires", object.Expires.toUTCString());
}

function notModified(res: Response, object: HeadObjectOutput): boolean {
    const tags = res.req.get("If-None-Match");
    if (tags !== undefined) {
        return tags === "*" || tags.split(",").some((tag) => tag.trim().replace(/^W\//, "") === object.ETag);
    }
    const since = res.req.get("If-Modified-Since");
    return (
        !!since &&
        !!object.LastModified &&
        Math.floor(object.LastModified.getTime() / 1000) <= Math.floor(Date.parse(since) / 1000)
    );
}

export async function downloadObject(
    s3: S3,
    bucket: string,
    key: string,
    res: Response,
    signal: AbortSignal,
): Promise<GetObjectOutput | undefined> {
    const input = {
        Bucket: bucket,
        Key: key,
        IfNoneMatch: res.req.get("If-None-Match")?.replace(/(^|,\s*)W\//g, "$1"),
    };
    const range = res.req.get("Range");
    const head = res.req.method === "HEAD";
    const validator = res.req.get("If-Range");
    if (head || range?.startsWith("bytes=")) {
        const meta = await s3.headObject(input, { abortSignal: signal });
        if (signal.aborted) return;
        if (notModified(res, meta)) {
            setMetadata(res, key, meta);
            res.status(304).end();
            return;
        }
        const size = meta.ContentLength;
        if (size === undefined) throw new Error("Missing S3 object length");
        const span =
            range?.startsWith("bytes=") && matchesVersion(validator, meta) ? selectRange(range, size) : "whole";
        if (span === "unsatisfiable") {
            res.set("Content-Range", `bytes */${size}`);
            res.set("Cache-Control", "no-store");
            res.set("Accept-Ranges", "bytes");
            res.status(416).end();
            return;
        }
        if (head) {
            setMetadata(res, key, meta);
            if (span === "whole") {
                res.set("Content-Length", String(size));
            } else {
                res.status(206);
                res.set("Content-Range", `bytes ${span.start}-${span.end}/${size}`);
                res.set("Content-Length", String(span.end - span.start + 1));
            }
            res.end();
            return;
        }
        if (span !== "whole") {
            return fetchRange(s3, input, meta, span, validator, signal);
        }
    }
    return s3.getObject(input, { abortSignal: signal });
}

async function fetchRange(
    s3: S3,
    input: GetObjectCommandInput,
    meta: HeadObjectOutput,
    span: Span,
    validator: string | undefined,
    signal: AbortSignal,
): Promise<GetObjectOutput> {
    const slice = new AbortController();
    const offsets = `${span.start}-${span.end}`;
    try {
        const result = await s3.getObject(
            { ...input, Range: `bytes=${offsets}`, IfMatch: meta.ETag },
            { abortSignal: AbortSignal.any([signal, slice.signal]) },
        );
        // Some providers ignore Range and send the complete object instead.
        if (!result.ContentRange && result.$metadata.httpStatusCode === 200) return result;
        if (matchesVersion(validator, result) && result.ContentRange === `bytes ${offsets}/${meta.ContentLength}`) {
            return result;
        }
        // Release a stale slice before fetching the replacement, even with a one-socket pool.
        slice.abort();
    } catch (error) {
        if (!(error instanceof S3ServiceException) || ![412, 416].includes(error.$metadata.httpStatusCode ?? 0)) {
            throw error;
        }
    }
    return s3.getObject(input, { abortSignal: signal });
}

export function prepareDownload(res: Response, key: string, result: GetObjectOutput): boolean {
    setMetadata(res, key, result);
    if (notModified(res, result)) {
        res.status(304).end();
        return false;
    }
    if (result.ContentLength !== undefined) res.set("Content-Length", String(result.ContentLength));
    if (result.ContentRange) {
        res.status(206);
        res.set("Content-Range", result.ContentRange);
    }
    return true;
}
