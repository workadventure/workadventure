// @vitest-environment jsdom
import { describe, expect, it, beforeEach } from "vitest";
import { get } from "svelte/store";
import type { CalendarEventInterface, CalendarSourceInterface } from "@workadventure/shared-utils";
import {
    allCalendarEventsStore,
    calendarEventsStore,
    calendarSelectionStore,
    calendarSourcesStore,
    setCalendarChoice,
    shownCalendarsStore,
} from "../../../src/front/Stores/CalendarStore";

const me: CalendarSourceInterface = { id: "me", name: "Me", primary: true, selectedByDefault: true };
const team: CalendarSourceInterface = { id: "team", name: "Team", primary: false, selectedByDefault: true };
const boss: CalendarSourceInterface = { id: "boss", name: "Boss", primary: false, selectedByDefault: false };

function meeting(id: string, calendarIds?: string[]): CalendarEventInterface {
    return {
        id,
        title: id,
        description: "",
        start: new Date("2026-12-07T10:00:00Z"),
        end: new Date("2026-12-07T11:00:00Z"),
        calendarIds,
    };
}

describe("CalendarStore", () => {
    beforeEach(() => {
        localStorage.clear();
        calendarSelectionStore.set({});
        calendarSourcesStore.set(new Map([me, team, boss].map((source) => [source.id, source])));
        allCalendarEventsStore.set(
            new Map(
                [
                    meeting("mine", ["me"]),
                    meeting("retro", ["team"]),
                    meeting("interview", ["boss"]),
                    // The boss invited the user: the meeting is in both calendars.
                    meeting("invited", ["boss", "me"]),
                    meeting("single-calendar-module"),
                ].map((event) => [event.id, event]),
            ),
        );
    });

    it("hides the meetings of a colleague's calendar by default, keeping those the user is invited to", () => {
        expect([...get(calendarEventsStore).keys()].sort()).toEqual([
            "invited",
            "mine",
            "retro",
            "single-calendar-module",
        ]);
        expect(get(shownCalendarsStore).map((source) => source.id)).toEqual(["me", "team"]);
    });

    it("shows a colleague's calendar once ticked, and keeps the choice on the device", () => {
        setCalendarChoice(boss, true);

        expect(get(calendarEventsStore).has("interview")).toBe(true);
        expect(JSON.parse(localStorage.getItem("calendarSelection") ?? "{}")).toEqual({ boss: true });
    });

    it("forgets a choice equal to the default", () => {
        setCalendarChoice(team, false);
        expect(get(calendarEventsStore).has("retro")).toBe(false);

        setCalendarChoice(team, true);
        expect(get(calendarSelectionStore)).toEqual({});
    });

    it("always shows the main calendar", () => {
        calendarSelectionStore.set({ me: false });

        expect(get(calendarEventsStore).has("mine")).toBe(true);
    });

    it("keeps the meetings of a calendar the module did not publish", () => {
        calendarSourcesStore.set(new Map());

        expect(get(calendarEventsStore).size).toBe(5);
    });
});
