import type { Response } from "express";

type Version = { ETag?: string; LastModified?: Date };
export type Span = { start: number; end: number };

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

export function matchesVersion(validator: string | undefined, object: Version): boolean {
    return (
        validator === undefined ||
        (validator.startsWith('"') && validator === object.ETag) ||
        validator === object.LastModified?.toUTCString()
    );
}

function notModified(res: Response, object: Version): boolean {
    const tags = res.req.get("If-None-Match");
    if (tags !== undefined) {
        return (
            tags === "*" ||
            tags.split(",").some((tag) => tag.trim().replace(/^W\//, "") === object.ETag?.replace(/^W\//, ""))
        );
    }
    const since = res.req.get("If-Modified-Since");
    return (
        !!since &&
        !!object.LastModified &&
        Math.floor(object.LastModified.getTime() / 1000) <= Math.floor(Date.parse(since) / 1000)
    );
}

export function requiresVersion(res: Response): boolean {
    return res.req.get("If-Match") !== undefined || res.req.get("If-Unmodified-Since") !== undefined;
}

function preconditionFailed(res: Response, version: Version): boolean {
    const match = res.req.get("If-Match");
    if (match !== undefined) {
        // A weak disk ETag permits revalidation but cannot establish a strong match.
        return (
            match !== "*" &&
            !match.split(",").some((item) => {
                const tag = item.trim();
                return tag.startsWith('"') && tag === version.ETag;
            })
        );
    }
    const since = res.req.get("If-Unmodified-Since");
    return (
        !!since &&
        !!version.LastModified &&
        Math.floor(version.LastModified.getTime() / 1000) > Math.floor(Date.parse(since) / 1000)
    );
}

export function endConditionalDownload(res: Response, version: Version): boolean {
    if (preconditionFailed(res, version)) {
        res.set("Cache-Control", "no-store");
        res.status(412).end();
        return true;
    }
    if (!notModified(res, version)) return false;
    if (version.ETag) res.set("ETag", version.ETag);
    if (version.LastModified) res.set("Last-Modified", version.LastModified.toUTCString());
    res.status(304).end();
    return true;
}

// A completed response returns undefined so the caller never opens a body stream.
export function selectDownload(res: Response, version: Version, size: number): Span | "whole" | undefined {
    if (endConditionalDownload(res, version)) return;
    const range = res.req.get("Range");
    const span =
        range?.startsWith("bytes=") && matchesVersion(res.req.get("If-Range"), version)
            ? selectRange(range, size)
            : "whole";
    if (span === "unsatisfiable") {
        res.set("Content-Range", `bytes */${size}`);
        res.set("Cache-Control", "no-store");
        res.set("Accept-Ranges", "bytes");
        res.status(416).end();
        return;
    }
    return span;
}

export function setDownloadLength(res: Response, span: Span | "whole", size: number): void {
    if (span === "whole") {
        res.set("Content-Length", String(size));
    } else {
        res.status(206);
        res.set("Content-Range", `bytes ${span.start}-${span.end}/${size}`);
        res.set("Content-Length", String(span.end - span.start + 1));
    }
}
