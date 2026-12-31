import { Readable } from "node:stream";
import {
    S3ServiceException,
    type GetObjectCommandInput,
    type GetObjectOutput,
    type HeadObjectOutput,
    type S3,
} from "@aws-sdk/client-s3";
import type { Response } from "express";
import { mime } from "../Services/Mime";
import {
    matchesVersion,
    endConditionalDownload,
    requiresVersion,
    selectDownload,
    setDownloadLength,
    type Span,
} from "./DownloadRange";

// Before pipeline takes ownership, aborting the socket can emit ECONNRESET on
// the SDK checksum stream. No downstream consumer exists for this discarded body.
export function discardDownload(result: GetObjectOutput, controller: AbortController): void {
    const body = result.Body;
    if (body instanceof Readable) body.once("error", () => undefined);
    controller.abort();
    if (body instanceof Readable) body.destroy();
}

function setMetadata(res: Response, key: string, object: HeadObjectOutput): void {
    res.set("Accept-Ranges", "bytes");
    res.set("Content-Type", mime.getType(key) ?? object.ContentType ?? "application/octet-stream");
    if (object.ETag) res.set("ETag", object.ETag);
    if (object.LastModified) res.set("Last-Modified", object.LastModified.toUTCString());
    if (object.Expires) res.set("Expires", object.Expires.toUTCString());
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
        // Keep the metadata available until we have checked higher-priority preconditions.
        IfNoneMatch: requiresVersion(res) ? undefined : res.req.get("If-None-Match")?.replace(/(^|,\s*)W\//g, "$1"),
    };
    const range = res.req.get("Range");
    const head = res.req.method === "HEAD";
    const validator = res.req.get("If-Range");
    if (head || range?.startsWith("bytes=")) {
        const meta = await s3.headObject(input, { abortSignal: signal });
        if (signal.aborted) return;
        const size = meta.ContentLength;
        if (size === undefined) throw new Error("Missing S3 object length");
        const span = selectDownload(res, meta, size);
        if (!span) return;
        if (head) {
            setMetadata(res, key, meta);
            setDownloadLength(res, span, size);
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
        discardDownload(result, slice);
    } catch (error) {
        if (!(error instanceof S3ServiceException) || ![412, 416].includes(error.$metadata.httpStatusCode ?? 0)) {
            throw error;
        }
    }
    return s3.getObject(input, { abortSignal: signal });
}

export function prepareDownload(res: Response, key: string, result: GetObjectOutput): boolean {
    setMetadata(res, key, result);
    if (endConditionalDownload(res, result)) return false;
    if (result.ContentLength !== undefined) res.set("Content-Length", String(result.ContentLength));
    if (result.ContentRange) {
        res.status(206);
        res.set("Content-Range", result.ContentRange);
    }
    return true;
}
