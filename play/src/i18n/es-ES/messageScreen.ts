import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "Conectando...",
    pleaseWait: "Por favor, espera mientras te conectamos a la sala.",
};
export default messageScreen;
