import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "接続中...",
    pleaseWait: "ルームに接続しています。しばらくお待ちください。",
};
export default messageScreen;
