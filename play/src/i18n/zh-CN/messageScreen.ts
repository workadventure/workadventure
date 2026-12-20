import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const messageScreen: DeepPartial<Translation["messageScreen"]> = {
    connecting: "连接中...",
    pleaseWait: "请稍候，我们正在将您连接到房间。",
};
export default messageScreen;
