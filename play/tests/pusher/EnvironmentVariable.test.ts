import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ValidatedEnvironmentVariables } from "../../src/pusher/enums/EnvironmentVariableValidator";

describe("OIDC redirect URLs", () => {
    beforeEach(() => {
        vi.resetModules();
    });

    afterEach(() => {
        vi.doUnmock("../../src/pusher/enums/EnvironmentVariableValidator");
    });

    it.each([
        ["https://example.com", "https://example.com"],
        ["https://example.com/", "https://example.com"],
        ["https://example.com/pusher", "https://example.com/pusher"],
        ["https://example.com/pusher/", "https://example.com/pusher"],
        ["/pusher", "/pusher"],
        ["/pusher/", "/pusher"],
        ["", ""],
        [undefined, ""],
    ])("should build callback URLs when PUSHER_URL is %s", async (pusherUrl, expectedBaseUrl) => {
        vi.doMock("../../src/pusher/enums/EnvironmentVariableValidator", () => ({
            ValidatedEnvironmentVariables: {
                safeParse: () => ({
                    success: true,
                    data: { PUSHER_URL: pusherUrl },
                }),
            },
        }));

        const { OPID_CLIENT_REDIRECT_LOGOUT_URL, OPID_CLIENT_REDIRECT_URL } =
            await import("../../src/pusher/enums/EnvironmentVariable");

        expect(OPID_CLIENT_REDIRECT_URL).toBe(`${expectedBaseUrl}/openid-callback`);
        expect(OPID_CLIENT_REDIRECT_LOGOUT_URL).toBe(`${expectedBaseUrl}/logout-callback`);
    });
});

describe("Matrix API URI", () => {
    beforeEach(() => {
        vi.resetModules();
    });

    afterEach(() => {
        vi.doUnmock("../../src/pusher/enums/EnvironmentVariableValidator");
    });

    it.each([
        ["http://synapse:8008", "http://synapse:8008/"],
        ["http://synapse:8008/", "http://synapse:8008/"],
        ["https://matrix.example.com/internal", "https://matrix.example.com/internal/"],
        ["https://matrix.example.com/internal///", "https://matrix.example.com/internal/"],
        ["", ""],
        [undefined, undefined],
    ])("should normalize MATRIX_API_URI when it is %s", async (matrixApiUri, expectedMatrixApiUri) => {
        vi.doMock("../../src/pusher/enums/EnvironmentVariableValidator", () => ({
            ValidatedEnvironmentVariables: {
                safeParse: () => ({
                    success: true,
                    data: { MATRIX_API_URI: matrixApiUri },
                }),
            },
        }));

        const { MATRIX_API_URI } = await import("../../src/pusher/enums/EnvironmentVariable");

        expect(MATRIX_API_URI).toBe(expectedMatrixApiUri);
    });
});

describe("MAS Admin API", () => {
    const env = {
        SECRET_KEY: "test-secret",
        API_URL: "http://back:50051",
        MAP_STORAGE_API_TOKEN: "test-token",
        UPLOADER_URL: "https://uploader.example.org",
        ICON_URL: "https://icon.example.org",
        MATRIX_ADMIN_USER: "admin",
        MAS_ADMIN_API_URI: "http://mas:8081",
        MAS_ADMIN_CLIENT_ID: "client",
        MAS_ADMIN_CLIENT_SECRET: "secret",
    };

    it("should accept a complete configuration, or none", () => {
        expect(ValidatedEnvironmentVariables.safeParse(env).success).toBe(true);
        expect(
            ValidatedEnvironmentVariables.safeParse({
                ...env,
                MATRIX_ADMIN_USER: "",
                MAS_ADMIN_API_URI: "",
                MAS_ADMIN_CLIENT_ID: "",
                MAS_ADMIN_CLIENT_SECRET: "",
            }).success,
        ).toBe(true);
    });

    it.each(["MATRIX_ADMIN_USER", "MAS_ADMIN_CLIENT_ID", "MAS_ADMIN_CLIENT_SECRET"])(
        "should ask for %s when MAS_ADMIN_API_URI is set",
        (name) => {
            const result = ValidatedEnvironmentVariables.safeParse({ ...env, [name]: "" });

            expect(result.error?.issues.map((issue) => issue.path)).toEqual([[name]]);
        },
    );
});

describe("Boolean feature flags defaulting to true", () => {
    beforeEach(() => {
        vi.resetModules();
    });

    afterEach(() => {
        vi.doUnmock("../../src/pusher/enums/EnvironmentVariableValidator");
    });

    it.each([true, false])("should keep ENABLE_SAY and ENABLE_ISSUE_REPORT when they are %s", async (value) => {
        vi.doMock("../../src/pusher/enums/EnvironmentVariableValidator", () => ({
            ValidatedEnvironmentVariables: {
                safeParse: () => ({
                    success: true,
                    data: { ENABLE_SAY: value, ENABLE_ISSUE_REPORT: value },
                }),
            },
        }));

        const { ENABLE_SAY, ENABLE_ISSUE_REPORT, FRONT_ENVIRONMENT_VARIABLES } =
            await import("../../src/pusher/enums/EnvironmentVariable");

        expect(ENABLE_SAY).toBe(value);
        expect(ENABLE_ISSUE_REPORT).toBe(value);
        expect(FRONT_ENVIRONMENT_VARIABLES.ENABLE_SAY).toBe(value);
        expect(FRONT_ENVIRONMENT_VARIABLES.ENABLE_ISSUE_REPORT).toBe(value);
    });
});
