import { randomUUID } from "node:crypto";
import pLimit from "p-limit";
import { finishDeparture, UnconfirmedInvitationError } from "./MatrixAreaRooms";
import type { matrixProvider } from "./MatrixProvider";
import type { Account, VisitRoom } from "./MatrixVisitStore";
import { MatrixVisitStore, needsRestore } from "./MatrixVisitStore";

type Matrix = Pick<
    typeof matrixProvider,
    "inviteUserToRoom" | "preparePromotion" | "restorePower" | "kickUserFromRoom" | "membershipState"
>;
const lifetime = 90_000;

function expire(account: Account, now: number) {
    for (const [id, tab] of Object.entries(account.tabs)) {
        if (tab.until <= now) delete account.tabs[id];
    }
}

export class SharedMatrixAreas {
    private readonly store: MatrixVisitStore;
    private timer?: NodeJS.Timeout;
    private sweeping?: Promise<void>;

    constructor(
        domain: string,
        private readonly matrix: Matrix,
    ) {
        this.store = new MatrixVisitStore(domain);
    }

    start() {
        if (this.timer) return;
        this.timer = setInterval(() => {
            if (this.sweeping) return;
            this.sweeping = this.sweep()
                .catch((error) => console.error("Matrix cleanup queue unavailable", error))
                .finally(() => {
                    this.sweeping = undefined;
                });
        }, 3000);
        this.timer.unref();
    }

    stop() {
        clearInterval(this.timer);
        this.timer = undefined;
    }

    async drain(timeout: number) {
        this.stop();
        if (!this.sweeping) return;
        let timer: NodeJS.Timeout | undefined;
        try {
            await Promise.race([
                this.sweeping,
                new Promise<void>((resolve) => {
                    timer = setTimeout(resolve, timeout);
                }),
            ]);
        } finally {
            clearTimeout(timer);
        }
    }

    async sweep() {
        const limit = pLimit(4);
        const rooms = await this.store.due();
        await Promise.all(
            rooms.map((room) =>
                limit(async () => {
                    await this.store
                        .update(room, async (state) => {
                            for (const [user, account] of state.accounts) {
                                expire(account, state.now);
                                // Power writes replace the whole room event and must be serialized.
                                // eslint-disable-next-line no-await-in-loop
                                await this.reconcile(room, user, account, state);
                            }
                            await state.save();
                        })
                        .catch((error) => console.error("Could not reconcile Matrix area", error));
                }),
            ),
        );
    }

    async deleteRoom(room: string, remove: () => Promise<void>) {
        await this.store.update(room, async (state) => {
            await remove();
            state.accounts.clear();
            await state.save();
        });
    }

    private async restore(room: string, user: string, account: Account, state: VisitRoom) {
        if (account.grant && needsRestore(account)) {
            await state.check();
            await this.matrix.restorePower(user, room, account.grant.previous, state.check);
            return { ...account, grant: null };
        }
        return account;
    }

    private async reconcile(room: string, user: string, account: Account, state: VisitRoom) {
        const current = await this.restore(room, user, account, state).catch((error) => {
            console.error("Matrix restoration pending", error);
            return account;
        });
        state.accounts.set(user, current);
        if (Object.keys(current.tabs).length || !current.joined) return;
        await state.check();
        if (await finishDeparture(this.matrix, room, user)) {
            state.accounts.set(user, { ...current, joined: false });
        }
    }

    async enter(room: string, user: string, admin: boolean, closed: () => boolean) {
        const id = randomUUID();
        await this.store.update(room, async (state) => {
            const previous: Account = state.accounts.get(user) ?? { tabs: {}, joined: false, grant: null };
            expire(previous, state.now);
            const account = await this.restore(room, user, previous, state);
            if (closed()) throw new Error("Chat session closed");
            if (!Object.keys(account.tabs).length) {
                // Without a tab this record is a departure: whoever finds it after a crash withdraws the invitation.
                const wasJoined = account.joined;
                account.joined = true;
                state.accounts.set(user, account);
                await state.save();
                try {
                    await this.matrix.inviteUserToRoom(user, room);
                } catch (error) {
                    if (!(error instanceof UnconfirmedInvitationError)) {
                        account.joined = wasJoined;
                        await state.save();
                    }
                    throw error;
                }
            }
            const moderator = admin && !closed();
            account.tabs[id] = { moderator, until: state.now + lifetime };
            state.accounts.set(user, account);
            await state.save();
            if (!moderator || account.grant) return;
            const promotion = await this.matrix.preparePromotion(user, room).catch((error) => {
                console.error("Could not prepare Matrix promotion", error);
                return undefined;
            });
            if (!promotion) return;
            account.grant = { previous: promotion.previous };
            await state.save();
            try {
                await promotion.apply();
            } catch (error) {
                console.error("Matrix promotion refused", error);
                account.grant = null;
                await state.save();
            }
        });

        const stop = this.heartbeat(room, user, id);
        return async () => {
            stop();
            await this.store
                .update(room, async (state) => {
                    const account = state.accounts.get(user);
                    if (!account?.tabs[id]) return;
                    delete account.tabs[id];
                    expire(account, state.now);
                    await state.save();
                    await this.reconcile(room, user, account, state);
                    await state.save();
                })
                .catch((error) => console.error("Deferring Matrix departure to visit expiry", error));
        };
    }

    private heartbeat(room: string, user: string, id: string) {
        let pending = false;
        const timer = setInterval(() => {
            if (pending) return;
            pending = true;
            this.store
                .update(room, async (state) => {
                    const tab = state.accounts.get(user)?.tabs[id];
                    if (!tab || tab.until <= state.now) {
                        clearInterval(timer);
                        return;
                    }
                    tab.until = state.now + lifetime;
                    await state.save();
                })
                .catch((error) => console.error("Could not renew Matrix visit", error))
                .finally(() => {
                    pending = false;
                });
        }, 20_000);
        timer.unref();
        return () => clearInterval(timer);
    }
}
