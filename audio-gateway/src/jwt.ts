// ES256 JWT check for Hello.token (CONTRACT.md §2): signature, alg and exp by jose, our claims by zod.
import type { KeyObject } from "node:crypto";
import { jwtVerify } from "jose";
import { z } from "zod";

const SKEW_SECONDS = 5;

/** S3 folder of the meeting: no leading or trailing slash, no empty or `..` segment. */
const Folder = z
    .string()
    .min(1)
    .refine((fld) => fld.split("/").every((part) => part !== "" && part !== ".."));

const Payload = z.object({
    sub: z.string().regex(/^[A-Za-z0-9_-]{1,128}$/),
    trk: z.string().regex(/^[A-Za-z0-9_-]{8,64}$/),
    fld: Folder,
    iat: z.number().optional(),
});

export type Claims = Pick<z.infer<typeof Payload>, "sub" | "trk" | "fld">;

/** Returns the claims, or null when the token must be rejected with Stop{TOKEN_INVALID}. */
export async function verifyToken(
    token: string,
    trackId: string,
    key: KeyObject,
    nowSeconds = Date.now() / 1000,
): Promise<Claims | null> {
    try {
        const { payload } = await jwtVerify(token, key, {
            algorithms: ["ES256"],
            clockTolerance: SKEW_SECONDS,
            requiredClaims: ["exp"],
            currentDate: new Date(nowSeconds * 1000),
        });
        const claims = Payload.safeParse(payload);
        if (!claims.success) return null;
        const { sub, trk, fld, iat } = claims.data;
        if (iat !== undefined && iat > nowSeconds + SKEW_SECONDS) return null;
        if (trk !== trackId) return null;
        return { sub, trk, fld };
    } catch {
        return null;
    }
}
