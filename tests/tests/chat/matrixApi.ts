import fs from "fs";
import { asError } from "catch-unknown";
import axios from "axios";
import { matrix_domain, matrix_server_url } from "../utils/urls";
import { dockerCompose } from "../utils/containers";

const LOGIN_ENDPOINT = `${matrix_server_url}/_matrix/client/v3/login`;

const USERS_ENDPOINT = `${matrix_server_url}/_synapse/admin/v2/users`;

const DEACTIVATE_USER_ENDPOINT = `${matrix_server_url}/_synapse/admin/v1/deactivate`;

const MATRIX_ADMIN_USER = `@admin:${matrix_domain}`;

/**
 * Set by the job that runs the chat tests with Matrix authentication delegated to MAS (docker-compose.mas.yaml).
 * There, MAS owns the accounts: Synapse has no password login and no admin API to log in as someone.
 */
const masAdminAccessToken = process.env.MATRIX_ADMIN_ACCESS_TOKEN || undefined;

function masCli(args: string): string {
    return dockerCompose(`exec -T mas mas-cli manage ${args} --config /mas/config.yaml 2>&1`).toString();
}

interface MatrixLoginBody {
    type: "m.login.password" | string;
    identifier: {
        type: "m.id.user";
        user: string;
    };
    password: string;
}

interface MatrixLoginResponse {
    user_id: string;
    access_token: string;
}

interface MatrixUsersResponse {
    users: { name: string }[];
    name: string;
}

interface MatrixPublicRoomsChunkRoom {
    name: string;
    room_id: string;
}

interface MatrixPublicRoomsResponse {
    chunk: MatrixPublicRoomsChunkRoom[];
}

const matrixLogin: MatrixLoginBody = {
    type: "m.login.password",
    identifier: {
        type: "m.id.user",
        user: "admin",
    },
    password: "MySecretPassword",
};

class MatrixApi {
    private adminLoginToken: string;

    /**
     * Matrix room IDs must be percent-encoded when used in URL paths (see Matrix Client-Server API).
     */
    private encodeRoomIdForPath(roomId: string): string {
        return encodeURIComponent(roomId);
    }

    private async ensureAdminAccessToken(): Promise<void> {
        if (!this.adminLoginToken) {
            // With MAS (docker-compose.mas.yaml), the admin has no password: the job passes the token mas-init issued.
            this.adminLoginToken =
                masAdminAccessToken ??
                (await axios.post<MatrixLoginResponse>(LOGIN_ENDPOINT, matrixLogin)).data.access_token;
        }
    }

    public async resetMatrixUsers() {
        try {
            await this.ensureAdminAccessToken();

            const users = await this.getUsers();
            await this.deactivateAndActivateUsers(users);
        } catch (error) {
            console.error(error);
            throw error;
        }

        // When users are deactivated and activated again, the ACCESS_TOKEN changes. The Access token is stored in .auth folder in the browser's local storage.
        // To avoid issues, we clear the ./.auth/*.json files.
        const authFolderPath = "./.auth";
        try {
            const files = await fs.promises.readdir(authFolderPath);
            for (const file of files) {
                if (file.endsWith(".json")) {
                    await fs.promises.unlink(`${authFolderPath}/${file}`);
                }
            }
        } catch (error) {
            // If the .auth folder does not exist, we do nothing
            if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
                console.error("Error while clearing .auth folder:", error);
                throw error;
            }
        }
    }

    private async getUsers() {
        try {
            // Synapse refuses to list guests when it delegates to MAS (which has none).
            const usersResponse = await axios.get<MatrixUsersResponse>(
                masAdminAccessToken ? `${USERS_ENDPOINT}?guests=false` : USERS_ENDPOINT,
                this.getAuthenticatedHeader(),
            );
            return usersResponse.data.users.filter((user) => user.name !== MATRIX_ADMIN_USER);
        } catch (error) {
            throw asError(error);
        }
    }

    /**
     * It's not allowed to remove users in matrix using synapse server.
     * The correct way to do so, is to deactivate the user (it will remove all
     * properties related to e2ee) and activate it after.
     *
     * Synapse makes a deactivated user leave its rooms in a background task, which reactivating the user does not stop.
     * Wait for it before reactivating: otherwise the next test can still see the rooms of the previous one, or lose its
     * own rooms when the task gets to its user.
     * @param users
     * @private
     */
    private async deactivateAndActivateUsers(users: { name: string }[]) {
        for (const user of users) {
            await axios.post(`${DEACTIVATE_USER_ENDPOINT}/${user.name}`, null, this.getAuthenticatedHeader());
        }

        const deadline = Date.now() + 60_000;
        for (const user of users) {
            let joinedRooms = await this.countJoinedRooms(user.name);
            while (joinedRooms > 0) {
                if (Date.now() > deadline) {
                    throw new Error(`${user.name} is still in ${joinedRooms} rooms 60 s after its deactivation`);
                }
                await new Promise((resolve) => {
                    setTimeout(resolve, 200);
                });
                joinedRooms = await this.countJoinedRooms(user.name);
            }
        }

        for (const user of users) {
            await axios.put(
                `${USERS_ENDPOINT}/${user.name}`,
                {
                    deactivated: false,
                },
                this.getAuthenticatedHeader(),
            );
        }
    }

    private async countJoinedRooms(userId: string): Promise<number> {
        const response = await axios.get<{ total: number }>(
            `${matrix_server_url}/_synapse/admin/v1/users/${encodeURIComponent(userId)}/joined_rooms`,
            this.getAuthenticatedHeader(),
        );
        return response.data.total;
    }

    /**
     * The Matrix user that a user of the OIDC mock signed in as. UserMatrix and User1 share an e-mail, which gives the
     * localpart: the first of them to sign in to Matrix gets @john.doe, the other one @john.doe1.
     */
    public async getUserIdOfOidcSubject(subject: string): Promise<string> {
        if (masAdminAccessToken) {
            // With MAS, the link between the OIDC subject and the account is MAS's, not Synapse's.
            const localpart = dockerCompose(
                `exec -T mas-postgres psql -U mas -d mas -tAc "SELECT u.username FROM upstream_oauth_links l JOIN users u ON u.user_id = l.user_id WHERE l.subject = '${subject.replace(/'/g, "''")}'"`,
            )
                .toString()
                .trim();
            if (!localpart) {
                throw new Error(`MAS has no account linked to the OIDC subject ${subject}`);
            }
            return `@${localpart}:${matrix_domain}`;
        }
        await this.ensureAdminAccessToken();
        const response = await axios.get<{ user_id: string }>(
            `${matrix_server_url}/_synapse/admin/v1/auth_providers/oidc-oidc-server-mock/users/${subject}`,
            this.getAuthenticatedHeader(),
        );
        return response.data.user_id;
    }

    private getAuthenticatedHeader() {
        return { headers: { Authorization: `Bearer ${this.adminLoginToken}` } };
    }

    public async acceptAllInvitations(alias: string) {
        try {
            await this.ensureAdminAccessToken();
            const publicRoomsResponse = await axios.get<MatrixPublicRoomsResponse>(
                `${matrix_server_url}/_matrix/client/r0/publicRooms`,
                this.getAuthenticatedHeader(),
            );

            const room = publicRoomsResponse.data.chunk.find((r) => r.name === alias);

            if (room) {
                await axios.post(
                    `${matrix_server_url}/_matrix/client/r0/join/${this.encodeRoomIdForPath(room.room_id)}`,
                    {},
                    this.getAuthenticatedHeader(),
                );
            }
        } catch (error) {
            throw asError(error);
        }
    }

    public async acceptRoomInvitations(roomId: string) {
        if (roomId) {
            try {
                await this.ensureAdminAccessToken();
                await axios.post(
                    `${matrix_server_url}/_matrix/client/r0/join/${this.encodeRoomIdForPath(roomId)}`,
                    {},
                    this.getAuthenticatedHeader(),
                );
            } catch (error) {
                throw asError(error);
            }
        }
    }

    public async getMemberPowerLevel(roomId: string): Promise<number> {
        try {
            await this.ensureAdminAccessToken();
            const powerLevelsResponse = await axios.get(
                `${matrix_server_url}/_matrix/client/r0/rooms/${this.encodeRoomIdForPath(roomId)}/state/m.room.power_levels/`,
                this.getAuthenticatedHeader(),
            );

            return powerLevelsResponse.data.users[MATRIX_ADMIN_USER] || 0;
        } catch (error) {
            throw asError(error);
        }
    }

    /**
     * Uses the Synapse admin API to obtain an access token for an arbitrary user. This is required to
     * read/write room state of private rooms, because the `@admin` user is not a member of them.
     * See https://element-hq.github.io/synapse/latest/admin_api/user_admin_api.html#login-as-a-user
     */
    public async loginAsUser(userId: string): Promise<string> {
        if (masAdminAccessToken) {
            const localpart = userId.slice(1, userId.indexOf(":"));
            const token = /mct_\w+/.exec(masCli(`issue-compatibility-token ${localpart}`))?.[0];
            if (!token) {
                throw new Error(`MAS issued no token for ${userId}`);
            }
            // An ordinary token of the user, whose messages and state events Synapse rate-limits: tests that send
            // several in a row got a 429 with MAS.
            await this.overrideRateLimitForUser(userId);
            return token;
        }
        try {
            await this.ensureAdminAccessToken();
            const response = await axios.post<MatrixLoginResponse>(
                `${matrix_server_url}/_synapse/admin/v1/users/${this.encodeRoomIdForPath(userId)}/login`,
                {},
                this.getAuthenticatedHeader(),
            );
            return response.data.access_token;
        } catch (error) {
            throw asError(error);
        }
    }

    /**
     * Reads a single room state event (e.g. "m.room.join_rules", "m.room.history_visibility",
     * "m.room.name") using the provided user access token.
     */
    public async getRoomStateEvent<T = Record<string, unknown>>(
        userToken: string,
        roomId: string,
        eventType: string,
    ): Promise<T> {
        try {
            const response = await axios.get<T>(
                `${matrix_server_url}/_matrix/client/r0/rooms/${this.encodeRoomIdForPath(roomId)}/state/${eventType}/`,
                { headers: { Authorization: `Bearer ${userToken}` } },
            );
            return response.data;
        } catch (error) {
            throw asError(error);
        }
    }

    /**
     * Writes a single room state event using the provided user access token. Tests use this to force a
     * room into a state the creation UI cannot produce (e.g. a "public" join rule).
     */
    public async setRoomStateEvent(
        userToken: string,
        roomId: string,
        eventType: string,
        content: Record<string, unknown>,
    ): Promise<void> {
        try {
            await axios.put(
                `${matrix_server_url}/_matrix/client/r0/rooms/${this.encodeRoomIdForPath(roomId)}/state/${eventType}/`,
                content,
                { headers: { Authorization: `Bearer ${userToken}` } },
            );
        } catch (error) {
            throw asError(error);
        }
    }

    /**
     * Returns an access token for the creator of a room (its sole non-admin member for a freshly
     * created private room), using the Synapse admin API. This avoids hard-coding the Matrix id of the
     * OIDC test user. The members endpoint reads current room state, so it is available immediately
     * after the room is created (unlike the stats-backed admin room-list endpoint).
     */
    public async getRoomCreatorToken(roomId: string): Promise<string> {
        try {
            await this.ensureAdminAccessToken();
            const response = await axios.get<{ members: string[] }>(
                `${matrix_server_url}/_synapse/admin/v1/rooms/${this.encodeRoomIdForPath(roomId)}/members`,
                this.getAuthenticatedHeader(),
            );
            const creator =
                response.data.members.find((member) => member !== MATRIX_ADMIN_USER) ?? response.data.members[0];
            if (!creator) {
                throw new Error(`Room ${roomId} has no members`);
            }
            return await this.loginAsUser(creator);
        } catch (error) {
            throw asError(error);
        }
    }

    /**
     * Creates a Matrix user outside WorkAdventure (someone on Element, say) and returns its access token.
     */
    public async createUser(localpart: string, displayname: string): Promise<{ userId: string; token: string }> {
        try {
            await this.ensureAdminAccessToken();
            const userId = `@${localpart}:${matrix_domain}`;
            if (masAdminAccessToken) {
                masCli(`register-user --yes --display-name ${JSON.stringify(displayname)} ${localpart}`);
                return { userId, token: await this.loginAsUser(userId) };
            }
            await axios.put(
                `${USERS_ENDPOINT}/${encodeURIComponent(userId)}`,
                { displayname },
                this.getAuthenticatedHeader(),
            );
            return { userId, token: await this.loginAsUser(userId) };
        } catch (error) {
            throw asError(error);
        }
    }

    /**
     * Makes a local user join a public room right away, with no invitation to accept.
     */
    public async joinRoomAs(userId: string, roomId: string): Promise<void> {
        try {
            await this.ensureAdminAccessToken();
            await axios.post(
                `${matrix_server_url}/_synapse/admin/v1/join/${this.encodeRoomIdForPath(roomId)}`,
                { user_id: userId },
                this.getAuthenticatedHeader(),
            );
        } catch (error) {
            throw asError(error);
        }
    }

    public async overrideRateLimitForUser(userId: string) {
        try {
            await this.ensureAdminAccessToken();
            const response = await axios.post(
                `${matrix_server_url}/_synapse/admin/v1/users/${userId}/override_ratelimit`,
                {
                    message_per_second: 0,
                    burst_count: 0,
                },
                {
                    headers: {
                        Authorization: `Bearer ${this.adminLoginToken}`,
                    },
                },
            );
            if (response.status === 200) {
                return;
            } else {
                throw new Error("Failed with status " + response.status);
            }
        } catch (error) {
            throw asError(error);
        }
    }
}

export default new MatrixApi();
