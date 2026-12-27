import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const error: DeepPartial<Translation["error"]> = {
    accessLink: {
        title: "リンクが正しくありません",
        subTitle: "マップが見つかりませんでした。リンクを確認してください。",
        details: "詳しくは管理者にお問い合わせください。",
    },
    connectionRejected: {
        title: "接続が拒否されました",
        subTitle: "ワールドに参加できませんでした。後でもう一度試してみてください。{error}",
        details: "詳しくは管理者にお問い合わせください。",
    },
    connectionRetry: {
        unableConnect: "サーバーとの接続が切れました。ほかの人と話せません。",
    },
};

export default error;
