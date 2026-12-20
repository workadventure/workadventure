import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "Connessione...",
    pleaseWait: "Attendere mentre ti connettiamo alla stanza.",
};
export default messageScreen;
