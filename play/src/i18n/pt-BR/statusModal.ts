import type { DeepPartial } from "../DeepPartial";
import type { Translation } from "../i18n-types";

const statusModal: DeepPartial<Translation["statusModal"]> = {
    accept: "Aceitar",
    close: "Fechar",
    confirm: "Confirmar",
    goBackToOnlineStatusLabel: "Você quer voltar a ficar online?",
    allowNotification: "Permitir notificações?",
    allowNotificationExplanation: "Receba uma notificação na área de trabalho quando alguém quiser falar com você.",
    audioPlaybackBlocked: "Seu navegador bloqueou a reprodução de áudio.",
    audioPlaybackInterrupted: "A reprodução de áudio foi interrompida pelo seu navegador ou sistema operacional.",
    turnSoundOn: "Ativar som",
};

export default statusModal;
