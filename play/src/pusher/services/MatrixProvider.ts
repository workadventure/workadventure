import type { AxiosInstance, InternalAxiosRequestConfig } from "axios";
import axios from "axios";
import pLimit from "p-limit";
import type { ICreateRoomOpts } from "matrix-js-sdk";
import { EventType, Visibility } from "matrix-js-sdk";
import { slugify } from "@workadventure/shared-utils/src/Jitsi/slugify";
import {
    MATRIX_ADMIN_ACCESS_TOKEN,
    MATRIX_ADMIN_PASSWORD,
    MATRIX_ADMIN_USER,
    MATRIX_API_URI,
    MATRIX_DOMAIN,
    REDIS_HOST,
} from "../enums/EnvironmentVariable";
import type { RedisClient } from "./RedisClient";
import { SharedMatrixAreas } from "./SharedMatrixAreas";
import { SERVER_CHAT_ID, UnconfirmedInvitationError, updateAreaRoom } from "./MatrixAreaRooms";
import { getRedisClient } from "./RedisClient";

const ACCESS_TOKEN_REDIS_KEY = `matrix-admin-access-token:${MATRIX_DOMAIN}:${MATRIX_ADMIN_USER}`;
const ACCESS_TOKEN_LOCK_REDIS_KEY = `matrix-admin-access-token-lock:${MATRIX_DOMAIN}:${MATRIX_ADMIN_USER}`;
const ACCESS_TOKEN_LOCK_TTL_SECONDS = 30;
const ACCESS_TOKEN_LOCK_WAIT_MS = 500;
const ACCESS_TOKEN_LOCK_TIMEOUT_MS = ACCESS_TOKEN_LOCK_TTL_SECONDS * 1000 + 5_000;
const ADMIN_RATE_LIMIT_OVERRIDE_RETRY_COUNT = 10;
const ADMIN_RATE_LIMIT_OVERRIDE_RETRY_MS = 1_000;

const limit = pLimit(10);

type MatrixErrorResponse = {
    errcode?: string;
    retry_after_ms?: number;
};

type MatrixRequestConfig = InternalAxiosRequestConfig & {
    _matrixTokenRetried?: boolean;
};

/** Synapse did not apply the request. A lost or failed answer proves nothing. */
function isRefusal(status: number | undefined): boolean {
    return status !== undefined && status < 500 && status !== 408;
}

type PowerLevels = { users?: Record<string, number>; users_default?: number };

/**
 * One room as a URL path segment. An ID is `!` and an opaque part, which has no server name since room version 12.
 * URL delimiters are refused even though they could be encoded: a proxy may decode them.
 */
function roomSegment(roomID: string): string {
    if (!/^![^/\\?#%\p{Cc}]+$/u.test(roomID) || Buffer.byteLength(roomID) > 255) {
        throw new Error("Invalid Matrix room ID");
    }
    return encodeURIComponent(roomID).replaceAll("%3A", ":");
}

function roomPath(roomID: string): string {
    return `_matrix/client/r0/rooms/${roomSegment(roomID)}`;
}

class MatrixProvider {
    readonly sharedAreas =
        REDIS_HOST !== undefined && MATRIX_DOMAIN && MATRIX_API_URI
            ? new SharedMatrixAreas(MATRIX_DOMAIN, this)
            : undefined;
    private accessToken: string | undefined;
    private accessTokenPromise: Promise<string> | undefined;
    private roomAreaFolderName = slugify("current visited room");
    private roomAreaFolderID: string | undefined;
    private roomAreaFolderIDPromise: Promise<string> | undefined;
    private adminRateLimitOverridden = false;
    private adminRateLimitOverridePromise: Promise<void> | undefined;

    constructor() {
        this.ensureAdminRateLimitOverridden().catch((error) => {
            console.error("Failed to override admin account ratelimit:", error);
        });
    }

    private async getAxios(): Promise<AxiosInstance> {
        const accessToken = await this.getAccessToken();
        const axiosInstance = axios.create({
            baseURL: MATRIX_API_URI,
            headers: {
                Authorization: `Bearer ${accessToken}`,
            },
        });

        axiosInstance.interceptors.response.use(
            (response) => response,
            async (error: unknown) => {
                const requestConfig = axios.isAxiosError(error)
                    ? (error.config as MatrixRequestConfig | undefined)
                    : undefined;
                if (!requestConfig || requestConfig.headers === undefined || !this.isInvalidAccessTokenError(error)) {
                    throw error;
                }

                if (requestConfig._matrixTokenRetried === true) {
                    throw error;
                }

                if (MATRIX_ADMIN_ACCESS_TOKEN) {
                    // A configured token cannot be renewed by logging in again: someone has to issue a new one.
                    console.error(
                        "The Matrix admin access token (MATRIX_ADMIN_ACCESS_TOKEN) was rejected: it was revoked or is invalid. Issue a new one and redeploy.",
                    );
                    throw error;
                }

                requestConfig._matrixTokenRetried = true;

                const refreshedAccessToken = await this.refreshAccessToken(accessToken);
                requestConfig.headers.Authorization = `Bearer ${refreshedAccessToken}`;

                return axiosInstance.request(requestConfig);
            },
        );

        return axiosInstance;
    }

    getMatrixIdFromEmail(email: string): string {
        return "@" + this.getBareMatrixIdFromEmail(email) + ":" + MATRIX_DOMAIN;
    }

    getBareMatrixIdFromEmail(email: string): string {
        return email.replace("@", "_");
    }

    private async getAccessToken(): Promise<string> {
        if (this.accessToken) {
            return this.accessToken;
        }

        if (this.accessTokenPromise) {
            return this.accessTokenPromise;
        }

        const accessTokenPromise = this.loadAccessToken();
        this.accessTokenPromise = accessTokenPromise;

        try {
            const accessToken = await accessTokenPromise;
            this.accessToken = accessToken;
            return accessToken;
        } finally {
            if (this.accessTokenPromise === accessTokenPromise) {
                this.accessTokenPromise = undefined;
            }
        }
    }

    private async loadAccessToken(): Promise<string> {
        if (MATRIX_ADMIN_ACCESS_TOKEN) {
            return MATRIX_ADMIN_ACCESS_TOKEN;
        }

        const redisClient = await getRedisClient();
        if (redisClient) {
            const cachedAccessToken = await redisClient.get(ACCESS_TOKEN_REDIS_KEY);
            if (cachedAccessToken) {
                return cachedAccessToken;
            }

            return this.loginAndCacheAccessToken(redisClient);
        }

        return this.loginToMatrix();
    }

    private async refreshAccessToken(invalidAccessToken: string): Promise<string> {
        await this.invalidateAccessToken(invalidAccessToken);
        return this.getAccessToken();
    }

    private async invalidateAccessToken(invalidAccessToken: string): Promise<void> {
        if (this.accessToken === invalidAccessToken) {
            this.accessToken = undefined;
        }

        const redisClient = await getRedisClient();
        if (!redisClient) {
            return;
        }

        const cachedAccessToken = await redisClient.get(ACCESS_TOKEN_REDIS_KEY);
        if (cachedAccessToken === invalidAccessToken) {
            await redisClient.del(ACCESS_TOKEN_REDIS_KEY);
        }
    }

    private async loginAndCacheAccessToken(redisClient: RedisClient): Promise<string> {
        const lockValue = `${process.pid}-${Date.now()}-${Math.random()}`;
        const deadline = Date.now() + ACCESS_TOKEN_LOCK_TIMEOUT_MS;

        /* eslint-disable no-await-in-loop */
        while (Date.now() < deadline) {
            const cachedAccessToken = await redisClient.get(ACCESS_TOKEN_REDIS_KEY);
            if (cachedAccessToken) {
                return cachedAccessToken;
            }

            const lockWasAcquired = await redisClient.set(ACCESS_TOKEN_LOCK_REDIS_KEY, lockValue, {
                NX: true,
                EX: ACCESS_TOKEN_LOCK_TTL_SECONDS,
            });

            if (lockWasAcquired) {
                try {
                    const cachedAccessTokenAfterLock = await redisClient.get(ACCESS_TOKEN_REDIS_KEY);
                    if (cachedAccessTokenAfterLock) {
                        return cachedAccessTokenAfterLock;
                    }

                    const accessToken = await this.loginToMatrix();
                    await redisClient.set(ACCESS_TOKEN_REDIS_KEY, accessToken);
                    return accessToken;
                } finally {
                    await this.releaseLoginLock(redisClient, lockValue);
                }
            }

            await this.wait(ACCESS_TOKEN_LOCK_WAIT_MS);
        }
        /* eslint-enable no-await-in-loop */

        throw new Error("Timed out while waiting for the Matrix admin access token lock");
    }

    private async releaseLoginLock(redisClient: RedisClient, lockValue: string): Promise<void> {
        const currentLockValue = await redisClient.get(ACCESS_TOKEN_LOCK_REDIS_KEY);
        if (currentLockValue === lockValue) {
            await redisClient.del(ACCESS_TOKEN_LOCK_REDIS_KEY);
        }
    }

    private async loginToMatrix(): Promise<string> {
        const response = await axios.post(`${MATRIX_API_URI}_matrix/client/r0/login`, {
            type: "m.login.password",
            user: MATRIX_ADMIN_USER,
            password: MATRIX_ADMIN_PASSWORD,
        });

        if (response.status === 200 && response.data.errcode === undefined) {
            return response.data.access_token;
        }

        throw new Error("Failed with errcode " + response.data.errcode);
    }

    private isInvalidAccessTokenError(error: unknown): boolean {
        if (!axios.isAxiosError<MatrixErrorResponse>(error)) {
            return false;
        }

        const status = error.response?.status;
        const errcode = error.response?.data?.errcode;
        return status === 401 || errcode === "M_UNKNOWN_TOKEN";
    }

    private wait(delay: number): Promise<void> {
        return new Promise((resolve) => {
            setTimeout(resolve, delay);
        });
    }

    async createRoomForArea(): Promise<string> {
        await this.ensureAdminRateLimitOverridden();
        const roomAreaFolderID = MATRIX_DOMAIN ? await this.getRoomAreaFolderID() : undefined;
        const options: ICreateRoomOpts = {
            visibility: Visibility.Private,
            initial_state: [
                {
                    type: EventType.RoomHistoryVisibility,
                    content: { history_visibility: "joined" },
                },
            ],
            power_level_content_override: {
                invite: 100,
                ban: 50,
                kick: 50,
            },
        };

        if (roomAreaFolderID && MATRIX_DOMAIN) {
            options.initial_state?.push({
                type: EventType.SpaceParent,
                state_key: roomAreaFolderID,
                content: {
                    via: [MATRIX_DOMAIN],
                },
            });
        }

        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.post(`_matrix/client/r0/createRoom`, options);
        if (response.status === 200) {
            return await this.AddRoomToFolder(response.data.room_id);
        } else {
            throw new Error("Failed to add room in folder with status " + response.status);
        }
    }

    async kickUserFromRoom(userID: string, roomID: string): Promise<void> {
        await this.ensureAdminRateLimitOverridden();
        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.post(`${roomPath(roomID)}/kick`, {
            reason: "kick",
            user_id: userID,
        });
        if (response.status === 200) {
            return;
        } else {
            throw new Error("Failed with status " + response.status);
        }
    }

    private async readLevels(client: AxiosInstance, path: string): Promise<PowerLevels> {
        const { data } = await client.get<PowerLevels>(path);
        if (
            !data ||
            typeof data !== "object" ||
            Array.isArray(data) ||
            (data.users != null && (typeof data.users !== "object" || Array.isArray(data.users)))
        ) {
            throw new Error("Invalid Matrix power levels");
        }
        return data;
    }

    async preparePromotion(userID: string, roomID: string) {
        await this.ensureAdminRateLimitOverridden();
        const path = `${roomPath(roomID)}/state/m.room.power_levels`;
        const client = await this.getAxios();
        const data = await this.readLevels(client, path);
        const previous = data.users?.[userID] ?? null;
        if ((previous ?? data.users_default ?? 0) >= 50) return undefined;
        return {
            previous,
            apply: async () => {
                try {
                    await client.put(path, { ...data, users: { ...data.users, [userID]: 50 } });
                } catch (error) {
                    if (!axios.isAxiosError(error)) throw error;
                    if (isRefusal(error.response?.status)) throw error;
                    console.warn("Matrix promotion outcome unknown, retaining the previous power level");
                }
            },
        };
    }

    async promoteUserToModerator(userID: string, roomID: string): Promise<(() => Promise<void>) | undefined> {
        const promotion = await this.preparePromotion(userID, roomID);
        if (!promotion) return undefined;
        await promotion.apply();
        return () => this.restorePower(userID, roomID, promotion.previous);
    }

    async restorePower(userID: string, roomID: string, previous: number | null, check?: () => Promise<void>) {
        await this.ensureAdminRateLimitOverridden();
        const path = `${roomPath(roomID)}/state/m.room.power_levels`;
        const client = await this.getAxios();
        const levels = await this.readLevels(client, path);
        if (levels.users?.[userID] !== 50) return;
        const users = { ...levels.users };
        if (previous === null) {
            delete users[userID];
        } else {
            users[userID] = previous;
        }
        await check?.();
        await client.put(path, { ...levels, users });
    }

    async membershipState(userID: string, roomID: string) {
        const client = await this.getAxios();
        const path = `${roomPath(roomID)}/state/m.room.member/${encodeURIComponent(userID)}`;
        try {
            const member = await client.get<{ membership: string }>(path);
            return member.data.membership;
        } catch (error) {
            // Without a membership event the user was never in the room.
            if (axios.isAxiosError(error) && error.response?.status === 404) return "leave";
            throw error;
        }
    }

    async inviteUserToRoom(userID: string, roomID: string): Promise<void> {
        await this.ensureAdminRateLimitOverridden();
        const axiosInstance = await this.getAxios();
        const room = roomPath(roomID);
        const response = await axiosInstance
            .post(
                `${room}/invite`,
                { user_id: userID },
                { validateStatus: (status) => status === 200 || status === 403 },
            )
            .catch((error: unknown) => {
                if (axios.isAxiosError(error) && isRefusal(error.response?.status)) throw error;
                throw new UnconfirmedInvitationError("Matrix room invitation unconfirmed", { cause: error });
            });
        if (response.status === 403) {
            // Another tab may already have joined. A refusal alone does not establish membership.
            if ((await this.membershipState(userID, roomID)) !== "join") {
                throw new Error("Matrix room invitation refused");
            }
        }
    }

    async changeRoomName(roomID: string, name: string): Promise<void> {
        await this.ensureAdminRateLimitOverridden();
        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.put(`${roomPath(roomID)}/state/m.room.name`, {
            name,
        });
        if (response.status === 200) {
            return;
        } else {
            throw new Error("Failed with status " + response.status);
        }
    }

    private async ensureAdminRateLimitOverridden(): Promise<void> {
        if (this.adminRateLimitOverridden) {
            return;
        }

        if (!this.adminRateLimitOverridePromise) {
            this.adminRateLimitOverridePromise = this.overrideRateLimitForAdminAccountWithRetry()
                .then(() => {
                    this.adminRateLimitOverridden = true;
                })
                .catch((error) => {
                    this.adminRateLimitOverridePromise = undefined;
                    throw error;
                });
        }

        return this.adminRateLimitOverridePromise;
    }

    private async overrideRateLimitForAdminAccountWithRetry(): Promise<void> {
        /* eslint-disable no-await-in-loop */
        for (let attempt = 1; attempt <= ADMIN_RATE_LIMIT_OVERRIDE_RETRY_COUNT; attempt += 1) {
            try {
                await this.overrideRateLimitForAdminAccount();
                return;
            } catch (error) {
                if (
                    attempt === ADMIN_RATE_LIMIT_OVERRIDE_RETRY_COUNT ||
                    !this.isRetryableMatrixAdminSetupError(error)
                ) {
                    throw error;
                }

                await this.wait(this.getMatrixRetryDelay(error, attempt));
            }
        }
        /* eslint-enable no-await-in-loop */
    }

    private async overrideRateLimitForAdminAccount() {
        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.post(`_synapse/admin/v1/users/${SERVER_CHAT_ID}/override_ratelimit`, {
            message_per_second: 0,
            burst_count: 0,
        });
        if (response.status === 200) {
            return;
        } else {
            throw new Error("Failed with status " + response.status);
        }
    }

    private isRetryableMatrixAdminSetupError(error: unknown): boolean {
        if (!axios.isAxiosError<MatrixErrorResponse>(error)) {
            return false;
        }

        const status = error.response?.status;
        return status === undefined || status === 429 || status >= 500;
    }

    private getMatrixRetryDelay(error: unknown, attempt: number): number {
        if (!axios.isAxiosError<MatrixErrorResponse>(error)) {
            return attempt * ADMIN_RATE_LIMIT_OVERRIDE_RETRY_MS;
        }

        const retryAfterMs = error.response?.data?.retry_after_ms;
        if (typeof retryAfterMs === "number") {
            return retryAfterMs;
        }

        const retryAfterSeconds = Number(error.response?.headers?.["retry-after"]);
        if (!Number.isNaN(retryAfterSeconds)) {
            return retryAfterSeconds * 1_000;
        }

        return attempt * ADMIN_RATE_LIMIT_OVERRIDE_RETRY_MS;
    }

    private async createChatFolderAreaAndSetID(): Promise<string> {
        const existing = await this.getChatFolderAreaID();
        if (existing) return existing;

        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.post(
            `_matrix/client/r0/createRoom`,
            {
                visibility: "public",
                room_alias_name: this.roomAreaFolderName,
                name: this.roomAreaFolderName,
                creation_content: { type: "m.space" },
            },
            { validateStatus: (status) => status === 200 || status === 400 || status === 409 },
        );
        if (response.status === 200) {
            return response.data.room_id;
        }
        // Synapse can return 400 when another server just registered the alias.
        const winner = await this.getChatFolderAreaID();
        if (winner) return winner;
        throw new Error("Failed to create Matrix folder with status " + response.status);
    }

    private async getRoomAreaFolderID(): Promise<string> {
        if (this.roomAreaFolderID) {
            return this.roomAreaFolderID;
        }

        if (!this.roomAreaFolderIDPromise) {
            this.roomAreaFolderIDPromise = this.createChatFolderAreaAndSetID()
                .then((roomAreaFolderID) => {
                    this.roomAreaFolderID = roomAreaFolderID;
                    return roomAreaFolderID;
                })
                .catch((error) => {
                    this.roomAreaFolderIDPromise = undefined;
                    throw error;
                });
        }

        return this.roomAreaFolderIDPromise;
    }

    private async getChatFolderAreaID(): Promise<string | undefined> {
        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.get(
            `_matrix/client/r0/directory/room/%23${this.roomAreaFolderName}:${MATRIX_DOMAIN}`,
            { validateStatus: (status) => status === 200 || status === 404 },
        );
        if (response.status === 404) return undefined;
        const id = response.data?.room_id;
        if (typeof id !== "string" || !id) throw new Error("Missing Matrix folder ID");
        return id;
    }

    /** A stored room ID needs a current link from the server account in the area folder. */
    async requireAreaRoom(roomID: string): Promise<void> {
        const child = roomSegment(roomID);
        await this.ensureAdminRateLimitOverridden();
        const folder = this.roomAreaFolderID ?? (await this.getChatFolderAreaID());
        if (!folder) throw new Error("Missing Matrix area folder");
        this.roomAreaFolderID = folder;
        const client = await this.getAxios();
        const { data } = await client.get<{ sender?: string; content?: { via?: unknown } }>(
            `${roomPath(folder)}/state/m.space.child/${child}?format=event`,
        );
        const via = data?.content?.via;
        if (!MATRIX_DOMAIN || data?.sender !== SERVER_CHAT_ID || !Array.isArray(via) || !via.includes(MATRIX_DOMAIN)) {
            throw new Error("Missing Matrix area room registration");
        }
    }

    async AddRoomToFolder(roomID: string): Promise<string> {
        await this.ensureAdminRateLimitOverridden();

        if (!MATRIX_DOMAIN) {
            return roomID;
        }

        const roomAreaFolderID = await this.getRoomAreaFolderID();
        const roomLinkContent = {
            via: [MATRIX_DOMAIN],
        };

        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.put(
            `${roomPath(roomAreaFolderID)}/state/m.space.child/${roomSegment(roomID)}`,
            roomLinkContent,
        );
        if (response.status === 200) {
            return roomID;
        } else {
            throw new Error(`Failed to add room : ${roomID} to room area folder `);
        }
    }

    async deleteRoom(roomID: string): Promise<void> {
        const remove = async () => {
            await this.kickAllUsersFromRoom(roomID);
            await this.kickUserFromRoom(SERVER_CHAT_ID, roomID);
        };
        if (this.sharedAreas) return this.sharedAreas.deleteRoom(roomID, remove);
        await updateAreaRoom(roomID, async (members) => {
            await remove();
            members.clear();
        });
    }

    async kickAllUsersFromRoom(roomID: string): Promise<void> {
        await this.ensureAdminRateLimitOverridden();
        const axiosInstance = await this.getAxios();
        const response = await axiosInstance.get(`${roomPath(roomID)}/members`);

        if (response.status !== 200) {
            throw new Error(`Failed to fetch members for room: ${roomID}`);
        }

        const active = new Set(["join", "invite", "knock"]);
        const members: { state_key: string; content: { membership: string } }[] = response.data.chunk;
        const removals = members
            .filter((member) => member.state_key !== SERVER_CHAT_ID && active.has(member.content.membership))
            .map((member) => limit(() => this.kickUserFromRoom(member.state_key, roomID)));
        const results = await Promise.allSettled(removals);
        const failure = results.find((result) => result.status === "rejected");
        if (failure) throw failure.reason;
    }
}

export const matrixProvider = new MatrixProvider();
