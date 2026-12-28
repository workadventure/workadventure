import path from "path";
import { app, nativeImage, type BrowserWindow, type NativeImage } from "electron";

/**
 * A white-label world shows its own icon (its PWA icon, which its page names with setWorldIcon) on the
 * window, in the taskbar or the Dock and in the tray, while its tab is active. What the system shows
 * while the app is not running (the Start menu, Applications, a pinned shortcut) and the app's name are
 * the signed app's own: they stay WorkAdventure's.
 */

const APP_ICON_PATH = path.join(__dirname, "..", "assets", "icons", "logo.png");

// A PWA icon is a few kilobytes: anything bigger is not one, and is not worth decoding.
const MAX_ICON_BYTES = 1024 * 1024;

/**
 * Download and decode the icon a world page names, with the page's own session. Undefined for anything
 * that is not a PNG or JPEG under MAX_ICON_BYTES (an SVG, for one, cannot be decoded): the world then
 * keeps WorkAdventure's icon.
 */
export async function fetchWorldIcon(contents: Electron.WebContents, url: string): Promise<NativeImage | undefined> {
    const protocol = URL.parse(url)?.protocol;
    if (protocol !== "https:" && protocol !== "http:") {
        return undefined;
    }
    // Aborting closes the connection: what the server has not sent yet is never downloaded.
    const abort = new AbortController();
    const response = await contents.session.fetch(url, { signal: abort.signal });
    if (!response.ok || !response.body || Number(response.headers.get("content-length")) > MAX_ICON_BYTES) {
        abort.abort();
        return undefined;
    }
    // Read chunk by chunk, so that a body without a length (or lying about it) stops at the limit.
    const reader = response.body.getReader();
    const chunks: Uint8Array[] = [];
    let size = 0;
    for (let chunk = await reader.read(); !chunk.done; chunk = await reader.read()) {
        size += chunk.value.length;
        if (size > MAX_ICON_BYTES) {
            abort.abort();
            return undefined;
        }
        chunks.push(chunk.value);
    }
    const icon = nativeImage.createFromBuffer(Buffer.concat(chunks));
    return icon.isEmpty() ? undefined : icon;
}

let shownIcon: NativeImage | undefined;

/** Show a world's icon on the window (Windows, Linux) and in the Dock, or WorkAdventure's again (undefined). */
export function showWorldIcon(window: BrowserWindow | undefined, icon: NativeImage | undefined): void {
    if (icon === shownIcon) {
        return;
    }
    shownIcon = icon;
    if (process.platform === "darwin") {
        // null puts the bundle's icon back (Electron's own code, its typings do not say so). Unpackaged,
        // there is none: app.ts shows the logo instead.
        app.dock?.setIcon(icon ?? (app.isPackaged ? (null as unknown as string) : APP_ICON_PATH));
    } else if (window && !window.isDestroyed()) {
        // On GNOME, the dash and the taskbar keep the icon of the .desktop file: this one shows where the
        // desktop draws the window's own (KDE, Xfce, X11 window lists).
        window.setIcon(icon ?? APP_ICON_PATH);
    }
}
