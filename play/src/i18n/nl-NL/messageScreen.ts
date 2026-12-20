import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "Verbinden...",
    pleaseWait: "Even geduld terwijl we je met de ruimte verbinden.",
};
export default messageScreen;
