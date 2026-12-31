// Replay synthetic Admin JSON through the same Zod schemas and variant order as the pusher.
// Compare before the public /map route strips thirdParty. See PARITY.md for the Rust replay.
import { z } from "zod";
import { isMapDetailsData } from "../../libs/messages/src/JsonMessages/MapDetailsData";
import { isRoomRedirect } from "../../libs/messages/src/JsonMessages/RoomRedirect";
import { isErrorApiErrorData } from "../../libs/messages/src/JsonMessages/ErrorApiData";
import {
    isFetchMemberDataByUuidResponse,
    isFetchMemberDataByUuidSuccessResponse,
} from "../../play/src/pusher/services/AdminApi";

const schemas = {
    map: z.union([isMapDetailsData, isRoomRedirect, isErrorApiErrorData]),
    access: isFetchMemberDataByUuidResponse,
};
type Endpoint = keyof typeof schemas;
type Body = Record<string, unknown>;

function emit(endpoint: Endpoint, label: string, input: Body) {
    const result = schemas[endpoint].safeParse(input);
    const expected = result.success ? result.data : null;
    process.stdout.write(JSON.stringify({ endpoint, label, input, expected }) + "\n");
}

function fields(endpoint: Endpoint, seed: Body, shape: Body) {
    schemas[endpoint].parse(seed);
    emit(endpoint, "base", seed);
    const samples = [null, false, 1, 0.5, "", "https://example.org/", [], ["member"], {}, { extra: true }];
    for (const key of Object.keys(shape)) {
        const absent = { ...seed };
        delete absent[key];
        if (key in seed) emit(endpoint, key + "/absent", absent);
        samples.forEach((value, index) => emit(endpoint, key + "/" + index, { ...seed, [key]: value }));
    }
}

const map = { group: null };
const access = {
    status: "ok",
    email: null,
    userUuid: "member",
    tags: [],
    visitCardUrl: null,
    isCharacterTexturesValid: true,
    characterTextures: [],
    isCompanionTextureValid: true,
    world: "office",
};
fields("map", map, isMapDetailsData.shape);
fields("access", access, isFetchMemberDataByUuidSuccessResponse.shape);

const error = { status: "error", code: "WAIT", title: "Wait", subtitle: "", details: "", extra: true };
for (const endpoint of ["map", "access"] as const) {
    emit(endpoint, "error", { ...error, type: "error" });
    emit(endpoint, "unauthorized", { ...error, type: "unauthorized", buttonTitle: null });
    emit(endpoint, "retry", { ...error, type: "retry", timeToRetry: 500, canRetryManual: false });
    emit(endpoint, "redirect", { status: "error", type: "redirect", urlToRedirect: "/login" });
}
emit("map", "room redirect", { redirectUrl: "/room" });
emit("map", "variant precedence", { ...map, redirectUrl: "/room" });
emit("map", "nested optionals", {
    ...map,
    thirdParty: { bbb: null, jitsi: { url: "meet.jit.si", iss: null } },
    legals: { privacyPolicyUrl: null },
    customizeWokaScene: { turnIcon: null },
    metatags: { favIcons: [], manifestIcons: [] },
    recording: { buttonState: "enabled", disabledReason: null },
    cameraBackgrounds: [],
    metadata: { nested: [null, false, []] },
});
emit("access", "application defaults", {
    ...access,
    applications: [{ name: "Board", script: "", allowAPI: true, regexUrl: "(.*)", targetUrl: "$1" }],
    companionTexture: { id: "dog1", url: "dog.png" },
    characterTextures: [{ id: "w1", url: "w1.png", extra: true }],
});
