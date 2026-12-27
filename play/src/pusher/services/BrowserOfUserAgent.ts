/** Family and major version first matching the User-Agent; order matters (Edge and Opera also say Chrome, Chrome says Safari). */
const BROWSERS: [name: string, pattern: RegExp][] = [
    ["Electron", /Electron\/(\d+)/],
    ["Edge", /Edg(?:e|A|iOS)?\/(\d+)/],
    ["Opera", /OPR\/(\d+)/],
    ["Samsung Internet", /SamsungBrowser\/(\d+)/],
    ["Firefox", /(?:Firefox|FxiOS)\/(\d+)/],
    ["Chrome", /(?:Chrome|CriOS)\/(\d+)/],
    ["Safari", /Version\/(\d+)[^ ]* (?:Mobile\/\S+ )?Safari\//],
];

/** The browser as the automatic recording's manifest names it, e.g. "Chrome 131"; "unknown" when nothing matches. */
export function browserOfUserAgent(userAgent: string | undefined): string {
    for (const [name, pattern] of BROWSERS) {
        const major = userAgent?.match(pattern)?.[1];
        if (major) {
            return `${name} ${major}`;
        }
    }
    return "unknown";
}
