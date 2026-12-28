import { describe, expect, it, vi } from "vitest";
import { localAdmin } from "../../src/pusher/services/LocalAdmin";

vi.mock("../../src/pusher/enums/EnvironmentVariable", async () => ({
    ...(await import("./mocks/pusherEnvironmentVariableMock")),
    DEFAULT_CAMERA_PRIVACY_SETTINGS: undefined,
    DEFAULT_MICROPHONE_PRIVACY_SETTINGS: undefined,
    ONBOARDING_URL: undefined,
    ENABLE_MAP_EDITOR: true,
}));

describe("local map routing", () => {
    it("keeps a storage marker in an external map URL outside the local world", async () => {
        const room = "https://play.test/_/global/maps.test/~/outside.wam";
        expect(await localAdmin.fetchMapDetails(room)).toMatchObject({
            mapUrl: "https://maps.test/~/outside.wam",
            group: null,
            canEdit: false,
        });
        await expect(localAdmin.getUrlRoomsFromSameWorld(room)).rejects.toThrow("No admin backoffice set!");
    });

    it("allows an underscore directory inside a local storage path", async () => {
        expect(await localAdmin.fetchMapDetails("https://play.test/base/~/maps/_/a.wam")).toMatchObject({
            wamUrl: expect.stringMatching(/\/maps\/_\/a\.wam$/),
            group: "default",
        });
    });
});
