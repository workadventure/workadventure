import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "Connectant...",
    pleaseWait: "Si us plau, espera mentre et connectem a la sala.",
};
export default messageScreen;
