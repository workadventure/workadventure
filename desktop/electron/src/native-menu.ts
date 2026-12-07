import { app, dialog, Menu, type MenuItemConstructorOptions, type MessageBoxOptions } from "electron";
import ElectronLog from "electron-log";

import { createWindow, getWindow, openWorldTab } from "./window";
import { getPinnedWorlds, getRecentWorlds, onWorldHistoryChange } from "./world-history";
import { closeActiveTab, closeInactiveTabs, cycleTab, getActiveWorldContents, getTabs } from "./tab-manager";
import { setTabStripVisible } from "./tab-strip";
import settings from "./settings";
import { t } from "./i18n";
import { getTrustedServers, onTrustedServersChange, removeTrustedServerOrigin } from "./origin-verification";
import { openSettingsWindow, removeSettingsWindowMenu } from "./settings-window";

/**
 * Turn the tab bar on or off, from the menu or the settings window. Turning it off while several tabs
 * are open would strand the background tabs (no strip to switch/close them), so this confirms first
 * and closes all but the active one; cancelling keeps the bar. Resolves with whether the bar is on.
 */
export async function setTabBarEnabled(enabled: boolean, parent = getWindow()): Promise<boolean> {
    const openTabs = getTabs().length;
    if (!enabled && openTabs > 1) {
        const others = openTabs - 1;
        const options: MessageBoxOptions = {
            type: "question",
            buttons: [
                t("menu.cancel"),
                others > 1 ? t("menu.closeOtherTabs", { count: others }) : t("menu.closeOneOtherTab"),
            ],
            defaultId: 1,
            cancelId: 0,
            title: t("menu.hideTabBarTitle"),
            message: t("menu.hideTabBarTitle"),
            detail:
                others > 1
                    ? t("menu.hideTabBarDetail", { total: openTabs, count: others })
                    : t("menu.hideTabBarDetailOne", { total: openTabs }),
        };
        const { response } = parent
            ? await dialog.showMessageBox(parent, options)
            : await dialog.showMessageBox(options);
        if (response === 1) {
            closeInactiveTabs();
        } else {
            enabled = true;
        }
    }

    settings.set("tab_bar_enabled", enabled);
    setTabStripVisible(enabled);
    // The "Show tab bar" checkbox, wherever the change came from (Electron already ticked it on a click).
    createNativeApplicationMenu();
    return enabled;
}

let isListeningForHistoryChanges = false;

function openNativeWorld(url: string): void {
    void (async () => {
        if (!getWindow()) {
            await createWindow(url);
            return;
        }
        // Recent / pinned worlds open in a new tab so they never replace what the user is in.
        await openWorldTab(url);
    })().catch((error) => {
        ElectronLog.error(`Failed to open recent world "${url}".`, error);
    });
}

export function createRecentWorldMenuItems(): MenuItemConstructorOptions[] {
    const recentWorlds = getRecentWorlds();
    if (recentWorlds.length === 0) {
        return [{ label: t("menu.noRecentRooms"), enabled: false }];
    }

    return recentWorlds.map((world) => ({
        label: world.label,
        toolTip: world.url,
        click: () => openNativeWorld(world.url),
    }));
}

export function createPinnedWorldMenuItems(): MenuItemConstructorOptions[] {
    const pinnedWorlds = getPinnedWorlds();
    if (pinnedWorlds.length === 0) {
        return [{ label: t("menu.noPinnedRooms"), enabled: false }];
    }

    return pinnedWorlds.map((world) => ({
        label: world.label,
        toolTip: world.url,
        click: () => openNativeWorld(world.url),
    }));
}

/**
 * "New tab" (Cmd+T): a new tab only makes sense with the tab bar shown — a hidden tab is a world the
 * user cannot reach — so show the bar first, and tick its menu checkbox.
 */
function openNewTab(): void {
    if (settings.get("tab_bar_enabled") === false) {
        settings.set("tab_bar_enabled", true);
        setTabStripVisible(true);
        createNativeApplicationMenu();
    }
    void openWorldTab();
}

export function openNativeWorldSwitcher(): void {
    void (async () => {
        if (!getWindow()) {
            await createWindow();
            return;
        }
        // Open the Landing in a new tab rather than replacing the world the user is in.
        await openWorldTab();
    })().catch((error) => {
        ElectronLog.error("Failed to open the native world switcher.", error);
    });
}

async function confirmRemoveServer(origin: string): Promise<void> {
    const window = getWindow();
    const options: MessageBoxOptions = {
        type: "question",
        buttons: [t("menu.cancel"), t("menu.removeServerConfirm")],
        defaultId: 1,
        cancelId: 0,
        title: t("menu.removeServerTitle"),
        message: t("menu.removeServerTitle"),
        detail: t("menu.removeServerDetail", { origin }),
    };
    const { response } = window ? await dialog.showMessageBox(window, options) : await dialog.showMessageBox(options);
    if (response === 1) {
        removeTrustedServerOrigin(origin);
    }
}

/** Self-hosted servers the user added from the Landing: one "Remove …" entry each. */
function createAddedServerMenuItems(): MenuItemConstructorOptions[] {
    const servers = getTrustedServers();
    if (servers.length === 0) {
        return [{ label: t("menu.noAddedServers"), enabled: false }];
    }
    return servers.map((origin) => ({
        label: t("menu.removeServer", { origin }),
        click: () => {
            confirmRemoveServer(origin).catch((error) => ElectronLog.error("Failed to remove a server.", error));
        },
    }));
}

export function createNativeApplicationMenu(): void {
    const template: MenuItemConstructorOptions[] = [
        ...(process.platform === "darwin"
            ? [
                  {
                      label: app.name,
                      submenu: [
                          { role: "about" as const },
                          { type: "separator" as const },
                          { label: t("menu.settings"), accelerator: "CmdOrCtrl+,", click: openSettingsWindow },
                          { type: "separator" as const },
                          { role: "services" as const },
                          { type: "separator" as const },
                          { role: "hide" as const },
                          { role: "hideOthers" as const },
                          { role: "unhide" as const },
                          { type: "separator" as const },
                          { role: "quit" as const },
                      ],
                  },
              ]
            : []),
        {
            label: t("menu.file"),
            submenu: [
                {
                    label: t("menu.newTab"),
                    accelerator: "CmdOrCtrl+T",
                    click: openNewTab,
                },
                {
                    label: t("menu.closeTab"),
                    accelerator: "CmdOrCtrl+W",
                    click: closeActiveTab,
                },
                {
                    // Bypasses the HTTP cache so a redeployed world serves its new code without restarting the app.
                    label: t("menu.reload"),
                    accelerator: "CmdOrCtrl+R",
                    click: () => getActiveWorldContents()?.reloadIgnoringCache(),
                },
                {
                    label: t("menu.nextTab"),
                    accelerator: "CmdOrCtrl+Shift+]",
                    click: () => cycleTab(1),
                },
                {
                    label: t("menu.previousTab"),
                    accelerator: "CmdOrCtrl+Shift+[",
                    click: () => cycleTab(-1),
                },
                {
                    label: t("menu.showTabBar"),
                    type: "checkbox",
                    checked: settings.get("tab_bar_enabled") !== false,
                    click: (menuItem) => void setTabBarEnabled(menuItem.checked),
                },
                { type: "separator" },
                {
                    label: t("menu.openRoom"),
                    accelerator: "CmdOrCtrl+Shift+O",
                    click: openNativeWorldSwitcher,
                },
                {
                    label: t("menu.pinnedRooms"),
                    submenu: createPinnedWorldMenuItems(),
                },
                {
                    label: t("menu.recentRooms"),
                    submenu: createRecentWorldMenuItems(),
                },
                {
                    label: t("menu.addedServers"),
                    submenu: createAddedServerMenuItems(),
                },
                // macOS has it in the app menu. Here the bar hides until Alt, but the shortcut works: the way
                // in where the desktop shows no tray (GNOME without the AppIndicator extension).
                ...(process.platform === "darwin"
                    ? []
                    : ([
                          { type: "separator" },
                          { label: t("menu.settings"), accelerator: "CmdOrCtrl+,", click: openSettingsWindow },
                          { type: "separator" },
                          { role: "quit" },
                      ] as MenuItemConstructorOptions[])),
            ],
        },
        { role: "editMenu" },
        { role: "windowMenu" },
    ];

    Menu.setApplicationMenu(Menu.buildFromTemplate(template));
    // On Windows/Linux that sets it on every window: take it off the settings window again.
    removeSettingsWindowMenu();
    if (!isListeningForHistoryChanges) {
        isListeningForHistoryChanges = true;
        onWorldHistoryChange(createNativeApplicationMenu);
        onTrustedServersChange(createNativeApplicationMenu);
    }
}
