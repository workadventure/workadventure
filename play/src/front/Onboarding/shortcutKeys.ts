import { get } from "svelte/store";
import { LL } from "../../i18n/i18n-svelte";
import type { ShortcutAction } from "../Stores/ShortcutsStore";
import { bindingKeys, shortcutsStore } from "../Stores/ShortcutsStore";
import { touchScreenManager } from "../Touch/TouchScreenManager";

/**
 * The keys of a shortcut the user can change, for the text of a tip: `<kbd>` elements joined by " + ". Undefined on a
 * touch screen, or when the user removed the shortcut.
 */
export function shortcutKeys(action: ShortcutAction): string | undefined {
    const binding = get(shortcutsStore)[action];
    if (!binding || touchScreenManager.primaryTouchDevice) {
        return undefined;
    }
    // A key can be a character that Markdown or HTML reads as its own.
    const escape = (key: string) => key.replace(/[^\p{L}\p{N}]/gu, (character) => `&#${character.codePointAt(0)};`);
    return bindingKeys(binding, get(LL).menu.shortcuts.keyNames.shift())
        .map((key) => `<kbd>${escape(key)}</kbd>`)
        .join(" + ");
}
