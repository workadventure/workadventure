import { spawn } from "child_process";
import { app, dialog } from "electron";
import ElectronLog from "electron-log";
import type { DesktopWindowMode, DesktopWindowModeState } from "@workadventure/desktop-api";
import settings from "./settings";
import { t } from "./i18n";
import { openSettingsWindow } from "./settings-window";
import {
    X11_RESTART_ARG,
    restartArgs,
    restartCommand,
    runningWindowMode,
    startupWindowModeAction,
    windowModeApplies,
    windowModeState,
} from "./window-mode-policy";

/** Linux under Wayland: the window mode setting (window-mode-policy), its restart and its startup check. */

export const windowModeAvailable = windowModeApplies(process.platform, process.env);

/** Native Wayland: no window can stay on top of other apps' windows. */
export const runsNativeWayland = windowModeAvailable && runningWindowMode(process.argv) === "wayland";

export function getWindowModeState(): DesktopWindowModeState {
    return windowModeState({
        saved: settings.get("window_mode") ?? "x11",
        argv: process.argv,
        env: process.env,
        packaged: app.isPackaged,
    });
}

export function setWindowMode(mode: DesktopWindowMode): DesktopWindowModeState {
    settings.set("window_mode", mode);
    return getWindowModeState();
}

function relaunch(inX11: boolean): void {
    // An AppImage runs from a mount that goes away with this process: restart the AppImage itself.
    const exe = process.env.APPIMAGE || process.execPath;
    const { command, args } = restartCommand(process.pid, exe, restartArgs(process.argv, inX11));
    spawn(command, args, { detached: true, stdio: "ignore" })
        .on("error", (error) => ElectronLog.error("Could not restart the app.", error))
        .unref();
}

/** Restarts the app, which then starts in the saved mode. */
export function restartToApplyWindowMode(): void {
    relaunch(false);
    app.quit();
}

/**
 * Right after the settings load, before anything else starts. Resolves with true when the app is
 * restarting in X11 mode, in which case startup must stop here.
 */
export async function applyWindowModeAtStartup(): Promise<boolean> {
    if (!windowModeAvailable) {
        return false;
    }
    const x11StartPending = settings.get("x11_start_pending") === true;
    const action = startupWindowModeAction({
        applies: true,
        state: getWindowModeState(),
        argv: process.argv,
        x11StartPending,
    });
    if (action === "restart-in-x11") {
        settings.set("x11_start_pending", true);
        await settings.flush();
        ElectronLog.info("Restarting in compatibility mode (X11).");
        relaunch(true);
        app.exit(0);
        return true;
    }
    if (x11StartPending) {
        settings.set("x11_start_pending", false);
    }
    // ponytail: a second launch racing the X11 restart reads its pending flag and falls back to
    // Wayland; a start timestamp instead of a flag would tell them apart.
    if (action === "x11-failed") {
        ElectronLog.warn("The last start in compatibility mode (X11) failed: staying in Wayland mode.");
        settings.set("window_mode", "wayland");
        void dialog
            .showMessageBox({
                type: "warning",
                message: t("windowMode.x11Failed"),
                buttons: [t("windowMode.openSettings"), t("windowMode.later")],
                defaultId: 0,
                cancelId: 1,
            })
            .then(({ response }) => {
                if (response === 0) openSettingsWindow();
            });
    } else if (process.argv.includes(X11_RESTART_ARG)) {
        ElectronLog.info("Running in compatibility mode (X11).");
    }
    return false;
}
