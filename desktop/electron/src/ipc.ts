import { setAnnotationSource, setAnnotationState } from "./annotation-controller";
import { ipcMain, app, desktopCapturer, net, screen, shell } from "electron";
import ElectronLog from "electron-log";
import { getDesktopConfig, isWorkAdventureServer, trustServer } from "./origin-verification";
import { isLandingPageUrl } from "./landing-page";
import settings from "./settings";
import type { DesktopCapturerSource, DesktopNotificationPayload } from "@workadventure/desktop-api";
import { setKeepAwake, setUnreadCount, showNotification } from "./system-integration";
import { createNotificationDeduper } from "./notify-policy";
import { notePresenceReport, setRendererPresence } from "./presence";
import {
    dismissMiniWindow,
    openMiniWindow,
    onPageVisibilityChange,
    setSharedScreenDisplay,
    toggleMiniWindow,
} from "./mini-window-controller";
import {
    getControllingWorldContents,
    getWindow,
    isActiveWorldContents,
    isControllingWorldContents,
    loadDesktopTarget,
    loadLandingPage,
    signInFromLanding,
    switchToOpenWorld,
    openWorldTab,
} from "./window";
import { isPlausibleEmail, loginUrlWithHint, parseFoundWorlds, type FoundWorld } from "./find-worlds-policy";
import {
    activateTab,
    closeTab,
    getTabs,
    isWorldContents,
    requestWorldIcon,
    setActiveWorldTitle,
    setTabInMeeting,
} from "./tab-manager";
import { isTabStripSender, markTabStripReady, setTabStripVisible } from "./tab-strip";
import { isAllowedNavigationUrl, validateDesktopNavigationUrl } from "./desktop-url-policy";
import { meetingBarDisplay } from "./share-surfaces-policy";
import { canHideWindowsFromCapture } from "./platform-capture-policy";
import { closeHudWindow, getHudWindow, meetingBarBounds, resolveDisplay } from "./hud-windows";
import { openChildWindow } from "./child-windows";
import { DESKTOP_CONTRACT, recordHello } from "./page-contract";
import { nativeStrings, t } from "./i18n";
import { getPinnedWorlds, getRecentWorlds, isWorldPinned, toggleWorldPin } from "./world-history";
import { handleScreenIdentifyCancel, handleScreenIdentifyPick, identifyScreens } from "./screen-identify";
import { ensureScreenPermission, requestScreenPermission, screenPermission } from "./screen-permission";
import { isStartAtLoginEnabled, setStartAtLogin } from "./auto-launch";
import { getWindowModeState, restartToApplyWindowMode, setWindowMode } from "./window-mode";
import { openNativeWorldSwitcher } from "./native-menu";
import { openSettingsWindow } from "./settings-window";
import { setDisplayMediaSource } from "./display-media-source";

const DEFAULT_ADMIN_SIGNUP_URL = "https://admin.workadventu.re/funnel/connection";

// `desktop=true` lets the funnel offer to open the new world in the app once the account exists.
function getAdminSignupUrl(): string {
    const url = new URL(process.env.WA_DESKTOP_ADMIN_SIGNUP_URL || DEFAULT_ADMIN_SIGNUP_URL);
    url.searchParams.set("desktop", "true");
    return url.toString();
}

const FIND_WORLDS_TIMEOUT_MS = 8000;

// The Landing's last email lookup: signInToWorld only opens a world it listed, with the email typed for it.
let lastWorldLookup: { email: string; worlds: FoundWorld[] } | undefined;

const DESKTOP_CAPTURER_ALLOWED_TYPES = new Set(["screen", "window"]);
const DESKTOP_CAPTURER_MAX_THUMBNAIL = { width: 320, height: 180 };
const DESKTOP_CAPTURER_MIN_INTERVAL_MS = 250;

type CapturerCacheEntry = {
    at: number;
    result: DesktopCapturerSource[];
};
const desktopCapturerCacheByFrame = new Map<string, CapturerCacheEntry>();

const keepAwakeByTab = new Map<number, number>();
const unreadByTab = new Map<number, number>();

function sumOf(values: Map<number, number>): number {
    let total = 0;
    for (const value of values.values()) {
        total += value;
    }
    return total;
}

function applyKeepAwake(): void {
    setKeepAwake(sumOf(keepAwakeByTab) > 0);
}

function applyUnreadCount(): void {
    setUnreadCount(sumOf(unreadByTab), getWindow() ?? undefined);
}

function trackPerTab(
    values: Map<number, number>,
    contents: Electron.WebContents,
    value: number,
    apply: () => void
): void {
    if (!values.has(contents.id)) {
        const id = contents.id;
        contents.once("destroyed", () => {
            values.delete(id);
            apply();
        });
    }
    values.set(contents.id, value);
    apply();
}

function clampThumbnailSize(value: unknown): { width: number; height: number } {
    const fallback = DESKTOP_CAPTURER_MAX_THUMBNAIL;
    if (!value || typeof value !== "object") {
        return fallback;
    }
    const candidate = value as { width?: unknown; height?: unknown };
    const width = Math.max(1, Math.min(Number(candidate.width) || fallback.width, fallback.width));
    const height = Math.max(1, Math.min(Number(candidate.height) || fallback.height, fallback.height));
    return { width, height };
}

type AllowedSourceType = "screen" | "window";

function sanitizeDesktopCapturerOptions(options: unknown): Electron.SourcesOptions {
    const raw = (options || {}) as { types?: unknown; thumbnailSize?: unknown };
    const types: AllowedSourceType[] = Array.isArray(raw.types)
        ? raw.types.filter(
              (t): t is AllowedSourceType => typeof t === "string" && DESKTOP_CAPTURER_ALLOWED_TYPES.has(t)
          )
        : [];
    return {
        types: types.length > 0 ? types : ["screen", "window"],
        thumbnailSize: clampThumbnailSize(raw.thumbnailSize),
    };
}

/** Map a `screen:<id>:<n>` desktopCapturer source to its Electron Display.id, so the meeting bar
 * goes on the screen that is actually being shared. */
async function resolveDisplayIdFromScreenSource(sourceId: string): Promise<number | undefined> {
    try {
        const sources = await desktopCapturer.getSources({ types: ["screen"] });
        const match = sources.find((source) => source.id === sourceId);
        if (match && match.display_id) {
            const fromDisplayId = Number(match.display_id);
            if (!Number.isNaN(fromDisplayId)) {
                return fromDisplayId;
            }
        }
    } catch (error) {
        ElectronLog.debug("resolveDisplayIdFromScreenSource getSources failed", error);
    }
    // Fallback: parse the numeric display id out of `screen:<DISPLAY_ID>:<index>`.
    const parsed = /^screen:(\d+):/.exec(sourceId);
    return parsed ? Number(parsed[1]) : undefined;
}

/** Bring the WorkAdventure window to the front, on a user's click (mini window button, notification). */
function focusMainWindow(): void {
    const mainWindow = getWindow();
    if (mainWindow && !mainWindow.isDestroyed()) {
        // macOS: focus() alone leaves another app active, so the window stays behind it.
        if (process.platform === "darwin") app.focus({ steal: true });
        if (mainWindow.isMinimized()) mainWindow.restore();
        mainWindow.show();
        mainWindow.focus();
    }
}

export function emitMuteToggle() {
    // Toggle mic in the on-screen world (only it captures media).
    getControllingWorldContents()?.send("app:on-mute-toggle");
}

export function emitCameraToggle() {
    getControllingWorldContents()?.send("app:on-camera-toggle");
}

function normalizeNotifyPayload(payload: unknown): DesktopNotificationPayload | undefined {
    if (typeof payload === "string") {
        // notify(text), as in contract 1: the text is the body.
        const body = payload.trim();
        return body ? { title: "WorkAdventure", body } : undefined;
    }
    if (payload && typeof payload === "object") {
        const raw = payload as Record<string, unknown>;
        const title = typeof raw.title === "string" && raw.title.trim() ? raw.title.trim() : "WorkAdventure";
        const body = typeof raw.body === "string" ? raw.body.trim() : "";
        // A notification needs at least a title. Body may be empty (short "Follow request from
        // Alice"-style alerts where the whole message fits into the title).
        if (!title && !body) {
            return undefined;
        }
        return {
            title,
            body,
            tag: typeof raw.tag === "string" && raw.tag ? raw.tag : undefined,
            silent: Boolean(raw.silent),
        };
    }
    return undefined;
}

export default () => {
    ipcMain.handle("is-development", () => !app.isPackaged);
    ipcMain.handle("get-version", () => (app.isPackaged ? app.getVersion() : "dev"));

    // The handshake: a world page says which contract it speaks; the app answers with its own.
    ipcMain.on("app:hello", (event, page: unknown) => {
        if (!isWorldContents(event.sender)) {
            event.returnValue = null;
            return;
        }
        recordHello(
            event.sender,
            page && typeof page === "object" ? (page as { contract?: unknown }).contract : undefined
        );
        event.returnValue = { contract: DESKTOP_CONTRACT };
    });

    // app ipc
    // Two tabs on the same world both receive a chat message: show it once.
    const isDuplicateNotification = createNotificationDeduper(2000);
    ipcMain.on("app:notify", (event, payload: unknown) => {
        // Accept both `notify(text)` (a string) and `notifyMessage({title, body, tag, silent})` (an
        // object). Anything else is ignored — the renderer
        // typedef gates this at compile time, but we still guard so a mis-wired call from an
        // untyped surface doesn't crash the main process.
        const options = normalizeNotifyPayload(payload);
        if (!options) {
            return;
        }
        if (isDuplicateNotification(options)) {
            ElectronLog.info("Notification dropped: duplicate from another tab");
            return;
        }
        // The click belongs to the world that raised the notification, which may be a background tab.
        const sender = event.sender;
        showNotification(options, (tag) => {
            focusMainWindow();
            const tab = getTabs().find((candidate) => candidate.view.webContents === sender);
            if (!tab || sender.isDestroyed()) {
                return;
            }
            activateTab(tab.id);
            sender.send("app:on-notification-click", tag ?? "");
        });
    });

    // Keep-awake and the unread badge aggregate every tab: a meeting in a background tab still needs
    // the display on, and each tab must be able to release what it asked for even once it is no
    // longer the active one (otherwise the blocker outlives the meeting). A closed tab's renderer
    // drops its entry.
    ipcMain.on("app:setKeepAwake", (event, enabled: unknown) => {
        if (!isWorldContents(event.sender)) {
            return;
        }
        trackPerTab(keepAwakeByTab, event.sender, enabled ? 1 : 0, applyKeepAwake);
    });

    ipcMain.on("app:setUnreadCount", (event, count: unknown) => {
        if (!isWorldContents(event.sender)) {
            return;
        }
        const parsed = typeof count === "number" && Number.isFinite(count) ? Math.max(0, count) : 0;
        trackPerTab(unreadByTab, event.sender, parsed, applyUnreadCount);
    });

    ipcMain.on("app:setPresence", (event, presence: unknown) => {
        if (!isWorldContents(event.sender) || !presence || typeof presence !== "object") {
            return;
        }
        notePresenceReport(event.sender.id);
        const raw = presence as Record<string, unknown>;
        // Every tab reports whether it is in a meeting: that decides which tab drives media. One
        // meeting at a time: the tab that was in one drops its mic, camera and screen share (they are
        // not turned back on by themselves), and the one entering tells the user.
        const preempted = setTabInMeeting(event.sender, Boolean(raw.inMeeting));
        if (preempted && !preempted.view.webContents.isDestroyed()) {
            preempted.view.webContents.send("app:on-media-preempted");
            event.sender.send("app:on-other-meeting-muted", preempted.appTitle || preempted.urlLabel);
        }
        if (!isFromMainRenderer(event)) {
            return;
        }
        setRendererPresence({
            inMeeting: Boolean(raw.inMeeting),
            withOthers: Boolean(raw.withOthers),
            micEnabled: Boolean(raw.micEnabled),
            cameraEnabled: Boolean(raw.cameraEnabled),
            screenSharing: Boolean(raw.screenSharing),
            inWorld: Boolean(raw.inWorld),
            onboarding: Boolean(raw.onboarding),
            invitationPending: Boolean(raw.invitationPending),
            autoOpenAllowed: raw.autoOpenAllowed !== false,
            status: raw.status,
        });
    });

    // The world page went hidden (the window was fully covered or minimized: the browser engine
    // tracks occlusion on macOS and Windows) or showed again. Only the active tab counts, background
    // tabs are hidden.
    ipcMain.on("app:page-visibility", (event, hidden: unknown) => {
        if (isFromActiveRenderer(event)) {
            onPageVisibilityChange(hidden === true);
        }
    });

    ipcMain.on("app:setTabTitle", (event, title: unknown) => {
        if (!isFromActiveRenderer(event) || typeof title !== "string") {
            return;
        }
        setActiveWorldTitle(title);
    });

    // A white-label world names its own icon (any tab: it shows when that tab is active).
    ipcMain.on("app:setWorldIcon", (event, url: unknown) => {
        if (isWorldContents(event.sender) && event.senderFrame?.parent === null && typeof url === "string") {
            requestWorldIcon(event.sender, url);
        }
    });

    ipcMain.handle("app:getDesktopCapturerSources", async (event, options: unknown) => {
        const config = getDesktopConfig();
        const senderFrame = event.senderFrame;
        const senderUrl = senderFrame?.url ?? "";
        // Refuse: missing frame, sub-frame (iframe), or frame not on an allow-listed origin.
        // Without this, ANY iframe loaded inside the renderer can silently enumerate screens/windows.
        if (!senderFrame || senderFrame.parent !== null || !isAllowedNavigationUrl(senderUrl, config)) {
            ElectronLog.warn(`Rejected desktopCapturer request from disallowed frame "${senderUrl}".`);
            return [];
        }

        const frameKey = `${event.sender.id}:${senderFrame.routingId}`;
        const now = Date.now();
        const cached = desktopCapturerCacheByFrame.get(frameKey);
        // Throttle repeat calls but serve the last-known list instead of a silent empty array.
        // The picker polls once per second and re-mounts on the user's second attempt land inside
        // the throttle window: returning [] then would show "no sources" even though the sources
        // are readily available.
        if (cached && now - cached.at < DESKTOP_CAPTURER_MIN_INTERVAL_MS) {
            return cached.result;
        }

        const sanitized = sanitizeDesktopCapturerOptions(options);
        const sources = await desktopCapturer.getSources(sanitized);
        const result = sources.map((source) => ({
            id: source.id,
            name: source.name,
            thumbnailURL: source.thumbnail.toDataURL(),
            // Electron exposes display_id (as a string) for screen sources; used to place the
            // meeting bar on the correct display.
            display_id: source.display_id ? Number(source.display_id) : undefined,
        }));
        // Entries only serve the throttle window: drop the stale ones (frames of closed tabs and
        // reloads would otherwise keep their thumbnail data URLs forever).
        for (const [key, entry] of desktopCapturerCacheByFrame) {
            if (now - entry.at >= DESKTOP_CAPTURER_MIN_INTERVAL_MS) {
                desktopCapturerCacheByFrame.delete(key);
            }
        }
        desktopCapturerCacheByFrame.set(frameKey, { at: Date.now(), result });
        return result;
    });

    // The picker's source, shared next through getDisplayMedia() to carry the computer sound.
    ipcMain.handle("app:selectDisplayMediaSource", (event, sourceId: unknown) => {
        const senderFrame = event.senderFrame;
        if (
            !senderFrame ||
            senderFrame.parent !== null ||
            !isAllowedNavigationUrl(senderFrame.url, getDesktopConfig()) ||
            typeof sourceId !== "string" ||
            !/^(screen|window):/.test(sourceId)
        ) {
            return false;
        }
        setDisplayMediaSource(senderFrame, sourceId);
        return true;
    });

    // "Identify screens": pop a big-numbered, click-to-share overlay on every physical display and
    // resolve the screen source the user clicks (null on Escape) — so a screen can be picked by
    // clicking it directly instead of matching thumbnails. Only the active world renderer (the
    // screen-share picker) may start it; the overlay windows themselves raise :pick / :cancel over
    // their own preload (window.WAScreenPick), so those two are not gated on the main renderer.
    ipcMain.handle("app:screen-identify:start", (event) => {
        if (!isFromActiveRenderer(event)) {
            ElectronLog.warn("Rejected screen-identify request from non-main renderer");
            return null;
        }
        return identifyScreens();
    });
    ipcMain.on("app:screen-identify:pick", (event) => {
        // The sender is one of the overlay windows; the module maps its webContents id → display.
        handleScreenIdentifyPick(event.sender.id);
    });
    ipcMain.on("app:screen-identify:cancel", () => {
        handleScreenIdentifyCancel();
    });

    // ---- Desktop navigation (first-launch Landing + in-game world switcher) ----
    // Validate a user-supplied world URL before handing it to the main window. This gives both
    // UIs a useful error instead of silently falling back to the portal.
    ipcMain.handle("app:navigation:joinWorld", async (event, rawUrl: unknown) => {
        if (!isFromActiveRenderer(event)) {
            ElectronLog.warn("Rejected world navigation from non-main renderer");
            return { ok: false, error: t("landing.desktopOnly") };
        }
        const validation = validateDesktopNavigationUrl(rawUrl, getDesktopConfig());
        if (!validation.ok) {
            // A WorkAdventure server the user has not added: the Landing, loaded in this tab as the world would
            // have been, asks whether to add it. Only the user can, from there (trustServerAndJoin).
            if (
                validation.code === "urlNotAllowed" &&
                typeof rawUrl === "string" &&
                (await isWorkAdventureServer(rawUrl.trim()))
            ) {
                await loadLandingPage({ trust: rawUrl.trim() });
                return { ok: true };
            }
            return { ok: false, error: t(`landing.${validation.code}`) };
        }
        const safeUrl = validation.url;
        if (await switchToOpenWorld(safeUrl, event.sender)) {
            return { ok: true };
        }
        try {
            const loaded = await loadDesktopTarget(safeUrl);
            return loaded ? { ok: true } : { ok: false, error: t("landing.roomNotLoaded") };
        } catch (error) {
            ElectronLog.error(`app:navigation:joinWorld failed for ${safeUrl}`, error);
            return { ok: false, error: error instanceof Error ? error.message : t("landing.openRoomFailed") };
        }
    });

    // The user confirmed, on the native Landing, to add a server the admin does not know (self-hosted).
    ipcMain.handle("app:navigation:trustServerAndJoin", async (event, rawUrl: unknown) => {
        if (!isFromNativeLanding(event) || typeof rawUrl !== "string") {
            ElectronLog.warn("Rejected a server trust request from outside the native landing page");
            return { ok: false, error: t("landing.desktopOnly") };
        }
        if (!trustServer(rawUrl.trim())) {
            return { ok: false, error: t("landing.urlNotAllowed") };
        }
        const validation = validateDesktopNavigationUrl(rawUrl, getDesktopConfig());
        if (!validation.ok) {
            return { ok: false, error: t(`landing.${validation.code}`) };
        }
        if (await switchToOpenWorld(validation.url, event.sender)) {
            return { ok: true };
        }
        try {
            const loaded = await loadDesktopTarget(validation.url);
            return loaded ? { ok: true } : { ok: false, error: t("landing.roomNotLoaded") };
        } catch (error) {
            ElectronLog.error(`app:navigation:trustServerAndJoin failed for ${validation.url}`, error);
            return { ok: false, error: t("landing.openRoomFailed") };
        }
    });

    // The worlds the WorkAdventure administration (the portal) knows for an email. The email goes in the
    // body, not the URL, to stay out of access logs, and is never logged here either.
    ipcMain.handle("app:navigation:findWorlds", async (event, rawEmail: unknown) => {
        if (!isFromNativeLanding(event)) {
            ElectronLog.warn("Rejected a world lookup from outside the native landing page");
            return { ok: false, error: t("landing.desktopOnly") };
        }
        const email = typeof rawEmail === "string" ? rawEmail.trim() : "";
        if (!isPlausibleEmail(email)) {
            return { ok: false, error: t("landing.emailInvalid") };
        }
        try {
            const response = await net.fetch(new URL("/api/desktop/worlds", getDesktopConfig().portalUrl).toString(), {
                method: "POST",
                headers: { "Content-Type": "application/json", Accept: "application/json" },
                body: JSON.stringify({ email }),
                signal: AbortSignal.timeout(FIND_WORLDS_TIMEOUT_MS),
            });
            if (response.status === 429) {
                return { ok: false, error: t("landing.lookupThrottled") };
            }
            if (response.status === 422) {
                return { ok: false, error: t("landing.emailInvalid") };
            }
            if (!response.ok) {
                throw new Error(`HTTP ${response.status}`);
            }
            const worlds = parseFoundWorlds(await response.json());
            lastWorldLookup = { email, worlds };
            return {
                ok: true,
                worlds: worlds.map(({ name, organization, url, thumbnail }) => ({
                    name,
                    organization,
                    url,
                    thumbnail,
                })),
            };
        } catch (error) {
            ElectronLog.warn("The world lookup by email failed", error);
            return { ok: false, error: t("landing.lookupFailed") };
        }
    });

    ipcMain.handle("app:navigation:signInToWorld", async (event, rawUrl: unknown) => {
        if (!isFromNativeLanding(event)) {
            ElectronLog.warn("Rejected a sign-in request from outside the native landing page");
            return { ok: false, error: t("landing.desktopOnly") };
        }
        const lookup = lastWorldLookup;
        const world = lookup?.worlds.find((found) => found.url === rawUrl);
        if (!lookup || !world) {
            return { ok: false, error: t("landing.signInFailed") };
        }
        // Listed by our own administration over HTTPS: a white-label domain of the service, which the
        // world loads on once signed in. Trusted like the built-in servers, without asking.
        if (!isAllowedNavigationUrl(world.url, getDesktopConfig())) {
            trustServer(world.url);
        }
        try {
            return (await signInFromLanding(loginUrlWithHint(world.loginUrl, lookup.email)))
                ? { ok: true }
                : { ok: false, error: t("landing.signInFailed") };
        } catch (error) {
            ElectronLog.error(`app:navigation:signInToWorld failed for ${world.url}`, error);
            return { ok: false, error: t("landing.signInFailed") };
        }
    });

    ipcMain.handle("app:navigation:getRecentWorlds", (event) => {
        if (!isFromNativeLanding(event)) {
            ElectronLog.warn("Rejected recent worlds request from outside the native landing page");
            return [];
        }
        return getRecentWorlds();
    });

    ipcMain.handle("app:navigation:getPinnedWorlds", (event) => {
        // Pinned worlds are shown on the native Landing and in the in-game switcher, both of which
        // run in the main renderer.
        if (!isFromActiveRenderer(event)) {
            ElectronLog.warn("Rejected pinned worlds request from non-main renderer");
            return [];
        }
        return getPinnedWorlds();
    });

    ipcMain.handle("app:navigation:togglePin", (event, rawUrl: unknown) => {
        if (!isFromActiveRenderer(event)) {
            ElectronLog.warn("Rejected pin toggle from non-main renderer");
            return { ok: false, error: t("landing.desktopOnly") };
        }
        if (typeof rawUrl !== "string" || !rawUrl.trim()) {
            return { ok: false, error: "A room URL is required." };
        }
        const pinned = toggleWorldPin(rawUrl);
        return { ok: true, pinned };
    });

    ipcMain.handle("app:navigation:isPinned", (event, rawUrl: unknown) => {
        if (!isFromActiveRenderer(event) || typeof rawUrl !== "string") {
            return false;
        }
        return isWorldPinned(rawUrl);
    });

    // ---- Tab strip ----
    // All tab operations must originate from the strip's own webContents (the only holder of the
    // preload-tabs script), so no world page can spawn/close tabs on its own.
    ipcMain.on("app:tabs:ready", (event) => {
        markTabStripReady(event.sender);
    });
    // Native pages' strings, in the OS language. Synchronous IPC: returnValue must ALWAYS be set,
    // otherwise the calling page stays blocked.
    ipcMain.on("app:i18n:tabs", (event) => {
        event.returnValue = isTabStripSender(event.sender) ? nativeStrings("tabs.") : null;
    });
    ipcMain.on("app:i18n:landing", (event) => {
        event.returnValue = isFromNativeLanding(event) ? nativeStrings("landing.") : null;
    });
    ipcMain.on("app:tabs:new", (event) => {
        if (!isTabStripSender(event.sender)) {
            return;
        }
        void openWorldTab();
    });
    ipcMain.on("app:tabs:activate", (event, id: unknown) => {
        if (!isTabStripSender(event.sender) || typeof id !== "string") {
            return;
        }
        activateTab(id);
    });
    ipcMain.on("app:tabs:close", (event, id: unknown) => {
        if (!isTabStripSender(event.sender) || typeof id !== "string") {
            return;
        }
        closeTab(id);
    });

    ipcMain.handle("app:navigation:openAdminSignup", async (event) => {
        if (!isFromActiveRenderer(event)) {
            ElectronLog.warn("Rejected admin signup navigation from non-main renderer");
            return { ok: false, error: t("landing.desktopOnly") };
        }
        try {
            await shell.openExternal(getAdminSignupUrl());
            return { ok: true };
        } catch (error) {
            ElectronLog.error("Failed to open the admin signup URL", error);
            return { ok: false, error: t("landing.signupFailed") };
        }
    });

    // ---- Screen recording permission (macOS) ----
    // Asked from the Landing at first launch, so that the restart macOS requires happens before any
    // conversation, and checked before each share.
    ipcMain.handle("app:screen-permission:get", (event) =>
        isFromActiveRenderer(event) ? screenPermission() : "not-needed"
    );
    ipcMain.handle("app:screen-permission:request", (event) =>
        isFromNativeLanding(event) ? requestScreenPermission() : screenPermission()
    );
    ipcMain.handle("app:screen-permission:ensure", (event) =>
        isFromActiveRenderer(event) ? ensureScreenPermission() : false
    );

    // ---- Start at login (WorkAdventure's "Desktop application" settings) ----
    ipcMain.handle("app:start-at-login:get", (event) => isFromActiveRenderer(event) && isStartAtLoginEnabled());
    ipcMain.handle("app:start-at-login:set", (event, enabled: unknown) => {
        if (!isFromActiveRenderer(event)) {
            return false;
        }
        setStartAtLogin(enabled === true);
        return isStartAtLoginEnabled();
    });
    ipcMain.handle("app:window-mode:get", (event) => (isFromActiveRenderer(event) ? getWindowModeState() : undefined));
    ipcMain.handle("app:window-mode:set", (event, mode: unknown) => {
        if (!isFromActiveRenderer(event) || (mode !== "x11" && mode !== "wayland")) {
            return undefined;
        }
        return setWindowMode(mode);
    });
    ipcMain.on("app:window-mode:restart", (event) => {
        if (isFromActiveRenderer(event)) {
            restartToApplyWindowMode();
        }
    });
    // WorkAdventure's "Desktop application" settings point to the app's own window.
    ipcMain.on("app:settings:open", (event) => {
        if (isFromActiveRenderer(event)) {
            openSettingsWindow();
        }
    });
    // The "Open a room…" entry of WorkAdventure's profile menu, like the application menu's.
    ipcMain.on("app:landing:open", (event) => {
        if (isFromActiveRenderer(event)) {
            openNativeWorldSwitcher();
        }
    });

    // ---- Picture-in-Picture (native utility window) ----
    // The PiP utility window is a frameless, always-on-top BrowserWindow that mirrors video tracks
    // from the main renderer via a renderer↔renderer RTCPeerConnection. All SDP/ICE signalling is
    // relayed through the main process; no external network is involved.
    // "The main renderer" is now the ACTIVE world view (the on-screen tab). Media / PiP / presence
    // / presenter / navigation IPC is only honoured from the foreground world; a backgrounded tab
    // must not drive the tray, PiP or capture. Window operations still use getWindow() (the shell).
    // Media / PiP / presence / presenter IPC follows the tab that drives media (the one in a meeting,
    // else the active one: see tab-manager); navigation IPC is the on-screen tab's.
    function isFromMainRenderer(event: Electron.IpcMainInvokeEvent | Electron.IpcMainEvent): boolean {
        return isControllingWorldContents(event.sender);
    }

    function isFromActiveRenderer(event: Electron.IpcMainInvokeEvent | Electron.IpcMainEvent): boolean {
        return isActiveWorldContents(event.sender);
    }

    function isFromNativeLanding(event: Electron.IpcMainInvokeEvent | Electron.IpcMainEvent): boolean {
        if (!isFromActiveRenderer(event) || event.senderFrame?.parent !== null) {
            return false;
        }
        // Whatever its query: the page is reloaded with `?error=…` after a failed navigation.
        return isLandingPageUrl(event.senderFrame.url);
    }

    // The mini window (a child window of the world page): opened and closed by hand from the
    // world (its PiP button, its close button) and its "back to WorkAdventure" button.
    ipcMain.on("app:windows:toggle-mini-window", (event) => {
        if (isFromMainRenderer(event)) {
            toggleMiniWindow();
        }
    });
    ipcMain.on("app:windows:open-mini-window", (event) => {
        if (isFromMainRenderer(event)) {
            openMiniWindow();
        }
    });
    ipcMain.on("app:windows:dismiss-mini-window", (event) => {
        if (isFromMainRenderer(event)) {
            dismissMiniWindow();
        }
    });
    // The meeting bar's "Display tabs": shows or hides the tab strip (non-destructive; the native menu
    // keeps the multi-tab confirmation).
    ipcMain.handle("app:windows:tab-strip-shown", (event) =>
        isFromMainRenderer(event) ? settings.get("tab_bar_enabled") !== false : false
    );
    ipcMain.on("app:windows:toggle-tab-strip", (event) => {
        if (!isFromMainRenderer(event)) return;
        const shown = settings.get("tab_bar_enabled") === false;
        settings.set("tab_bar_enabled", shown);
        setTabStripVisible(shown);
    });
    ipcMain.on("app:windows:focus-main", (event) => {
        if (isFromMainRenderer(event)) {
            focusMainWindow();
        }
    });

    ipcMain.on("app:windows:annotation-state", (event, state: unknown) => {
        if (!isFromMainRenderer(event)) return;
        void setAnnotationState(event.sender, state).catch((error) =>
            ElectronLog.warn("Annotation window failed", error)
        );
    });

    // ---- Presenter meeting bar ----
    // A content-protected child window of the world page, placed on the SHARED display: the presenter
    // sees it, the captured stream does not. The page renders it (child-windows.ts).
    async function resolveHudDisplayId(opts: unknown): Promise<number | undefined> {
        const options = (opts && typeof opts === "object" ? opts : {}) as { displayId?: unknown; sourceId?: unknown };
        let displayId = typeof options.displayId === "number" ? options.displayId : undefined;
        if (displayId === undefined && typeof options.sourceId === "string" && options.sourceId.startsWith("screen:")) {
            displayId = await resolveDisplayIdFromScreenSource(options.sourceId);
        }
        return displayId;
    }

    // The user's share started, changed source, or stopped (null). The app places what floats during
    // it (share-surfaces-policy): the meeting bar here, the mini window through its controller.
    let shareSourceGeneration = 0;
    ipcMain.on("app:screen-share-source", (event, source: unknown) => {
        if (!isFromMainRenderer(event)) return;
        const generation = ++shareSourceGeneration;
        const sharing = source !== null && typeof source === "object";
        resolveHudDisplayId(source)
            .then((displayId) => {
                if (generation !== shareSourceGeneration || !isFromMainRenderer(event)) return undefined;
                setSharedScreenDisplay(displayId);
                setAnnotationSource(sharing ? displayId : undefined);
                const barDisplayId = meetingBarDisplay({
                    canHideFromCapture: canHideWindowsFromCapture(process.platform),
                    sharing,
                    sharedDisplayId: displayId,
                    pointerDisplayId: screen.getDisplayNearestPoint(screen.getCursorScreenPoint()).id,
                });
                if (barDisplayId === undefined) {
                    closeHudWindow("meeting-bar");
                    return undefined;
                }
                // Already open (the share changed source): move it to the newly shared screen.
                const bar = getHudWindow("meeting-bar");
                if (bar) {
                    bar.setBounds(meetingBarBounds(resolveDisplay(barDisplayId, "meeting-bar")));
                    return undefined;
                }
                return openChildWindow("meeting-bar", barDisplayId);
            })
            .catch((error) => ElectronLog.debug("Unable to place the meeting bar", error));
    });
};
