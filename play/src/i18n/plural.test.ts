import { get } from "svelte/store";
import { describe, expect, it } from "vitest";
import type { Locales, TranslationFunctions } from "./i18n-types";
import { i18nObject } from "./i18n-util";
import { loadLocale } from "./i18n-util.sync";
import { LL, setLocale } from "./i18n-svelte";

// Intl.PluralRules gives "two" for 2 in Sorbian and Arabic, and "zero" for 0 in Arabic, but a {{singular|plural}}
// block has no form for them: they must fall back to the plural, as "few" and "many" do.
describe.each([
    ["runtime", (locale: Locales): TranslationFunctions => i18nObject(locale)],
    [
        "Svelte store",
        (locale: Locales): TranslationFunctions => {
            setLocale(locale);
            return get(LL);
        },
    ],
])("plural blocks (%s)", (_, translations) => {
    it.each([
        ["hsb-DE", 2, "2 čłonow"],
        ["dsb-DE", 2, "2 cłonkow"],
    ] as const)("renders the plural for the 'two' category in %s", (locale, count, expected) => {
        loadLocale(locale);
        expect(translations(locale).chat.roomMemberCount({ count })).toBe(expected);
    });

    it.each([
        [0, "0 أعضاء · 0 متصل"],
        [2, "2 أعضاء · 0 متصل"],
    ])("renders the plural for %i in ar-SA", (members, expected) => {
        loadLocale("ar-SA");
        expect(translations("ar-SA").chat.conversationSubtitle.roomMembers({ members, online: 0 })).toBe(expected);
    });
});
