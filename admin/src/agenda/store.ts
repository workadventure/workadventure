import { createCipheriv, createDecipheriv, createHash, randomBytes } from "node:crypto";
import { mkdir, readFile, rename, writeFile } from "node:fs/promises";
import { join } from "node:path";

export interface Connection {
    /** The Google account that was connected, which may differ from the WorkAdventure one. */
    account: string;
    refreshToken: string;
}

export interface ConnectionStore {
    get(email: string): Promise<Connection | undefined>;
    set(email: string, connection: Connection): Promise<void>;
    delete(email: string): Promise<void>;
}

/**
 * The connected calendars, in one file: a small team, one process. The refresh tokens give read access to people's
 * calendars, so they are encrypted with a key that is not stored beside them.
 */
export class FileConnectionStore implements ConnectionStore {
    private readonly file: string;
    private readonly directory: string;
    private readonly key: Buffer;
    private queue: Promise<unknown> = Promise.resolve();

    constructor(directory: string, key: string) {
        this.directory = directory;
        this.file = join(directory, "calendars.json");
        this.key = createHash("sha256").update(key).digest();
    }

    async get(email: string): Promise<Connection | undefined> {
        const stored = (await this.read())[email.toLowerCase()];
        return stored && { account: stored.account, refreshToken: this.decrypt(stored.refreshToken) };
    }

    set(email: string, connection: Connection): Promise<void> {
        return this.change((all) => {
            all[email.toLowerCase()] = {
                account: connection.account,
                refreshToken: this.encrypt(connection.refreshToken),
            };
        });
    }

    delete(email: string): Promise<void> {
        return this.change((all) => {
            delete all[email.toLowerCase()];
        });
    }

    /** One write at a time: two concurrent ones would each drop the other's change. */
    private change(apply: (all: Record<string, Connection>) => void): Promise<void> {
        const done = this.queue.then(async () => {
            const all = await this.read();
            apply(all);
            await mkdir(this.directory, { recursive: true });
            await writeFile(`${this.file}.tmp`, JSON.stringify(all), { mode: 0o600 });
            await rename(`${this.file}.tmp`, this.file);
        });
        this.queue = done.catch(() => undefined);
        return done;
    }

    private async read(): Promise<Record<string, Connection>> {
        try {
            return JSON.parse(await readFile(this.file, "utf8")) as Record<string, Connection>;
        } catch (error) {
            if ((error as NodeJS.ErrnoException).code === "ENOENT") {
                return {};
            }
            throw error;
        }
    }

    private encrypt(text: string): string {
        const iv = randomBytes(12);
        const cipher = createCipheriv("aes-256-gcm", this.key, iv);
        const data = Buffer.concat([cipher.update(text, "utf8"), cipher.final()]);
        return [iv, cipher.getAuthTag(), data].map((part) => part.toString("base64url")).join(".");
    }

    private decrypt(sealed: string): string {
        const [iv, tag, data] = sealed.split(".").map((part) => Buffer.from(part, "base64url"));
        const decipher = createDecipheriv("aes-256-gcm", this.key, iv);
        decipher.setAuthTag(tag);
        return Buffer.concat([decipher.update(data), decipher.final()]).toString("utf8");
    }
}
