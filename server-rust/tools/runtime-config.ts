// Use the object schemas for discovery and the full startup validators for acceptance.
import { EnvironmentVariables as back } from "../../back/src/Enum/EnvironmentVariableValidator";
import {
    EnvironmentVariables as mapSettings,
    ValidatedEnvironmentVariables as maps,
} from "../../map-storage/src/Enum/EnvironmentVariableValidator";
import {
    EnvironmentVariables as pusherSettings,
    ValidatedEnvironmentVariables as pusher,
} from "../../play/src/pusher/enums/EnvironmentVariableValidator";

const base = {
    PLAY_URL: "https://play.test",
    PUSHER_URL: "https://play.test",
    API_URL: "http://back.test",
    ICON_URL: "https://icons.test",
    MAP_STORAGE_API_TOKEN: "fixture",
    SECRET_KEY: "fixture",
    // The map service checks these after parsing when a probe enables authentication.
    AUTHENTICATION_USER: "fixture",
    AUTHENTICATION_PASSWORD: "fixture",
    AUTHENTICATION_TOKEN: "fixture",
};

const validators = [back, maps, pusher];
for (const schema of validators) schema.parse(base);

const keys = new Set([back, mapSettings, pusherSettings].flatMap((schema) => Object.keys(schema.shape)));
const probes = [
    "",
    "0",
    "1",
    "true",
    "false",
    "-1",
    "25",
    "not-a-value",
    "0.5",
    "/abc",
    "https://example.test",
    "ws://example.test",
    "  ",
    "001",
    "1e2",
    "1.2.3",
    "2mb",
];
const cases = [...keys].sort().flatMap((key) =>
    probes.map((value) => {
        const config = { ...base, [key]: value };
        const accepted = validators.every((schema) => schema.safeParse(config).success);
        return { key, value, accepted };
    }),
);
process.stdout.write(JSON.stringify({ base, cases }));
