import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "Connexion...",
    pleaseWait: "Veuillez patienter pendant que nous vous connectons à la salle.",
};
export default messageScreen;
