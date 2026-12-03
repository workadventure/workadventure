import type { IContent, MatrixClient, MatrixEvent } from "matrix-js-sdk";
import type { EncryptedFile, MediaEventContent } from "matrix-js-sdk/lib/@types/media";
import { readable } from "svelte/store";
import type { PictureStore } from "../../../Stores/PictureStore";
import { sanitizeInlineMimeType } from "../../../Utils/InlineMimeType";

type MediaErrorKind = "download" | "decrypt";

export type MatrixResolvedImageMedia = {
    sourceUrl: string | undefined;
    thumbnailUrl: string | undefined;
    isEncrypted: boolean;
    error: MediaErrorKind | undefined;
    cleanup: () => void;
};

export type MatrixResolvedAttachmentMedia = {
    sourceUrl: string | undefined;
    isEncrypted: boolean;
    error: MediaErrorKind | undefined;
    cleanup: () => void;
};

type BlobUrlRegistry = {
    createFromBuffer: (buffer: ArrayBuffer, mimeType: string | undefined) => string;
    cleanup: () => void;
};

class MediaDownloadError extends Error {}
class MediaDecryptError extends Error {}

function decodeBase64Unpadded(value: string): Uint8Array<ArrayBuffer> {
    const normalized = value.replace(/-/g, "+").replace(/_/g, "/");
    const padded = normalized + "=".repeat((4 - (normalized.length % 4)) % 4);
    const binary = atob(padded);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) {
        bytes[index] = binary.charCodeAt(index);
    }
    return bytes;
}

async function assertCipherHash(
    cipherText: Uint8Array<ArrayBuffer>,
    expectedSha256: string | undefined,
): Promise<void> {
    if (expectedSha256 === undefined) {
        return;
    }
    const digest = await crypto.subtle.digest("SHA-256", cipherText);
    const digestBytes = new Uint8Array(digest);
    const expectedBytes = decodeBase64Unpadded(expectedSha256);
    if (digestBytes.length !== expectedBytes.length) {
        throw new MediaDecryptError("ciphertext hash mismatch");
    }
    for (let index = 0; index < digestBytes.length; index += 1) {
        if (digestBytes[index] !== expectedBytes[index]) {
            throw new MediaDecryptError("ciphertext hash mismatch");
        }
    }
}

async function decryptEncryptedFile(
    cipherText: Uint8Array<ArrayBuffer>,
    encryptedFile: EncryptedFile,
): Promise<ArrayBuffer> {
    await assertCipherHash(cipherText, encryptedFile.hashes?.sha256);
    const keyData = decodeBase64Unpadded(encryptedFile.key.k);
    const iv = decodeBase64Unpadded(encryptedFile.iv);
    const cryptoKey = await crypto.subtle.importKey("raw", keyData, "AES-CTR", false, ["decrypt"]);
    return crypto.subtle.decrypt({ name: "AES-CTR", counter: iv, length: 64 }, cryptoKey, cipherText);
}

function createBlobUrlRegistry(): BlobUrlRegistry {
    const blobUrls = new Set<string>();

    const createFromBuffer = (buffer: ArrayBuffer, mimeType: string | undefined): string => {
        // The mime type comes from the event and is not trusted: a same-origin blob: URL typed
        // image/svg+xml or text/html would run scripts at our origin when opened as a document.
        const blob = new Blob([buffer], { type: sanitizeInlineMimeType(mimeType) });
        const blobUrl = URL.createObjectURL(blob);
        blobUrls.add(blobUrl);
        return blobUrl;
    };

    const cleanup = () => {
        blobUrls.forEach((blobUrl) => URL.revokeObjectURL(blobUrl));
        blobUrls.clear();
    };

    return { createFromBuffer, cleanup };
}

function isAbortError(error: unknown): boolean {
    return error instanceof DOMException && error.name === "AbortError";
}

function isEncryptedMediaContent(content: MediaEventContent): boolean {
    return content.file !== undefined;
}

function toMediaEventContent(content: IContent): MediaEventContent | undefined {
    if (typeof content !== "object" || content === null) {
        return undefined;
    }
    if (typeof content.body !== "string") {
        return undefined;
    }
    if (content.msgtype !== "m.image") {
        return undefined;
    }
    return content as MediaEventContent;
}

function toAttachmentMediaEventContent(content: IContent): MediaEventContent | undefined {
    if (typeof content !== "object" || content === null) {
        return undefined;
    }
    if (typeof content.body !== "string") {
        return undefined;
    }
    // m.image is in the list because an image whose filename and mimetype disagree is shown as a
    // plain file, and its encrypted media still has to be decrypted through this path.
    if (!["m.file", "m.audio", "m.video", "m.image"].includes(content.msgtype ?? "")) {
        return undefined;
    }
    return content as MediaEventContent;
}

function getThumbnailEncryptedFile(content: MediaEventContent): EncryptedFile | undefined {
    const info = content.info as
        | {
              thumbnail_file?: EncryptedFile;
          }
        | undefined;
    return info?.thumbnail_file;
}

// Authenticated media (MSC3916, spec v1.11): with `enable_authenticated_media`, Synapse serves media only on
// /_matrix/client/v1/media/*, behind an Authorization header. An <img src> or <a href> cannot send that header, so
// every media is fetched here and handed to the DOM as a blob: URL. A homeserver that does not advertise v1.11
// keeps the legacy unauthenticated URLs, unchanged.
// undefined: /versions could not be read, so whether the homeserver requires authentication is unknown.
const mediaAuthSupport = new WeakMap<MatrixClient, Promise<boolean | undefined>>();

/** Whether media must be fetched with the access token; false when the homeserver could not be asked. */
export async function isMediaAuthEnabled(client: MatrixClient): Promise<boolean> {
    return (await getMediaAuthSupport(client)) ?? false;
}

function getMediaAuthSupport(client: MatrixClient): Promise<boolean | undefined> {
    let support = mediaAuthSupport.get(client);
    if (support === undefined) {
        support = Promise.resolve()
            .then(() =>
                Promise.all([
                    client.isVersionSupported("v1.11"),
                    client.doesServerSupportUnstableFeature("org.matrix.msc3916.stable"),
                ]),
            )
            .then(
                ([stable, unstable]) => stable || unstable,
                () => {
                    // /versions failed (network): ask again next time.
                    mediaAuthSupport.delete(client);
                    return undefined;
                },
            );
        mediaAuthSupport.set(client, support);
    }
    return support;
}

type MediaSize = { width: number; height: number; method?: "crop" | "scale" };

function getHttpUrl(
    client: MatrixClient,
    mxcUrl: string | undefined,
    useAuthentication: boolean,
    size?: MediaSize,
): string | undefined {
    if (mxcUrl === undefined) {
        return undefined;
    }
    return (
        client.mxcUrlToHttp(mxcUrl, size?.width, size?.height, size?.method, undefined, undefined, useAuthentication) ??
        undefined
    );
}

async function fetchMedia(
    url: string,
    signal: AbortSignal | undefined,
    accessToken: string | null | undefined,
): Promise<Response> {
    const response = await fetch(url, {
        signal,
        headers: accessToken ? { Authorization: `Bearer ${accessToken}` } : undefined,
    });
    if (!response.ok) {
        throw new MediaDownloadError("media download failed");
    }
    return response;
}

async function resolvePlainBlobUrl(
    client: MatrixClient,
    mxcUrl: string | undefined,
    mimeType: string | undefined,
    blobRegistry: BlobUrlRegistry,
    signal: AbortSignal,
): Promise<string | undefined> {
    const url = getHttpUrl(client, mxcUrl, true);
    if (url === undefined) {
        return undefined;
    }
    const response = await fetchMedia(url, signal, client.getAccessToken());
    return blobRegistry.createFromBuffer(await response.arrayBuffer(), mimeType);
}

// Avatars and reaction images: small, shown many times, so one blob per URL for the whole session.
const sharedMediaUrls = new WeakMap<MatrixClient, Map<string, Promise<string | undefined>>>();

/**
 * URL to put in an <img src> for an mxc: URI: the legacy media URL, or a blob: URL when the homeserver requires
 * authenticated media. Resolves to undefined when the media cannot be loaded.
 */
export async function resolveMediaUrl(
    client: MatrixClient,
    mxcUrl: string | null | undefined,
    size?: MediaSize,
): Promise<string | undefined> {
    if (!mxcUrl) {
        return undefined;
    }
    const useAuthentication = await getMediaAuthSupport(client);
    if (useAuthentication === undefined) {
        // Neither URL is known to work. Undefined is not cached by the avatar stores: the next load asks again.
        return undefined;
    }
    if (!useAuthentication) {
        return getHttpUrl(client, mxcUrl, false, size);
    }
    const url = getHttpUrl(client, mxcUrl, true, size);
    if (url === undefined) {
        return undefined;
    }
    let cache = sharedMediaUrls.get(client);
    if (cache === undefined) {
        cache = new Map();
        sharedMediaUrls.set(client, cache);
    }
    let blobUrl = cache.get(url);
    if (blobUrl === undefined) {
        blobUrl = fetchMedia(url, undefined, client.getAccessToken()).then(
            async (response) =>
                URL.createObjectURL(
                    new Blob([await response.arrayBuffer()], {
                        type: sanitizeInlineMimeType(response.headers.get("content-type") ?? undefined),
                    }),
                ),
            () => {
                cache.delete(url);
                return undefined;
            },
        );
        cache.set(url, blobUrl);
    }
    return blobUrl;
}

/** Store flavour of resolveMediaUrl, for the avatar stores: undefined until the media is loaded. */
/**
 * The bytes of an mxc: media, for code that reads them (hashing, re-upload). Never go through
 * resolveMediaUrl for that: its blob: URLs are for <img> only, the page CSP (connect-src) blocks fetch() on them.
 */
export async function fetchMediaBlob(client: MatrixClient, mxcUrl: string): Promise<Blob | undefined> {
    const useAuthentication = await getMediaAuthSupport(client);
    if (useAuthentication === undefined) {
        return undefined;
    }
    const url = getHttpUrl(client, mxcUrl, useAuthentication);
    if (url === undefined) {
        return undefined;
    }
    try {
        const response = await fetchMedia(url, undefined, useAuthentication ? client.getAccessToken() : undefined);
        return await response.blob();
    } catch {
        return undefined;
    }
}

export function mediaPictureStore(
    client: MatrixClient,
    mxcUrl: string | null | undefined,
    size?: MediaSize,
): PictureStore {
    return readable<string | undefined>(undefined, (set) => {
        let active = true;
        resolveMediaUrl(client, mxcUrl, size)
            .then((url) => {
                if (active) set(url);
            })
            .catch(() => undefined);
        return () => {
            active = false;
        };
    });
}

/** Revokes the shared blob: URLs of a client that is stopped. */
export function clearMediaCache(client: MatrixClient): void {
    const cache = sharedMediaUrls.get(client);
    sharedMediaUrls.delete(client);
    mediaAuthSupport.delete(client);
    cache?.forEach((blobUrl) => {
        blobUrl.then((url) => url?.startsWith("blob:") && URL.revokeObjectURL(url)).catch(() => undefined);
    });
}

async function resolveEncryptedBlobUrl(
    client: MatrixClient,
    encryptedFile: EncryptedFile,
    mimeType: string | undefined,
    blobRegistry: BlobUrlRegistry,
    signal: AbortSignal,
): Promise<string> {
    const useAuthentication = await isMediaAuthEnabled(client);
    const downloadUrl = getHttpUrl(client, encryptedFile.url, useAuthentication);
    if (downloadUrl === undefined) {
        throw new MediaDownloadError("missing encrypted media URL");
    }
    const response = await fetchMedia(downloadUrl, signal, useAuthentication ? client.getAccessToken() : undefined);
    const encryptedBuffer = await response.arrayBuffer();
    let decryptedBuffer: ArrayBuffer;
    try {
        decryptedBuffer = await decryptEncryptedFile(new Uint8Array(encryptedBuffer), encryptedFile);
    } catch {
        throw new MediaDecryptError("media decrypt failed");
    }
    return blobRegistry.createFromBuffer(decryptedBuffer, mimeType);
}

export async function resolveImageMediaFromEvent(
    event: MatrixEvent,
    client: MatrixClient,
    signal: AbortSignal,
): Promise<MatrixResolvedImageMedia> {
    const rawContent = event.getOriginalContent();
    const content = toMediaEventContent(rawContent);
    const blobRegistry = createBlobUrlRegistry();
    if (content === undefined) {
        return {
            sourceUrl: undefined,
            thumbnailUrl: undefined,
            isEncrypted: false,
            error: "download",
            cleanup: blobRegistry.cleanup,
        };
    }

    if (!isEncryptedMediaContent(content)) {
        const info = content.info as
            | {
                  thumbnail_url?: string;
                  thumbnail_info?: { mimetype?: string };
              }
            | undefined;
        if (!(await isMediaAuthEnabled(client))) {
            return {
                isEncrypted: false,
                sourceUrl: getHttpUrl(client, content.url, false),
                thumbnailUrl: getHttpUrl(client, info?.thumbnail_url, false),
                error: undefined,
                cleanup: blobRegistry.cleanup,
            };
        }
        try {
            const sourceUrl = await resolvePlainBlobUrl(
                client,
                content.url,
                content.info?.mimetype,
                blobRegistry,
                signal,
            );
            // A missing thumbnail is not a missing image: the message falls back to the source.
            const thumbnailUrl = await resolvePlainBlobUrl(
                client,
                info?.thumbnail_url,
                info?.thumbnail_info?.mimetype,
                blobRegistry,
                signal,
            ).catch((error: unknown) => {
                if (isAbortError(error)) {
                    throw error;
                }
                return undefined;
            });
            return { isEncrypted: false, sourceUrl, thumbnailUrl, error: undefined, cleanup: blobRegistry.cleanup };
        } catch (error) {
            blobRegistry.cleanup();
            if (isAbortError(error)) {
                throw error;
            }
            return {
                isEncrypted: false,
                sourceUrl: undefined,
                thumbnailUrl: undefined,
                error: "download",
                cleanup: blobRegistry.cleanup,
            };
        }
    }

    try {
        const encryptedSourceFile = content.file;
        if (encryptedSourceFile === undefined) {
            return {
                sourceUrl: undefined,
                thumbnailUrl: undefined,
                isEncrypted: true,
                error: "download",
                cleanup: blobRegistry.cleanup,
            };
        }
        const sourceUrl = await resolveEncryptedBlobUrl(
            client,
            encryptedSourceFile,
            content.info?.mimetype,
            blobRegistry,
            signal,
        );
        const thumbnailFile = getThumbnailEncryptedFile(content);
        if (thumbnailFile === undefined) {
            return {
                sourceUrl,
                thumbnailUrl: undefined,
                isEncrypted: true,
                error: undefined,
                cleanup: blobRegistry.cleanup,
            };
        }

        const thumbnailUrl = await resolveEncryptedBlobUrl(
            client,
            thumbnailFile,
            (
                content.info as
                    | {
                          thumbnail_info?: { mimetype?: string };
                      }
                    | undefined
            )?.thumbnail_info?.mimetype,
            blobRegistry,
            signal,
        );
        return { sourceUrl, thumbnailUrl, isEncrypted: true, error: undefined, cleanup: blobRegistry.cleanup };
    } catch (error) {
        if (isAbortError(error)) {
            blobRegistry.cleanup();
            throw error;
        }
        return {
            sourceUrl: undefined,
            thumbnailUrl: undefined,
            isEncrypted: true,
            error: error instanceof MediaDownloadError ? "download" : "decrypt",
            cleanup: blobRegistry.cleanup,
        };
    }
}

export async function resolveAttachmentMediaFromEvent(
    event: MatrixEvent,
    client: MatrixClient,
    signal: AbortSignal,
): Promise<MatrixResolvedAttachmentMedia> {
    const rawContent = event.getOriginalContent();
    const content = toAttachmentMediaEventContent(rawContent);
    const blobRegistry = createBlobUrlRegistry();
    if (content === undefined) {
        return {
            sourceUrl: undefined,
            isEncrypted: false,
            error: "download",
            cleanup: blobRegistry.cleanup,
        };
    }

    if (!isEncryptedMediaContent(content)) {
        if (!(await isMediaAuthEnabled(client))) {
            return {
                isEncrypted: false,
                sourceUrl: getHttpUrl(client, content.url, false),
                error: undefined,
                cleanup: blobRegistry.cleanup,
            };
        }
        try {
            const sourceUrl = await resolvePlainBlobUrl(
                client,
                content.url,
                content.info?.mimetype,
                blobRegistry,
                signal,
            );
            return { isEncrypted: false, sourceUrl, error: undefined, cleanup: blobRegistry.cleanup };
        } catch (error) {
            blobRegistry.cleanup();
            if (isAbortError(error)) {
                throw error;
            }
            return { isEncrypted: false, sourceUrl: undefined, error: "download", cleanup: blobRegistry.cleanup };
        }
    }

    try {
        const encryptedSourceFile = content.file;
        if (encryptedSourceFile === undefined) {
            return {
                sourceUrl: undefined,
                isEncrypted: true,
                error: "download",
                cleanup: blobRegistry.cleanup,
            };
        }
        const sourceUrl = await resolveEncryptedBlobUrl(
            client,
            encryptedSourceFile,
            content.info?.mimetype,
            blobRegistry,
            signal,
        );
        return { sourceUrl, isEncrypted: true, error: undefined, cleanup: blobRegistry.cleanup };
    } catch (error) {
        if (isAbortError(error)) {
            blobRegistry.cleanup();
            throw error;
        }
        return {
            sourceUrl: undefined,
            isEncrypted: true,
            error: error instanceof MediaDownloadError ? "download" : "decrypt",
            cleanup: blobRegistry.cleanup,
        };
    }
}
