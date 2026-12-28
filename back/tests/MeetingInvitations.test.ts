import { describe, expect, it, vi } from "vitest";
import { MeetingInvitations } from "../src/Model/MeetingInvitations";

describe("meeting invitations", () => {
    const alice = { id: 1, uuid: "alice", tags: [] };
    const bob = { id: 2 };
    const sibling = { id: 3 };
    const tabs = new Set([bob, sibling]);
    const senders = new Set([alice]);
    const response = { requestSenderUserUuid: alice.uuid, accept: true };

    it("consumes a shared invitation once and ignores an earlier one from the same sender", () => {
        const invites = new MeetingInvitations();
        const first = invites.create(alice, "bob", tabs);
        const next = invites.create(alice, "bob", tabs);
        expect(next).toBeDefined();
        expect(first).not.toBe(next);
        expect(invites.respond(bob, senders, { ...response, invitationId: first })).toBeUndefined();
        const bothTabs = new Set([{ ...alice, id: 4 }, alice]);
        expect(invites.respond(bob, bothTabs, { ...response, invitationId: next })).toEqual({
            id: next,
            senderId: alice.id,
        });
        expect(invites.dismiss(sibling, next!)).toBe(true);
        expect(invites.respond(sibling, senders, { ...response, invitationId: next })).toBeUndefined();
    });

    it("closes only current invitations from the departing tab and forgets departed recipients", () => {
        const invites = new MeetingInvitations();
        const first = invites.create(alice, "bob", tabs);
        const other = { ...alice, id: 4 };
        const next = invites.create(other, "bob", new Set([bob]));
        expect(invites.leave(alice)).toEqual(new Map([[sibling.id, first]]));
        expect(invites.respond(bob, new Set([other]), response)?.id).toBe(next);
        invites.create(other, "bob", tabs);
        invites.leave(bob);
        invites.leave(sibling);
        expect(invites.leave(other).size).toBe(0);
    });

    it("keeps the quota across tabs and clears it only for a valid acceptance", () => {
        const invites = new MeetingInvitations();
        for (let i = 0; i < 3; i++) expect(invites.create(alice, "bob", tabs)).toBeDefined();
        const other = { ...alice, id: 4 };
        expect(invites.respond(bob, new Set([other]), response)).toBeUndefined();
        expect(invites.create(other, "bob", tabs)).toBeUndefined();
        expect(invites.respond(bob, senders, response)).toBeDefined();
        expect(invites.create(other, "bob", tabs)).toBeDefined();
    });

    it("reclaims idle senders without resetting recent limits", () => {
        const invites = new MeetingInvitations();
        const windowMs = 10 * 60 * 1000;
        const clock = vi.spyOn(Date, "now").mockReturnValue(0);
        try {
            for (let i = 0; i < 100; i++) invites.create({ ...alice, uuid: String(i) }, "bob", tabs);
            clock.mockReturnValue(1);
            for (let i = 0; i < 3; i++) expect(invites.create(alice, "bob", tabs)).toBeDefined();
            clock.mockReturnValue(windowMs);
            invites.create({ ...alice, uuid: "carol" }, "bob", tabs);
            expect(invites["sent"].size).toBe(2);
            expect(invites.create(alice, "bob", tabs)).toBeUndefined();
            clock.mockReturnValue(windowMs + 1);
            expect(invites.create(alice, "bob", tabs)).toBeDefined();
            clock.mockReturnValue(2 * windowMs + 1);
            invites.create({ ...alice, uuid: "dave" }, "bob", tabs);
            expect(invites["sent"].size).toBe(1);
        } finally {
            clock.mockRestore();
        }
    });

    it("allows fifty requests in total and exempts admins", () => {
        const invites = new MeetingInvitations();
        for (let i = 0; i < 50; i++) expect(invites.create(alice, String(i), tabs)).toBeDefined();
        expect(invites.create(alice, "bob", tabs)).toBeUndefined();
        expect(invites.create({ ...alice, tags: ["admin"] }, "bob", tabs)).toBeDefined();
    });
});
