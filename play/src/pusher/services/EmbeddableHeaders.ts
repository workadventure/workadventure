/**
 * Decides from a site's response headers whether a browser will let us load it in an iframe.
 *
 * Browsers honour two mechanisms: the legacy `X-Frame-Options` header, and the
 * `frame-ancestors` directive of `Content-Security-Policy`, which most sites use today
 * (claude.ai, for one, sends only the latter). When both are present, CSP wins.
 */
export function isFrameable(headers: Record<string, unknown>, ownOrigin: string): boolean {
    const frameAncestors = header(headers, "content-security-policy")
        .split(";")
        .map((directive) => directive.trim().toLowerCase())
        .find((directive) => /^frame-ancestors(?:\s|$)/.test(directive));

    if (frameAncestors !== undefined) {
        const sources = frameAncestors.split(/\s+/).slice(1);
        const origin = URL.parse(ownOrigin);
        return sources.some((source) => matchesOrigin(source, origin));
    }

    const xFrameOptions = header(headers, "x-frame-options").toLowerCase();
    return xFrameOptions !== "deny" && xFrameOptions !== "sameorigin";
}

function header(headers: Record<string, unknown>, name: string): string {
    const value = headers[name];
    return typeof value === "string" ? value : "";
}

function matchesOrigin(source: string, origin: URL | null): boolean {
    if (source === "*") return true;
    // Relative FRONT_URL deployments do not expose the browser origin here.
    if (!origin) return source === "https:";
    const https = origin.protocol === "https:";
    const matchesScheme = (scheme: string) => scheme === origin.protocol || (scheme === "http:" && https);
    if (source.endsWith(":")) return matchesScheme(source);

    const match = /^(?:(https?):\/\/)?([^:/]+)(?::(\d+|\*))?\/?$/.exec(source);
    if (!match) return false;
    const [, scheme, host, port] = match;
    if (scheme && !matchesScheme(scheme + ":")) return false;
    if (port === undefined && origin.port) return false;
    if (port && port !== "*" && Number(port) !== Number(origin.port || (https ? 443 : 80))) return false;
    return (
        host === "*" || host === origin.hostname || (host.startsWith("*.") && origin.hostname.endsWith(host.slice(1)))
    );
}
