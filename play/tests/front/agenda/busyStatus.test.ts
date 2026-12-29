import { AvailabilityStatus } from "@workadventure/messages";
import { describe, expect, it } from "vitest";
import { nextStatus, type BusyMeeting, type BusyState } from "../../../src/front/external-modules/agenda/busyStatus";

const now = new Date("2030-01-01T10:15:00Z");
const meeting = (id: string, extra: Partial<BusyMeeting> = {}): BusyMeeting => ({
    id,
    start: new Date("2030-01-01T10:00:00Z"),
    end: new Date("2030-01-01T11:00:00Z"),
    busy: true,
    ...extra,
});
const fresh = (): BusyState => ({ setByAgenda: false, handled: new Set() });
const { ONLINE, BUSY, AWAY, DO_NOT_DISTURB } = AvailabilityStatus;

describe("nextStatus", () => {
    it("sets busy during a meeting and goes back online after it", () => {
        const state = fresh();
        expect(nextStatus(state, [meeting("a")], ONLINE, true, now)).toBe(BUSY);
        expect(nextStatus(state, [meeting("a")], BUSY, true, now)).toBeUndefined();
        expect(nextStatus(state, [], BUSY, true, now)).toBe(ONLINE);
    });

    it("sets busy while the tab is away", () => {
        expect(nextStatus(fresh(), [meeting("a")], AWAY, true, now)).toBe(BUSY);
    });

    it("does not insist once the person goes back online", () => {
        const state = fresh();
        nextStatus(state, [meeting("a")], ONLINE, true, now);
        expect(nextStatus(state, [meeting("a")], ONLINE, true, now)).toBeUndefined();
    });

    it("never replaces or ends a status the person chose", () => {
        const state = fresh();
        expect(nextStatus(state, [meeting("a")], DO_NOT_DISTURB, true, now)).toBeUndefined();
        expect(nextStatus(state, [], DO_NOT_DISTURB, true, now)).toBeUndefined();
        expect(nextStatus(fresh(), [], BUSY, true, now)).toBeUndefined();
    });

    it("leaves alone free time, meetings held in WorkAdventure and people who turned it off", () => {
        expect(nextStatus(fresh(), [meeting("a", { busy: false })], ONLINE, true, now)).toBeUndefined();
        expect(nextStatus(fresh(), [meeting("a", { isWorkAdventure: true })], ONLINE, true, now)).toBeUndefined();
        expect(nextStatus(fresh(), [meeting("a")], ONLINE, false, now)).toBeUndefined();
    });

    it("stays busy across back-to-back meetings", () => {
        const state = fresh();
        nextStatus(state, [meeting("a")], ONLINE, true, now);
        expect(nextStatus(state, [meeting("b")], BUSY, true, now)).toBeUndefined();
        expect(nextStatus(state, [], BUSY, true, now)).toBe(ONLINE);
    });
});
