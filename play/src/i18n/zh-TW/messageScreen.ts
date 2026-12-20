import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "連線中...",
    pleaseWait: "請稍候，我們正在將您連線到房間。",
};
export default messageScreen;
