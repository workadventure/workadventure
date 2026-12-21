// ES256 JWT check for Hello.token (CONTRACT.md §2). Signature with node:crypto, header and claims with zod.
import { createPublicKey, verify, type KeyObject } from "node:crypto";
import { z } from "zod";

const SKEW_SECONDS = 5;

const Header = z.object({ alg: z.literal("ES256") });

/** S3 folder of the meeting: no leading or trailing slash, no empty or `..` segment. */
const Folder = z
    .string()
    .min(1)
    .refine((fld) => fld.split("/").every((part) => part !== "" && part !== ".."));

const Payload = z.object({
    sub: z.string().regex(/^[A-Za-z0-9_-]{1,128}$/),
    trk: z.string().regex(/^[A-Za-z0-9_-]{8,64}$/),
    fld: Folder,
    exp: z.number(),
    iat: z.number().optional(),
});

export interface Claims {
    sub: string;
    trk: string;
    fld: string;
}

function decodePart(part: string): unknown {
    return JSON.parse(Buffer.from(part, "base64url").toString("utf8"));
}

export function loadPublicKey(pem: string): KeyObject {
    return createPublicKey(pem);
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
        if (!Header.safeParse(decodePart(header)).success) return null;
        const signed = verify(
            "sha256",
            Buffer.from(`${header}.${payload}`),
            { key, dsaEncoding: "ieee-p1363" },
            Buffer.from(signature, "base64url"),
        );
        if (!signed) return null;
        const claims = Payload.safeParse(decodePart(payload));
        if (!claims.success) return null;
        const { sub, trk, fld, exp, iat } = claims.data;
        if (nowSeconds > exp + SKEW_SECONDS) return null;
        if (iat !== undefined && iat > nowSeconds + SKEW_SECONDS) return null;
        if (trk !== trackId) return null;
        return { sub, trk, fld };
    } catch {
        return null;
    }
}
