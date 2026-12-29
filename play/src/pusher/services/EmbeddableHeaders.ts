export function frontOrigin(frontUrl: string, roomId: string): string {
    return (URL.parse(frontUrl) ?? URL.parse(frontUrl, roomId))?.origin ?? "";
}

/**
 * Decides from a site's response headers whether a browser will let us load it in an iframe.
 *
 * Browsers honour two mechanisms: the legacy `X-Frame-Options` header, and the
 * `frame-ancestors` directive of `Content-Security-Policy`, which most sites use today
 * (claude.ai, for one, sends only the latter). When both are present, CSP wins.
 */
export function isFrameable(headers: Record<string, unknown>, ownOrigin: string, pageUrl?: string): boolean {
    const origin = URL.parse(ownOrigin);
    const sameOrigin =
        !!origin && origin.origin !== "null" && !!pageUrl && URL.parse(pageUrl)?.origin === origin.origin;
    let hasAncestors = false;
    for (const policy of headerValues(headers, "content-security-policy")) {
        const ancestors = policy
            .split(";")
            .map((directive) => directive.trim().toLowerCase())
            .find((directive) => /^frame-ancestors(?:\s|$)/.test(directive));
        if (!ancestors) continue;
        hasAncestors = true;
        const sources = ancestors.split(/\s+/).slice(1);
        if (!sources.some((source) => (source === "'self'" ? sameOrigin : matchesOrigin(source, origin)))) return false;
    }
    if (hasAncestors) return true;
    return headerValues(headers, "x-frame-options").every((value) => {
        const option = value.trim().toLowerCase();
        return option !== "deny" && (option !== "sameorigin" || sameOrigin);
    });
}

function headerValues(headers: Record<string, unknown>, name: string): string[] {
    const value = headers[name];
    return (Array.isArray(value) ? value : [value]).flatMap((item: unknown) =>
        typeof item === "string" ? item.split(",") : [],
    );
}

function matchesOrigin(source: string, origin: URL | null): boolean {
    if (source === "*") return true;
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
