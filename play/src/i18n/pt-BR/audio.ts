import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const audio: DeepPartial<Translation["audio"]> = {
    volumeCtrl: "Alterar volume do áudio",
    manager: {
        reduce: "Diminua o volume do player de áudio enquanto fala",
        allow: "Permitir áudio",
        error: "Não foi possível carregar o som",
        notAllowed: "▶️ O áudio não está permitido. Pressione [ESPAÇO] ou clique aqui para reproduzir!",
    },
    disable: "Desligue seu microfone",
};

export default audio;
