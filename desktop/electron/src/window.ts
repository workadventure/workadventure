import { BrowserWindow, app, desktopCapturer, net, shell, session } from "electron";
import ElectronLog from "electron-log";
import http from "http";
import crypto from "crypto";
import windowStateKeeper from "electron-window-state";
import path from "path";
import settings from "./settings";
import { configureSessionPermissions } from "./session-permissions";
import { createDesktopCallbackPage } from "./desktop-callback-page";
import { getDesktopConfig, isWorkAdventureServer } from "./origin-verification";
import { nativeLocale, t } from "./i18n";
import { textDirection } from "./native-locale-policy";
import { createDesktopWindowTitle } from "./app-name-policy";
import {
    createDesktopLoginUrl,
    createDesktopLogoutUrl,
    desktopBrowserFlowReturnUrl,
    createRoomUrlWithAuthToken,
    isAllowedNavigationUrl,
    isDesktopBrowserFlowUrl,
    isDesktopLoginUrl,
    isRoomUrl,
    isWorldSignOutUrl,
    isSameRoomUrl,
    opensInApp,
    stripSensitiveQueryParams,
    worldKeyOf,
    type DesktopAuthCallback,
    type DesktopConfig,
} from "./desktop-url-policy";
import { shouldMaximizeBeforeLoad } from "./window-state-policy";
import { reachWorldDeadlineAction, reachWorldWatchdogStep } from "./reach-world-policy";
import { usesSystemScreenSharePicker } from "./platform-capture-policy";
import { forgetLastRoomUrl, rememberWorldUrl } from "./world-history";
import { onMainWindowFocus, onMainWindowHidden, onMainWindowShown, stopMiniWindow } from "./mini-window-controller";
import { getPresenceSnapshot, hasReportedPresenceSince, onPresenceChange, resetPresence } from "./presence";
import {
    activateTab,
    closeTab,
    createWorldView,
    findTabShowingWorld,
    getActiveTabId,
    getActiveWorldIcon,
    getActiveWorldContents,
    getControllingWorldContents,
    getTabByContents,
    getTabs,
    isActiveWorldContents,
    isControllingWorldContents,
    layoutActiveView,
    onControllingTabChange,
    onTabsChange,
    resetTabs,
    setShell,
} from "./tab-manager";
import { createTabStrip, resetTabStrip } from "./tab-strip";

// Re-exported so ipc.ts (and others) target the active world view without importing tab-manager
// directly — window.ts remains the single entry point for "the renderer to talk to".
export {
    getActiveWorldContents,
    getControllingWorldContents,
    isActiveWorldContents,
    isControllingWorldContents,
} from "./tab-manager";
import { showWorldIcon } from "./world-icon";
import { closeAllHudWindows } from "./hud-windows";
import { keepRunningOnClose } from "./close-to-tray";
import { adoptChildWindow, childWindowOptions } from "./child-windows";
import { forgetPage } from "./page-contract";
import { landingPageUrl } from "./landing-page";
import { takeDisplayMediaSource } from "./display-media-source";

// The shell window stays hidden until the first world page finishes loading. `did-fail-load` covers
// errors, but not a server that accepts the connection and then goes quiet (captive portal, DNS
// black hole at login): loadURL simply never settles and the window never appears. Reveal it anyway
// after this delay — the world's own loading screen beats an app with no window at all.
const INITIAL_REVEAL_FALLBACK_MS = 8000;
// Reaching the map is the whole point of the app, and the page's `load` event does not mean we got
// there — it only means the bundle arrived. Everything that actually puts the user in a world runs
// after it (Phaser boot, gameManager.init, map download, WS connect), and none of it fires
// `did-fail-load` when it stalls: the user just watches a loading screen that never ends. The
// renderer already reports when it is in (presence.inWorld, driven by gameSceneIsLoadedStore), so
// treat that as the success criterion and bounce back to the Landing if it never comes. The clock
// stops on the first-connection screens (name, Woka, camera): they wait for the user, not the network.
const REACH_WORLD_TIMEOUT_MS = 45_000;
const DESKTOP_CALLBACK_FLOW_TTL_MS = 5 * 60 * 1000;
const DESKTOP_CALLBACK_SECRET_BYTES = 32;
const DESKTOP_CALLBACK_STATE_BYTES = 16;

type DesktopCallbackFlow = {
    state: string;
    secret: string;
    expiresAt: number;
    kind: "auth" | "logout";
    // The sign-in or sign-out page's: its pusher, the only server the code is exchanged with.
    origin: string;
    // Where a sign-in the user gave up on ("Anonymous") goes back to: the pending screen's Back.
    returnUrl: string | undefined;
};

let mainWindow: BrowserWindow | undefined;
let pendingDeepLinkUrl: string | undefined;
let desktopAuthCallbackServer: http.Server | undefined;
let desktopCallbackServerOrigin: string | undefined;
let landingRecoveryInProgress = false;
let tabListenersWired = false;
let initialRevealTimer: ReturnType<typeof setTimeout> | undefined;
let reachWorldTimer: ReturnType<typeof setTimeout> | undefined;
let stopWatchingPresence: (() => void) | undefined;
// The view and the navigation the watchdog judges: its front must have reported presence since then.
let reachWorldContentsId: number | undefined;
let reachWorldNavigationStartedAt = 0;
// A background start (the app started with the computer): the window stays hidden until the user opens it,
// from the tray, the Dock or a second launch. Nothing reveals it by itself meanwhile.
let backgroundStart = false;
// A sign-in the world asked for while nobody was looking: the browser opens once the user opens the window.
let deferredBrowserFlowUrl: string | undefined;
const desktopCallbackFlows = new Map<string, DesktopCallbackFlow>();

function randomToken(bytes: number) {
    return crypto.randomBytes(bytes).toString("hex");
}

function purgeExpiredDesktopCallbackFlows(now = Date.now()) {
    for (const [secret, flow] of desktopCallbackFlows) {
        if (flow.expiresAt <= now) {
            desktopCallbackFlows.delete(secret);
        }
    }
}

function consumeDesktopCallbackFlow(secret: string, state: string | null): DesktopCallbackFlow | undefined {
    purgeExpiredDesktopCallbackFlows();
    if (!secret || !state) {
        return undefined;
    }
    const flow = desktopCallbackFlows.get(secret);
    if (!flow) {
        return undefined;
    }
    desktopCallbackFlows.delete(secret);
    if (flow.expiresAt <= Date.now()) {
        return undefined;
    }
    try {
        const a = Buffer.from(flow.state, "utf8");
        const b = Buffer.from(state, "utf8");
        if (a.length !== b.length || !crypto.timingSafeEqual(a, b)) {
            return undefined;
        }
    } catch {
        return undefined;
    }
    return flow;
}

function registerDesktopCallbackFlow(kind: "auth" | "logout", pageUrl: string): DesktopCallbackFlow {
    purgeExpiredDesktopCallbackFlows();
    const flow: DesktopCallbackFlow = {
        state: randomToken(DESKTOP_CALLBACK_STATE_BYTES),
        secret: randomToken(DESKTOP_CALLBACK_SECRET_BYTES),
        expiresAt: Date.now() + DESKTOP_CALLBACK_FLOW_TTL_MS,
        kind,
        origin: new URL(pageUrl).origin,
        returnUrl: desktopBrowserFlowReturnUrl(pageUrl, getDesktopConfig()),
    };
    desktopCallbackFlows.set(flow.secret, flow);
    return flow;
}

function buildLoopbackCallbackUrl(origin: string, flow: DesktopCallbackFlow): string {
    const path = flow.kind === "auth" ? "/auth/callback" : "/logout/callback";
    const url = new URL(`${path}/${flow.secret}`, origin);
    url.searchParams.set("state", flow.state);
    return url.toString();
}

export function getWindow() {
    return mainWindow;
}

function cancelReachWorldWatchdog() {
    if (reachWorldTimer !== undefined) {
        clearTimeout(reachWorldTimer);
        reachWorldTimer = undefined;
    }
    if (stopWatchingPresence) {
        stopWatchingPresence();
        stopWatchingPresence = undefined;
    }
}

/**
 * Watch the load of a room until the renderer says it is in the world. Only one watchdog is ever
 * live (arming cancels the previous one) and the recovery targets the active view, so it always
 * describes the tab the user is looking at. Portal and Landing loads have no game scene to wait for.
 */
function armReachWorldWatchdog(target: string, contentsId: number, navigationStartedAt: number) {
    cancelReachWorldWatchdog();
    if (!isRoomUrl(target)) {
        return;
    }
    reachWorldContentsId = contentsId;
    reachWorldNavigationStartedAt = navigationStartedAt;

    let startedAt = Date.now();
    stopWatchingPresence = onPresenceChange(() => {
        switch (reachWorldWatchdogStep(getPresenceSnapshot(), reachWorldTimer !== undefined)) {
            case "reached":
                ElectronLog.info(`Reached the world in ${Date.now() - startedAt}ms.`);
                cancelReachWorldWatchdog();
                break;
            case "pause":
                if (reachWorldTimer !== undefined) {
                    clearTimeout(reachWorldTimer);
                    reachWorldTimer = undefined;
                }
                break;
            case "resume":
                // Done with the first-connection screens: the world gets the whole budget again.
                startedAt = Date.now();
                scheduleReachWorldDeadline(startedAt);
                break;
        }
    });
    scheduleReachWorldDeadline(startedAt);
}

function isMainWindowOnScreen() {
    return Boolean(mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible() && !mainWindow.isMinimized());
}

function scheduleReachWorldDeadline(startedAt: number) {
    reachWorldTimer = setTimeout(() => {
        reachWorldTimer = undefined;
        const frontReportsPresence =
            reachWorldContentsId !== undefined &&
            hasReportedPresenceSince(reachWorldContentsId, reachWorldNavigationStartedAt);
        switch (reachWorldDeadlineAction(getPresenceSnapshot(), frontReportsPresence)) {
            case "reached":
                cancelReachWorldWatchdog();
                return;
            case "wait":
                // Paused: the presence listener restarts the clock when the user leaves those screens.
                return;
            case "unknown":
                ElectronLog.info("The world does not report its presence: its load is not judged.");
                cancelReachWorldWatchdog();
                return;
        }
        // Chromium schedules no animation frames for a hidden or minimized window, which freezes the
        // world's boot loop — frozen, not broken. Bouncing to the Landing here would destroy the
        // world the user is coming back to, so keep waiting and only judge it once it is on screen.
        if (!isMainWindowOnScreen()) {
            scheduleReachWorldDeadline(startedAt);
            return;
        }
        cancelReachWorldWatchdog();
        ElectronLog.warn(
            `The world did not finish loading within ${REACH_WORLD_TIMEOUT_MS}ms (${
                Date.now() - startedAt
            }ms since navigation).`
        );
        void recoverToLandingWithError(t("landing.loadTimeout"));
    }, REACH_WORLD_TIMEOUT_MS);
}

function cancelInitialRevealFallback() {
    if (initialRevealTimer !== undefined) {
        clearTimeout(initialRevealTimer);
        initialRevealTimer = undefined;
    }
}

function armInitialRevealFallback() {
    cancelInitialRevealFallback();
    initialRevealTimer = setTimeout(() => {
        initialRevealTimer = undefined;
        if (!mainWindow || mainWindow.isDestroyed() || mainWindow.isVisible()) {
            return;
        }
        ElectronLog.warn(`Initial load did not settle within ${INITIAL_REVEAL_FALLBACK_MS}ms; revealing the window.`);
        showWindow();
    }, INITIAL_REVEAL_FALLBACK_MS);
}

function showWindow() {
    cancelInitialRevealFallback();
    if (!mainWindow) {
        return;
    }

    if (mainWindow.isMinimized()) {
        mainWindow.restore();
    }

    mainWindow.show();
    mainWindow.focus();
    refreshRendererViewport("show");
}

/** A load settled: show the window, unless the app started in the background. Then only the user opens it. */
function revealWindow() {
    if (!backgroundStart) {
        showWindow();
    }
}

/** The user opened the window: the app is in the foreground from now on. */
function endBackgroundStart() {
    if (!backgroundStart) {
        return;
    }
    backgroundStart = false;
    const url = deferredBrowserFlowUrl;
    deferredBrowserFlowUrl = undefined;
    if (url) {
        openDesktopBrowserFlow(url).catch((error) => ElectronLog.error("Could not open the deferred sign-in.", error));
    }
}

function refreshRendererViewport(reason: string) {
    // Re-fit the active world view to the shell, then nudge its renderer to re-measure. The view
    // bounds are managed by the tab manager; a window resize/show is when they need re-applying.
    layoutActiveView();

    const dispatchResize = () => {
        const contents = getActiveWorldContents();
        if (!contents) {
            return;
        }
        void contents
            .executeJavaScript(
                `requestAnimationFrame(() => {
                    window.dispatchEvent(new Event("resize"));
                    requestAnimationFrame(() => window.dispatchEvent(new Event("resize")));
                });`,
                true
            )
            .catch((error) => {
                ElectronLog.debug(`Could not refresh renderer viewport after ${reason}.`, error);
            });
    };

    dispatchResize();
    setTimeout(dispatchResize, 100);
}

function shouldOpenExternally(url: string, config: DesktopConfig) {
    return !isAllowedNavigationUrl(url, config);
}

async function openExternal(url: string) {
    let protocol: string;
    try {
        protocol = new URL(url).protocol;
    } catch {
        return;
    }
    // Intentionally exclude "workadventure:" — only OS-level handlers (app.on('open-url') /
    // second-instance argv) should be able to drive the desktop auth callback. Allowing the
    // renderer to re-enter via shell.openExternal would let any in-app page (incl. XSS) trigger
    // openDesktopAuthCallback without an OS confirmation dialog.
    if (!["http:", "https:", "mailto:"].includes(protocol)) {
        return;
    }

    await shell.openExternal(url);
}

function escapeHtml(value: string) {
    return value
        .replaceAll("&", "&amp;")
        .replaceAll("<", "&lt;")
        .replaceAll(">", "&gt;")
        .replaceAll('"', "&quot;")
        .replaceAll("'", "&#39;");
}

/** The screen shown while signing in or out in the browser: the only data: page a world view loads. */
function isBrowserFlowPendingScreen(contents: Electron.WebContents) {
    return contents.getURL().startsWith("data:");
}

/** Back with no world to return to. Never loaded: a data: page cannot link to the Landing (file:), so will-navigate opens it. */
const BACK_TO_LANDING = "https://landing.invalid/";

async function showDesktopBrowserFlowPendingScreen(title: string, message: string, actionUrl: string) {
    const contents = getActiveWorldContents();
    if (!contents) {
        return;
    }

    // Signing in is a legitimate detour that outlives the world-load budget — drop the watchdog so
    // it cannot bounce the user out of the login flow mid-way.
    cancelReachWorldWatchdog();

    // "Reopen the browser" lands here again: keep the one pending screen, so Back leaves it in one step.
    if (isBrowserFlowPendingScreen(contents)) {
        showWindow();
        return;
    }

    const safeActionUrl = escapeHtml(actionUrl);
    const safeBackUrl = escapeHtml(desktopBrowserFlowReturnUrl(actionUrl, getDesktopConfig()) ?? BACK_TO_LANDING);
    const safeTitle = escapeHtml(title);
    const safeMessage = escapeHtml(message);
    const html = `<!doctype html>
<html lang="${nativeLocale()}" dir="${textDirection(nativeLocale())}">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${escapeHtml(t("auth.pageTitle"))}</title>
  <style>
    html, body { height: 100%; margin: 0; }
    body {
      display: grid;
      place-items: center;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      color: #f8fafc;
      background: #111827;
    }
    main { width: min(520px, calc(100vw - 48px)); }
    h1 { margin: 0 0 12px; font-size: 28px; font-weight: 700; letter-spacing: 0; }
    p { margin: 0 0 22px; color: #cbd5e1; line-height: 1.5; }
    a {
      display: inline-block;
      border-radius: 8px;
      padding: 12px 16px;
      background: #4353ff;
      color: white;
      text-decoration: none;
      font-weight: 600;
    }
    a + a { margin-inline-start: 8px; background: transparent; box-shadow: inset 0 0 0 1px #475569; }
  </style>
</head>
<body>
  <main>
    <h1>${safeTitle}</h1>
    <p>${safeMessage}</p>
    <a href="${safeActionUrl}">${escapeHtml(t("auth.reopenBrowser"))}</a>
    <a href="${safeBackUrl}">${escapeHtml(t("auth.back"))}</a>
  </main>
</body>
</html>`;

    // The page this replaces may still be loading (the /login page the Login button goes through, which
    // sent the user here): Electron then rejects with that page's ERR_ABORTED, though this one loads.
    await contents.loadURL(`data:text/html;charset=utf-8,${encodeURIComponent(html)}`).catch((error) => {
        ElectronLog.debug("The page before the browser flow screen did not finish loading.", error);
    });
    showWindow();
}

async function openDesktopLogin(url: string) {
    const callbackOrigin = await ensureDesktopCallbackServer();
    const flow = registerDesktopCallbackFlow("auth", url);
    const desktopLoginUrl = createDesktopLoginUrl(url, buildLoopbackCallbackUrl(callbackOrigin, flow));
    await openExternal(desktopLoginUrl);
    await showDesktopBrowserFlowPendingScreen(t("auth.signingInTitle"), t("auth.signingInMessage"), desktopLoginUrl);
}

async function openDesktopLogout(url: string) {
    const callbackOrigin = await ensureDesktopCallbackServer();
    const flow = registerDesktopCallbackFlow("logout", url);
    const desktopLogoutUrl = createDesktopLogoutUrl(url, buildLoopbackCallbackUrl(callbackOrigin, flow));
    await openExternal(desktopLogoutUrl);
    await showDesktopBrowserFlowPendingScreen(t("auth.signingOutTitle"), t("auth.signingOutMessage"), desktopLogoutUrl);
}

async function openDesktopBrowserFlow(url: string) {
    // Nobody looks at a window that started in the background: the browser opens when the user opens it.
    if (backgroundStart) {
        deferredBrowserFlowUrl = url;
        return;
    }
    if (isDesktopLoginUrl(url)) {
        await openDesktopLogin(url);
        return;
    }

    await openDesktopLogout(url);
}

/**
 * Sign in to a world straight from the Landing, through the same browser flow as the world's own Login
 * button: the user comes back in the world signed in, never as a guest first. False if `loginUrl` is not
 * a sign-in page the app may open.
 */
export async function signInFromLanding(loginUrl: string): Promise<boolean> {
    if (!isDesktopLoginUrl(loginUrl) || !isDesktopBrowserFlowUrl(loginUrl, getDesktopConfig())) {
        return false;
    }
    await openDesktopLogin(loginUrl);
    return true;
}

// Login and logout run in the system browser (RFC 8252: IdPs such as Google refuse embedded web
// views, and the user keeps their browser session and password manager). Once the browser hits the
// loopback, pull the app back in front of it.
function bringAppToFront() {
    if (process.platform === "darwin") {
        app.focus({ steal: true });
    }
    showWindow();
}

function isLoopbackHostHeader(host: string | undefined, port: number) {
    if (!host) {
        return false;
    }
    const expected = new Set([`127.0.0.1:${port}`, `localhost:${port}`, `[::1]:${port}`]);
    return expected.has(host.toLowerCase());
}

function maybeStopDesktopCallbackServer() {
    if (desktopCallbackFlows.size > 0) {
        return;
    }
    if (!desktopAuthCallbackServer) {
        return;
    }
    const server = desktopAuthCallbackServer;
    const previousOrigin = desktopCallbackServerOrigin;
    desktopAuthCallbackServer = undefined;
    desktopCallbackServerOrigin = undefined;
    server.close((err) => {
        if (err) {
            ElectronLog.debug(`Desktop callback server close error.`, err);
        } else if (previousOrigin) {
            ElectronLog.info(`Desktop callback server stopped (${previousOrigin}).`);
        }
    });
}

function ensureDesktopCallbackServer(): Promise<string> {
    if (desktopCallbackServerOrigin && desktopAuthCallbackServer) {
        return Promise.resolve(desktopCallbackServerOrigin);
    }

    const server = http.createServer((request, response) => {
        const address = server.address();
        const port = address && typeof address !== "string" ? address.port : 0;

        if (request.method !== "GET" && request.method !== "HEAD") {
            response.writeHead(405, { "Content-Type": "text/plain; charset=utf-8", Allow: "GET, HEAD" });
            response.end("Method Not Allowed");
            return;
        }

        if (!isLoopbackHostHeader(request.headers.host, port)) {
            ElectronLog.warn(
                `Rejected desktop callback request with unexpected Host header "${
                    request.headers.host ?? "<missing>"
                }".`
            );
            response.writeHead(421, { "Content-Type": "text/plain; charset=utf-8" });
            response.end("Misdirected Request");
            return;
        }

        const origin = request.headers.origin;
        if (origin && origin !== "null") {
            ElectronLog.warn(`Rejected desktop callback request with Origin "${origin}".`);
            response.writeHead(403, { "Content-Type": "text/plain; charset=utf-8" });
            response.end("Forbidden");
            return;
        }

        const requestUrl = new URL(request.url || "/", "http://127.0.0.1");
        const segments = requestUrl.pathname.split("/").filter(Boolean);
        if (
            segments.length !== 3 ||
            (segments[0] !== "auth" && segments[0] !== "logout") ||
            segments[1] !== "callback"
        ) {
            response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
            response.end("Not found");
            return;
        }

        const kind = segments[0] === "auth" ? "auth" : "logout";
        const secret = segments[2];
        const state = requestUrl.searchParams.get("state");
        const flow = consumeDesktopCallbackFlow(secret, state);
        if (!flow || flow.kind !== kind) {
            ElectronLog.warn(`Rejected desktop callback with invalid state for ${kind} flow.`);
            response.writeHead(400, { "Content-Type": "text/plain; charset=utf-8" });
            response.end("Invalid or expired callback state");
            return;
        }

        if (kind === "logout") {
            const targetUrl = requestUrl.searchParams.get("url");
            response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
            response.end(createDesktopCallbackPage(t("auth.signedOut"), t("auth.closeWindow"), nativeLocale()));

            bringAppToFront();
            // Back to the world the user signed out from, else the Landing.
            (targetUrl && isAllowedNavigationUrl(targetUrl, getDesktopConfig())
                ? loadDesktopTarget(targetUrl)
                : loadLandingPage()
            ).catch((error) => ElectronLog.error("Could not leave the sign-out page.", error));
            maybeStopDesktopCallbackServer();
            return;
        }

        const callbackOrigin = requestUrl.searchParams.get("origin");
        const code = requestUrl.searchParams.get("code");
        // No sign-in ("Anonymous" on the login page): back to the world without a token.
        if (!code && requestUrl.searchParams.get("error")) {
            response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
            response.end(createDesktopCallbackPage(t("auth.backToApp"), t("auth.closeWindow"), nativeLocale()));

            bringAppToFront();
            (flow.returnUrl ? loadDesktopTarget(flow.returnUrl) : loadLandingPage())
                .catch((error) => ElectronLog.error("Could not leave the sign-in page.", error))
                .finally(maybeStopDesktopCallbackServer);
            return;
        }
        // The pusher of the sign-in page, which the trusted world sent the user to: never another server.
        if (callbackOrigin !== flow.origin || !code) {
            ElectronLog.warn(`Rejected desktop sign-in callback from "${callbackOrigin}", expected "${flow.origin}".`);
            response.writeHead(400, { "Content-Type": "text/plain; charset=utf-8" });
            response.end("Missing desktop auth callback parameters");
            maybeStopDesktopCallbackServer();
            return;
        }
        // Present only when Matrix is configured: the one-shot Synapse login token the front exchanges
        // for a Matrix access token (carried through the Synapse SSO round-trip by the pusher).
        const matrixLoginToken = requestUrl.searchParams.get("matrixLoginToken") || undefined;
        const matrixLocalPart = requestUrl.searchParams.get("matrixLocalPart") || undefined;

        response.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
        response.end(createDesktopCallbackPage(t("auth.signedIn"), t("auth.closeWindow"), nativeLocale()));

        bringAppToFront();
        void openDesktopAuthCallback({ origin: callbackOrigin, code, matrixLoginToken, matrixLocalPart }).finally(
            maybeStopDesktopCallbackServer
        );
    });
    desktopAuthCallbackServer = server;

    return new Promise((resolve, reject) => {
        server.on("error", (err) => {
            ElectronLog.error("Desktop callback server error.", err);
            if (desktopAuthCallbackServer === server) {
                desktopAuthCallbackServer = undefined;
                desktopCallbackServerOrigin = undefined;
            }
            reject(err);
        });
        server.listen(0, "127.0.0.1", () => {
            const address = server.address();
            if (!address || typeof address === "string") {
                reject(new Error("Desktop auth callback server did not expose a TCP address"));
                return;
            }

            desktopCallbackServerOrigin = `http://127.0.0.1:${address.port}`;
            ElectronLog.info(`Desktop callback server listening on ${desktopCallbackServerOrigin}`);
            resolve(desktopCallbackServerOrigin);
        });
    });
}

// Both read the settings on every event: white-label origins the portal confirms are added at runtime.
function configureSession() {
    configureSessionPermissions(session.defaultSession, getDesktopConfig);

    // Wayland lets no app list the screens: the world falls back to getDisplayMedia, and the
    // system portal asked here (one dialog) is the picker. Elsewhere the in-app picker is used, and
    // getDisplayMedia only serves to share its source with the computer sound (display-media-source).
    const systemPicker = usesSystemScreenSharePicker(process.platform, process.env);
    session.defaultSession.setDisplayMediaRequestHandler((request, callback) => {
        // null refuses the share: getDisplayMedia() rejects with an AbortError. An empty object made
        // Electron throw, which surfaced as an unhandled error dialog.
        const refuse = () => {
            try {
                callback(null);
            } catch (error) {
                ElectronLog.warn("Could not refuse the screen share request", error);
            }
        };
        const frame = request.frame;
        if (!frame || frame.parent !== null || !isAllowedNavigationUrl(frame.url, getDesktopConfig())) {
            ElectronLog.warn(`Rejected screen share request from disallowed frame "${frame?.url ?? ""}".`);
            refuse();
            return;
        }
        const sourceId = takeDisplayMediaSource(frame);
        if (sourceId) {
            // The system sound, the meeting's own voices included: Electron has no loopback without them.
            callback({
                video: { id: sourceId, name: "" },
                ...(request.audioRequested ? { audio: "loopback" as const } : {}),
            });
            return;
        }
        if (!systemPicker) {
            refuse();
            return;
        }
        desktopCapturer
            .getSources({ types: ["screen", "window"] })
            .then((sources) => (sources[0] ? callback({ video: sources[0] }) : refuse()))
            .catch((error) => {
                // Also what closing the system dialog without choosing gives.
                ElectronLog.info("Screen share dialog closed or failed", error);
                refuse();
            });
    });
}

/** A link that leaves its page: the browser sign-in, a world, or the system browser for anything else. */
function openLink(url: string) {
    let opening: Promise<void>;
    if (isDesktopBrowserFlowUrl(url, getDesktopConfig())) {
        opening = openDesktopBrowserFlow(url);
    } else if (opensInApp(url, getDesktopConfig())) {
        // A new tab, not loadDesktopTarget: that loads into the ACTIVE tab, so a link from a background
        // world would replace the world (and meeting) the user is looking at.
        opening = openWorldTab(url);
    } else {
        opening = openExternal(url);
    }
    opening.catch((error) =>
        ElectronLog.error(`Could not open the link "${stripSensitiveQueryParams(url) || url}".`, error)
    );
}

function configureNavigationSecurity(webContents: Electron.WebContents) {
    // Each new page has to say hello again (page-contract.ts): it may be another server, or an older one.
    webContents.on("did-start-navigation", (details) => {
        if (details.isMainFrame && !details.isSameDocument) {
            forgetPage(webContents);
        }
    });
    webContents.once("destroyed", () => forgetPage(webContents));

    const window = { webContents };
    window.webContents.setWindowOpenHandler(({ url, frameName }) => {
        // The mini window or the meeting bar: a child window main asked the world page to open.
        const childOptions = childWindowOptions(url, frameName);
        if (childOptions) {
            return { action: "allow", overrideBrowserWindowOptions: childOptions };
        }

        openLink(url);
        return { action: "deny" };
    });

    window.webContents.on("did-create-window", (childWindow, { frameName }) => {
        // The floating windows show play's components (the chat among them): their links go where the
        // world's would. Without this, Electron opened them in a new window of its own, Google included.
        childWindow.webContents.setWindowOpenHandler(({ url }) => {
            openLink(url);
            return { action: "deny" };
        });
        childWindow.webContents.on("will-navigate", (event, url) => {
            event.preventDefault();
            openLink(url);
        });
        adoptChildWindow(childWindow, frameName);
    });

    // A world tab may move within its own server, to another world, or to its sign-out page, which comes back to
    // it. Anything else goes where a link would.
    window.webContents.on("will-navigate", (event, url) => {
        if (url === BACK_TO_LANDING && isBrowserFlowPendingScreen(webContents)) {
            event.preventDefault();
            void loadLandingPage();
            return;
        }
        const config = getDesktopConfig();
        const staysInApp = opensInApp(url, config, webContents.getURL()) || isWorldSignOutUrl(url, config);
        if (isDesktopBrowserFlowUrl(url, config) || !staysInApp) {
            event.preventDefault();
            openLink(url);
        }
    });

    // A server's redirect may go to any page of a trusted server (a sign-in redirect is not a world).
    // Only the world's own: unlike will-navigate, this fires for iframes too, and an iframe redirected
    // elsewhere (the Profile menu's /profile-callback to the administration) stays in its iframe.
    window.webContents.on("will-redirect", (event, url) => {
        if (!event.isMainFrame) {
            return;
        }
        const config = getDesktopConfig();
        if (isDesktopBrowserFlowUrl(url, config) || shouldOpenExternally(url, config)) {
            event.preventDefault();
            openLink(url);
        }
    });

    window.webContents.on("did-navigate", (event, url, httpResponseCode) => {
        // An error page answered (a world that no longer exists, a server down): Chromium counts it as
        // loaded, so did-fail-load never fires. Back to the Landing, and forget it as the last room.
        if (httpResponseCode >= 400) {
            ElectronLog.warn(`HTTP ${httpResponseCode} for "${stripSensitiveQueryParams(url) || url}".`);
            forgetLastRoomUrl(url);
            if (isActiveWorldContents(webContents)) {
                void recoverToLandingWithError(t("landing.loadFailure"));
            }
            return;
        }
        rememberWorldUrl(url);
        // A full navigation replaces the document, so the presence this world pushed (in a meeting,
        // People list, mic/cam) describes a world that is gone. Nothing else clears it until the
        // main window closes, which used to leave the tray and the mini window showing the previous
        // world's state until the new renderer connected. Only the controlling tab drives them, so
        // another tab reloading must not wipe its state.
        if (isControllingWorldContents(webContents)) {
            resetPresence();
            stopMiniWindow();
        }
    });

    // WorkAdventure is a SPA — travelling between rooms/worlds inside a session updates the URL
    // via history.pushState, which fires did-navigate-in-page (NOT did-navigate). Without this
    // handler, only the initial cold-launch URL ever lands in Recent rooms.
    window.webContents.on("did-navigate-in-page", (event, url, isMainFrame) => {
        if (!isMainFrame) {
            return;
        }
        rememberWorldUrl(url);
    });

    window.webContents.on("did-fail-load", (event, errorCode, errorDescription, validatedURL, isMainFrame) => {
        // -3 is ERR_ABORTED, fired when the user (or our own code) starts a new navigation before
        // the previous one settles. Ignoring it prevents recover loops when we're already reloading.
        if (!isMainFrame || errorCode === -3) {
            return;
        }
        const safeUrl = stripSensitiveQueryParams(validatedURL) || validatedURL || "";
        ElectronLog.warn(`did-fail-load (${errorCode}: ${errorDescription}) for "${safeUrl}".`);
        // The recovery loads the Landing into the active tab: a background tab failing a reload must
        // not throw the user out of the world they are in.
        // ponytail: the background tab keeps Chromium's error page until it is opened again.
        if (isActiveWorldContents(webContents)) {
            void recoverToLandingWithError(t("landing.loadFailure"));
        }
    });

    window.webContents.on("did-finish-load", () => {
        // Only the active (on-screen) view drives the viewport refresh.
        if (webContents === getActiveWorldContents()) {
            refreshRendererViewport("did-finish-load");
        }
    });
}

/** `inBackground`: the app started with the computer, so the window stays hidden until the user opens it. */
export async function createWindow(initialUrl?: string, inBackground = false) {
    // do not re-create window if still existing
    if (mainWindow) {
        if (initialUrl) {
            await loadDesktopTarget(initialUrl);
        }
        showWindow();
        return;
    }

    backgroundStart = inBackground;
    configureSession();

    // Load the previous state with fallback to defaults
    const windowState = windowStateKeeper({
        defaultWidth: 1000,
        defaultHeight: 800,
        maximize: true,
    });
    const maximizeBeforeLoad = shouldMaximizeBeforeLoad(windowState);

    // The shell hosts the tab strip + the world views; it loads no app content itself, so it needs
    // no preload. Each world runs in its own WebContentsView (see tab-manager) with preload-app.
    mainWindow = new BrowserWindow({
        x: windowState.x,
        y: windowState.y,
        width: windowState.width,
        height: windowState.height,
        autoHideMenuBar: true,
        show: false,
        title: createDesktopWindowTitle(),
        backgroundColor: "#0a1422",
        // Window / taskbar icon (Windows + Linux; macOS uses the dock icon). Matters mainly in dev —
        // packaged builds get the icon from the executable via electron-builder.
        icon: path.join(__dirname, "..", "assets", "icons", "logo.png"),
    });
    // No setMenu(null): on Windows/Linux it would drop the application menu, and with it the World
    // menu's accelerators (new/close/switch tab). autoHideMenuBar keeps the bar out of sight.
    setShell(mainWindow);
    // The mini window (which hosts the meeting video) and the HUD windows belong
    // to the tab that drives media: the one in a meeting, or the active one when there is none (see
    // tab-manager). Switching to another tab during a meeting leaves them alone. When that tab
    // changes, tear them down: their relays are keyed to it, so leaving them open would misroute
    // SDP/state to the new one, which re-opens its meeting video itself if it's in a call. Wired once
    // for the app's lifetime (the closure only calls module singletons), so a window re-creation
    // doesn't stack duplicate teardowns.
    if (!tabListenersWired) {
        tabListenersWired = true;
        onControllingTabChange(() => {
            closeAllHudWindows();
            stopMiniWindow();
            // Presence is a single global describing the controlling tab, and only that renderer is
            // allowed to push it. Left alone it would still describe the tab we just left, so a
            // later minimize would re-arm the mini window for a meeting the new tab isn't in — and the
            // panel would come back showing the previous world's People list. Clear it, then ask the
            // new tab for its own state: it pushes only on change, so without the request it would
            // stay blank until something there happened to move.
            resetPresence();
            getControllingWorldContents()?.send("app:request-presence");
        });
        // The title bar names the map of the active tab, the name its tab shows; "WorkAdventure"
        // alone until the map has loaded. The window and the Dock show its world's icon, if it has one.
        onTabsChange(() => {
            const activeTab = getTabs().find((tab) => tab.id === getActiveTabId());
            mainWindow?.setTitle(createDesktopWindowTitle(activeTab?.appTitle));
            showWorldIcon(mainWindow, getActiveWorldIcon());
        });
    }
    // The tab strip is pinned to the top and reserves space; world views sit below it.
    createTabStrip(mainWindow);
    // Create the first world view (the initial tab). window.ts wires navigation security onto it;
    // it becomes the active view and everything below (load/PiP/presence) targets it.
    createWorldView((view) => configureNavigationSecurity(view.webContents));

    // Let us register listeners on the window, so we can update the state
    // automatically (the listeners will be removed when the window is closed)
    // and restore the maximized or full screen state
    const win = mainWindow;
    const restoreWindowState = () => {
        windowState.manage(win);
        if (maximizeBeforeLoad && !win.isMaximized() && !win.isFullScreen()) {
            win.maximize();
        }
    };
    if (backgroundStart) {
        // Maximizing or going full screen shows the window: a background start waits for the user to open it.
        win.once("show", restoreWindowState);
    } else {
        restoreWindowState();
    }

    mainWindow.on("closed", () => {
        cancelInitialRevealFallback();
        cancelReachWorldWatchdog();
        mainWindow = undefined;
        resetTabStrip();
        resetTabs();
        closeAllHudWindows();
        stopMiniWindow();
        // The renderer that fed presence is gone — drop to the disconnected baseline so the tray dot
        // stops showing a stale "online" and the world-only quick actions gray out.
        resetPresence();
    });

    mainWindow.on("resize", () => refreshRendererViewport("resize"));
    mainWindow.on("maximize", () => refreshRendererViewport("maximize"));
    mainWindow.on("unmaximize", () => refreshRendererViewport("unmaximize"));
    mainWindow.on("restore", () => refreshRendererViewport("restore"));
    mainWindow.on("enter-full-screen", () => refreshRendererViewport("enter-full-screen"));
    mainWindow.on("leave-full-screen", () => refreshRendererViewport("leave-full-screen"));
    // Any of these can change whether the main window shows, which the mini window controller decides
    // on (mini-window-visibility-policy). Losing the focus is handled app-wide in mini-window-controller
    // (browser-window-blur), so moving to the meeting bar or the mini window is not leaving WA.
    mainWindow.on("focus", onMainWindowFocus);
    mainWindow.on("show", endBackgroundStart);
    mainWindow.on("show", onMainWindowShown);
    mainWindow.on("hide", onMainWindowHidden);
    mainWindow.on("minimize", onMainWindowHidden);
    mainWindow.on("restore", onMainWindowShown);
    keepRunningOnClose(mainWindow);

    // The shell has no content of its own, so rely on loadDesktopTarget → showWindow to reveal it
    // once the first world view has something to paint (avoids a blank flash). The fallback timer
    // guarantees that reveal happens even if the load never settles. A background start reveals nothing.
    if (!backgroundStart) {
        armInitialRevealFallback();
    }

    await loadDesktopTarget(initialUrl);
}

/**
 * Load the native Landing HTML page (2 CTAs: Rejoindre / Créer). Called on first cold launch
 * when there's nothing to open yet, or from the native application/tray menu as an escape hatch
 * from a world whose web client does not expose desktop navigation. The Desktop navigation IPC
 * handlers then take over. `query.error` is rendered inline at the top of the form, to surface load
 * failures instead of silently reverting to the portal. `query.trust` is a world URL on a server the
 * app does not know: the page offers to add that server.
 */
export async function loadLandingPage(query?: { error: string } | { trust: string }): Promise<void> {
    const contents = getActiveWorldContents();
    if (!contents) {
        throw new Error("No active world view");
    }
    cancelReachWorldWatchdog();
    const landingUrl = landingPageUrl(query);
    try {
        await contents.loadURL(landingUrl);
    } catch (error) {
        // The Landing ships with the app: there is nothing else to show. Still reveal the window rather than
        // leave it hidden forever.
        ElectronLog.error(`Failed to load Landing page at ${landingUrl}`, error);
    }
    revealWindow();
}

/**
 * Bring the user back to the Landing with an inline error, instead of silently loading the portal
 * (which used to swallow bad URLs and disorient the user). The flag guards against `loadURL`
 * failures firing did-fail-load AND rejecting the `loadURL` promise in the same tick — without
 * the guard we'd load Landing twice back-to-back.
 */
async function recoverToLandingWithError(errorMessage: string): Promise<void> {
    if (landingRecoveryInProgress) {
        return;
    }
    landingRecoveryInProgress = true;
    try {
        await loadLandingPage({ error: errorMessage });
    } finally {
        landingRecoveryInProgress = false;
    }
}

export async function loadDesktopTarget(requestedUrl?: string): Promise<boolean> {
    const contents = getActiveWorldContents();
    if (!contents) {
        throw new Error("No active world view");
    }

    const target = requestedUrl || pendingDeepLinkUrl || settings.get("last_room_url");
    pendingDeepLinkUrl = undefined;
    // First cold launch (nothing pending, no persisted room) → the Landing. Once the user picks a world (or a
    // deep-link fires), last_room_url is set and this branch never fires again.
    if (!target) {
        await loadLandingPage();
        return true;
    }
    // A world on a server the app does not trust (a deep link, a server the user removed since, a last room on a
    // server an update stopped trusting): never open another world or the portal in its place. A WorkAdventure
    // server is offered to be added, anything else gets an error.
    if (!isAllowedNavigationUrl(target, getDesktopConfig())) {
        await loadLandingPage(
            (await isWorkAdventureServer(target)) ? { trust: target } : { error: t("landing.urlNotAllowed") }
        );
        return true;
    }
    try {
        const navigationStartedAt = Date.now();
        await contents.loadURL(target);
        armReachWorldWatchdog(target, contents.id, navigationStartedAt);
        revealWindow();
        return true;
    } catch (error) {
        ElectronLog.warn(`Failed to load desktop target "${target}".`, error);
        await recoverToLandingWithError(t("landing.loadFailure"));
        return false;
    }
}

/**
 * Switch to the tab that already shows the world of `url`, if any (true), and take it to that room
 * when it shows another one. The requesting tab is closed when it held no world: a Landing opened
 * only to pick that world.
 */
export async function switchToOpenWorld(url: string, requester?: Electron.WebContents): Promise<boolean> {
    const existing = findTabShowingWorld(url);
    if (!existing || existing.view.webContents === requester) {
        return false;
    }
    const requestingTab = requester ? getTabByContents(requester) : undefined;
    // The world key, not the URL: it carries no token.
    ElectronLog.info(`Switching to the tab that already shows ${worldKeyOf(url) ?? ""}.`);
    activateTab(existing.id);
    if (requestingTab && worldKeyOf(requestingTab.url) === undefined) {
        closeTab(requestingTab.id);
    }
    showWindow();
    if (!isSameRoomUrl(existing.url, url)) {
        await loadDesktopTarget(url);
    }
    return true;
}

/**
 * Open a world (Landing when no url), from the tab strip's "+" button, the tray/menu recent + pinned
 * entries, deep links and window.open. A world already open in a tab is switched to rather than opened
 * twice. Otherwise it gets a new tab, so it never replaces the tab the user is in — unless the tab bar
 * is hidden: a tab the user cannot see is a world they cannot reach, so the world they leave is closed.
 */
export async function openWorldTab(url?: string): Promise<void> {
    if (!mainWindow) {
        await createWindow(url);
        return;
    }
    if (url && (await switchToOpenWorld(url))) {
        return;
    }
    if (settings.get("tab_bar_enabled") === false) {
        if (url) {
            await loadDesktopTarget(url);
        } else {
            await loadLandingPage();
        }
        showWindow();
        return;
    }
    const tab = createWorldView((view) => configureNavigationSecurity(view.webContents));
    activateTab(tab.id);
    if (url) {
        await loadDesktopTarget(url);
    } else {
        await loadLandingPage();
    }
    showWindow();
}

function requestDesktopAuthExchange(origin: string, code: string): Promise<{ token: string; targetUrl: string }> {
    return new Promise((resolve, reject) => {
        const exchangeUrl = new URL("/desktop-auth/exchange", origin).toString();
        const body = JSON.stringify({ code });
        const request = net.request({
            method: "POST",
            url: exchangeUrl,
        });
        let responseBody = "";

        request.setHeader("Content-Type", "application/json");
        request.setHeader("Accept", "application/json");
        request.on("response", (response) => {
            response.on("data", (chunk) => {
                responseBody += chunk.toString();
            });
            response.on("end", () => {
                if (response.statusCode === undefined || response.statusCode < 200 || response.statusCode >= 300) {
                    reject(new Error(`Desktop auth exchange failed with status ${response.statusCode ?? "unknown"}`));
                    return;
                }

                try {
                    const payload = JSON.parse(responseBody) as Partial<{ token: string; targetUrl: string }>;
                    if (typeof payload.token !== "string" || typeof payload.targetUrl !== "string") {
                        reject(new Error("Desktop auth exchange returned an invalid payload"));
                        return;
                    }

                    resolve({
                        token: payload.token,
                        targetUrl: payload.targetUrl,
                    });
                } catch (error) {
                    reject(error instanceof Error ? error : new Error("Desktop auth exchange failed"));
                }
            });
            response.on("error", reject);
        });
        request.on("error", reject);
        request.write(body);
        request.end();
    });
}

async function openDesktopAuthCallback(callback: DesktopAuthCallback) {
    if (!mainWindow) {
        await createWindow();
    }

    try {
        const payload = await requestDesktopAuthExchange(callback.origin, callback.code);
        await loadDesktopTarget(
            createRoomUrlWithAuthToken(
                payload.targetUrl,
                payload.token,
                callback.matrixLoginToken,
                callback.matrixLocalPart
            )
        );
    } catch (error) {
        ElectronLog.warn("Failed to exchange desktop auth callback.", error);
        await recoverToLandingWithError(t("landing.signInFailed"));
    }
}

export async function openDeepLinkTarget(target?: string) {
    if (!target) {
        await createWindow();
        return;
    }

    if (!mainWindow) {
        pendingDeepLinkUrl = target;
        await createWindow(target);
        return;
    }

    // A deep-link into a world opens in a new tab (running instance), so it never disrupts a
    // meeting the user already has open in the active tab.
    await openWorldTab(target);
}
