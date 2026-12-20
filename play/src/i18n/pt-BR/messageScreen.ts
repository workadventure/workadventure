import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "Conectando...",
    pleaseWait: "Por favor, aguarde enquanto conectamos você à sala.",
};

export default messageScreen;
