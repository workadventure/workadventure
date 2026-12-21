// ES256 JWT check for Hello.token (CONTRACT.md §2). node:crypto only: the format is small enough to read by hand.
import { createPublicKey, verify, type KeyObject } from "node:crypto";

export interface Claims {
    sub: string;
    trk: string;
    fld: string;
}

const SKEW_SECONDS = 5;
const SUB = /^[A-Za-z0-9_-]{1,128}$/;
const TRK = /^[A-Za-z0-9_-]{8,64}$/;

function decodePart(part: string): Record<string, unknown> {
    const value: unknown = JSON.parse(Buffer.from(part, "base64url").toString("utf8"));
    if (typeof value !== "object" || value === null) throw new Error("not a JSON object");
    return value as Record<string, unknown>;
}

export function loadPublicKey(pem: string): KeyObject {
    return createPublicKey(pem);
}

function validFolder(fld: unknown): fld is string {
    return (
        typeof fld === "string" &&
        fld.length > 0 &&
        !fld.startsWith("/") &&
        !fld.endsWith("/") &&
        !fld.split("/").some((part) => part === ".." || part === "")
    );
}

/** Returns the claims, or null when the token must be rejected with Stop{TOKEN_INVALID}. */
export function verifyToken(
    token: string,
    trackId: string,
    key: KeyObject,
    nowSeconds = Date.now() / 1000,
): Claims | null {
    const parts = token.split(".");
    if (parts.length !== 3) return null;
    const [header, payload, signature] = parts as [string, string, string];
    try {
        if (decodePart(header).alg !== "ES256") return null;
        const signed = verify(
            "sha256",
            Buffer.from(`${header}.${payload}`),
            { key, dsaEncoding: "ieee-p1363" },
            Buffer.from(signature, "base64url"),
        );
        if (!signed) return null;
        const claims = decodePart(payload);
        const fld = claims.fld;
        if (typeof claims.exp !== "number" || nowSeconds > claims.exp + SKEW_SECONDS) return null;
        if (typeof claims.iat === "number" && claims.iat > nowSeconds + SKEW_SECONDS) return null;
        if (typeof claims.sub !== "string" || !SUB.test(claims.sub)) return null;
        if (typeof claims.trk !== "string" || !TRK.test(claims.trk) || claims.trk !== trackId) return null;
        if (!validFolder(fld)) return null;
        return { sub: claims.sub, trk: claims.trk, fld };
    } catch {
        return null;
    }
}
