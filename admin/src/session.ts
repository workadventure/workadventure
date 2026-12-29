import { createHmac, timingSafeEqual } from "node:crypto";

function hmac(secret: string, data: string): string {
    return createHmac("sha256", secret).update(data).digest("base64url");
}

export function safeEqual(a: string, b: string): boolean {
    const left = Buffer.from(a);
    const right = Buffer.from(b);
    return left.length === right.length && timingSafeEqual(left, right);
}

/** A signed value that expires. `purpose` keeps a value signed for one use from being accepted for another. */
export function seal(secret: string, purpose: string, value: unknown, lifetimeSeconds: number): string {
    const payload = Buffer.from(JSON.stringify({ value, exp: Date.now() + lifetimeSeconds * 1000 })).toString(
        "base64url",
    );
    return `${payload}.${hmac(secret, `${purpose}.${payload}`)}`;
}

export function unseal<T>(secret: string, purpose: string, sealed: string | undefined): T | undefined {
    const [payload, signature] = (sealed ?? "").split(".");
    if (!payload || !signature || !safeEqual(signature, hmac(secret, `${purpose}.${payload}`))) {
        return undefined;
    }
    const data = JSON.parse(Buffer.from(payload, "base64url").toString()) as { value: T; exp: number };
    return data.exp > Date.now() ? data.value : undefined;
}

export function csrfToken(secret: string, sessionCookie: string): string {
    return hmac(secret, `csrf.${sessionCookie}`);
}

export function parseCookies(header: string | undefined): Record<string, string> {
    return Object.fromEntries(
        (header ?? "")
            .split(";")
            .map((part) => part.trim().split("="))
            .filter((pair) => pair.length === 2),
    ) as Record<string, string>;
}
