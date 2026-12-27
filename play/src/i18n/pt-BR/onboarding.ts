import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "Bem-vindo ao {worldName}! 🚀",
        description:
            "Prepare-se para explorar um mundo virtual onde você pode se mover, conversar com outros e colaborar em tempo real. Vamos fazer um tour rápido para ajudá-lo a começar!",
    },
    movement: {
        title: "Mover-se",
        descriptionDesktop:
            "Use as setas do teclado ou WASD para mover seu personagem. Você também pode clicar com o botão direito para se mover. Tente se mover agora!",
        descriptionTouch: "Toque no mapa para ir até lá e arraste para olhar ao redor. Tente se mover agora!",
        next: "Próximo",
    },
    communication: {
        title: "Bolhas de comunicação",
        description:
            "Quando você se aproxima de outros jogadores, entra automaticamente em uma bolha de comunicação. Você pode conversar com outros na mesma bolha!",
    },
    lockBubble: {
        title: "Bloquear sua conversa",
        description:
            "Clique no botão de bloqueio para impedir que outros se juntem à sua bolha de conversa. Isso é útil para discussões privadas!",
    },
    screenSharing: {
        title: "Compartilhar sua tela",
        description:
            "Compartilhe sua tela com outros na sua bolha de conversa. Perfeito para apresentações e colaboração!",
    },
    pictureInPicture: {
        title: "Picture in Picture",
        description:
            "Use o modo Picture in Picture para manter as chamadas de vídeo visíveis enquanto navega pelo mapa. Ótimo para multitarefa!",
    },
    complete: {
        title: "Você está pronto! 🎉",
        description:
            "Você aprendeu o básico de {worldName}! Sinta-se à vontade para explorar, conhecer novas pessoas e se divertir. Você sempre pode acessar a ajuda no menu se precisar.",
    },
    tips: {
        label: "Dica",
        next: "Próximo",
        previous: "Anterior",
        gotIt: "Entendi",
        close: "Fechar",
        stopShowing: "Parar de mostrar dicas",
        restartTutorial: "Reiniciar o tutorial",
        showMe: "Mostrar",
        notNow: "Agora não",
    },
    help: {
        inConversation: "Durante uma conversa",
        inScreenShare: "Durante um compartilhamento de tela",
        inMapEditor: "No editor de mapa",
        inUserList: "Na lista de usuários",
        inChat: "No chat",
        inWokaMenu: "Quando você clica em alguém no mapa",
        inMeetingBar: "Na barra do app para desktop, enquanto você compartilha sua tela",
        notHere: "Indisponível aqui no momento",
        remindMe: "Lembrar-me",
        showTips: "Mostrar dicas automaticamente",
        groups: {
            world: "Este mundo",
            tutorial: "Primeira visita",
            announcement: "Novidades",
            conversation: "Conversas",
            chat: "Chat",
            presence: "Status e expressão",
            mapEditor: "Editor de mapa",
            navigation: "Encontrar pessoas e lugares",
            worldAdmin: "Ferramentas de administração do mundo",
            app: "App e configurações",
        },
        unseen: "{count} novos",
    },
    releaseNotes: {
        title: "Novidades do WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Posicione móveis com o editor de mapa",
        openMenu: {
            title: "Deixe este lugar com a sua cara",
            text: "Você pode alterar este mapa. Abra o menu **{menu}** para começar.",
        },
        openEditor: "Clique em **{editor}**.",
        placeObject: {
            title: "Posicione móveis",
            text: "Escolha um objeto nesta lista e clique no mapa para posicioná-lo.",
            move: "Para se mover pelo mapa, arraste-o com o botão do meio do mouse, ou segure <kbd>{space}</kbd> enquanto clica e arrasta.",
        },
    },
    conversation: {
        background: {
            title: "Esconda o que está atrás de você",
            open: "Clique nesta seta para abrir as configurações da câmera.",
            text: "Clique em **{background}** para desfocar seu fundo ou substituí-lo por uma imagem.",
        },
        annotate: {
            title: "Desenhe na tela compartilhada",
            text: "Clique no lápis para apontar algo ou desenhar. Todos na conversa veem ao vivo.",
        },
        desktopAnnotate: {
            title: "Desenhe no que você compartilha",
            text: "Clique no lápis para apontar algo ou desenhar na sua tela: quem assiste vê ao vivo. Funciona em uma tela inteira: se você compartilha uma janela, escolha uma tela em **…** > **{switchShare}**.",
        },
        raiseHand: {
            title: "Peça a palavra",
            text: "Clique neste botão para levantar a mão sem interromper. Todos veem de quem é a vez.",
            audience: "Clique neste botão para levantar a mão. Quem está falando vê e pode dar a palavra a você.",
        },
        invite: {
            title: "Falta alguém?",
            open: "Clique aqui para ver quem está nesta conversa.",
            text: "Clique em **{invite}** e escolha alguém da lista. Assim que a pessoa aceitar, ela virá até você.",
        },
        recording: {
            title: "Guarde um registro desta conversa",
            text: "Clique neste botão para gravá-la. Todos são avisados de que a gravação começou.",
        },
        follow: {
            title: "Mostre o lugar às pessoas",
            text: "Clique neste botão ou pressione {keys}. Quem aceitar anda com você.",
            textWithoutKey: "Clique neste botão. Quem aceitar anda com você.",
        },
        resize: {
            title: "Aumente os vídeos",
            text: "Arraste esta alça para baixo para dar mais espaço aos vídeos.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Objetos podem fazer mais",
            text: "Clique em um objeto do mapa para adicionar a ele um link, um arquivo ou um som.",
        },
        upload: {
            title: "Suas próprias imagens",
            text: "Coloque seu logo, um pôster ou uma foto no mapa: solte uma imagem aqui ou clique para escolher uma.",
        },
        link: {
            title: "Abra um site a partir do mapa",
            text: "Clique aqui para que este objeto ou esta área abra um site ou um documento: um quadro compartilhado, um formulário, sua intranet.",
        },
        file: {
            title: "Compartilhe um documento",
            text: "Clique aqui para que este objeto ou esta área abra um arquivo, como um PDF ou uma imagem.",
        },
        sound: {
            title: "Adicione um som",
            text: "Clique aqui para tocar um som ou uma música.",
        },
        searchable: {
            title: "Fácil de encontrar",
            text: "Ative esta opção para que este objeto ou esta área possa ser encontrado pelo nome em **{explore}**.",
        },
        areaTool: {
            title: "Crie lugares, não só decoração",
            text: "Clique aqui, depois desenhe uma área no mapa e escolha o que acontece nela: uma sala de reunião, uma mesa, um canto tranquilo…",
        },
        meetingRoom: {
            title: "Uma sala de reunião",
            open: "Clique aqui para transformar esta área em uma sala de reunião: todos que estiverem dentro entram na mesma reunião, onde quer que estejam.",
            name: "Se quiser, dê um nome à sala. Pessoas em duas áreas diferentes com o mesmo nome de sala participam da mesma reunião.",
            options: "Clique aqui para mais opções.",
            muted: "Útil em uma sala de reunião grande, com muitos participantes: quem entra fica com o microfone desligado e não interrompe quem está falando.",
        },
        desk: {
            title: "Mesas para sua equipe",
            open: "Clique aqui para transformá-la em uma mesa que alguém pode ter como sua. Quando você tem uma mesa, ela vira seu ponto de partida.",
            claimMode:
                "**{dynamic}**: qualquer pessoa com as tags permitidas pode reivindicá-la. **{static}**: você escolhe a quem ela pertence.",
        },
        silent: {
            title: "Uma área silenciosa",
            open: "Quando alguém está em uma área silenciosa, ninguém pode começar uma conversa com essa pessoa lá dentro: as pessoas vêm aqui para se concentrar.",
        },
        start: {
            title: "Onde as pessoas chegam",
            open: "Clique aqui para que as pessoas cheguem nesta área.",
            type: "**{default}**: as pessoas chegam aqui ao abrir o mapa. **{hash}**: só quem chega por um link que termina com **#** e o nome desta área, um link que você compartilha ou a saída de outro mapa.",
            name: "Este é o nome que vem depois do **#**, e o que as saídas de outros mapas oferecem. Use um nome único, sem espaços.",
        },
        exit: {
            title: "Uma porta para outro mapa",
            open: "Clique aqui para levar as pessoas para outro mapa quando elas entrarem.",
            map: "Escolha o mapa para onde elas vão.",
            startArea: "Depois, onde elas chegam: a área de início padrão ou uma das áreas de início com nome.",
        },
        tooltip: {
            title: "Uma mensagem na entrada",
            open: "Clique aqui para mostrar uma informação para quem entra.",
            text: "Escreva aqui. Escolha por quanto tempo ela fica na tela, ou deixe-a visível.",
        },
        focusable: {
            title: "Enquadre a área inteira",
            open: "Clique aqui para que a visão dê zoom na área inteira quando alguém entrar: para um palco ou uma mesa de reunião.",
            margin: "Deixe um pouco de espaço em volta da área, para que as bordas também apareçam.",
        },
        podium: {
            title: "Fale para toda uma audiência",
            open: "Clique aqui para transformá-la em um pódio: quem estiver nele fala com todos na área de audiência correspondente.",
            name: "Dê um nome a ele. Depois clique na área da audiência no mapa, ou desenhe-a.",
            audience: "Clique aqui para transformar esta área na audiência.",
            link: "Escolha o pódio nesta lista: todos nesta área passam a ouvir quem estiver nele.",
        },
        rights: {
            title: "Escolha quem entra",
            open: "Clique aqui para escolher quem pode entrar nesta área e quem pode alterá-la.",
            edit: "**{edit}**: membros com uma destas tags podem colocar, alterar ou remover objetos nesta área, mesmo que normalmente não tenham acesso ao editor de mapas.",
            access: "**{access}**: só membros com uma destas tags podem entrar na área. Deixe vazio para permitir a entrada de todos.",
        },
    },
    chat: {
        add: {
            title: "Compartilhe mais do que palavras",
            open: "Clique aqui para ver o que mais você pode compartilhar.",
            text: "Envie um arquivo, crie uma enquete ou abra um documento ou um quadro branco compartilhado com todos nesta conversa.",
            bubble: "Envie um arquivo, crie uma enquete, reúna as perguntas do grupo ou abra um documento ou um quadro branco compartilhado com todos aqui.",
        },
        invitation: {
            title: "Alguém quer conversar com você",
            text: "Esta pessoa quer escrever para você. Clique em **{accept}** para ler as mensagens dela e responder: a conversa fica guardada no seu chat. Clique em ✕ para recusar.",
        },
        directMessage: {
            title: "Escreva para qualquer pessoa",
            userList:
                "Clique aqui para começar uma conversa com esta pessoa. Ao contrário do chat de uma bolha, ela fica guardada: vocês vão encontrá-la no chat depois.",
            wokaMenu:
                "Clique em **{sendMessage}** para começar uma conversa com esta pessoa. Ao contrário do chat de uma bolha, ela fica guardada: vocês vão encontrá-la no chat depois.",
        },
        createRoom: {
            title: "Comece uma discussão",
            open: "Clique aqui para começar uma nova discussão.",
            text: "**{createRoom}** para um assunto ou uma equipe: ao contrário do chat de uma bolha, as mensagens ficam guardadas. **{createFolder}** para agrupar discussões.",
        },
        mute: {
            title: "Uma discussão muito movimentada?",
            open: "Uma discussão envia muitas notificações para você. Clique aqui para abri-la.",
            panel: "Clique aqui para desativar as notificações dela.",
            text: "Clique em **{mute}**: as mensagens continuam aqui, sem notificações.",
        },
        inviteMembers: {
            title: "Traga mais pessoas",
            open: "Clique aqui para ver quem está nesta discussão.",
            text: "Clique em **{invite}** para adicionar pessoas.",
        },
        phone: {
            title: "Suas mensagens no celular",
            open: "Abra as configurações do chat.",
            advanced: "Clique em **{advanced}** para ver o endereço do seu servidor de chat.",
            text: "Instale o Element no seu celular e entre neste servidor. Veja a [documentação completa]({url}).",
        },
    },
    navigation: {
        openMenu: "Clique aqui para abrir o menu **{menu}**.",
        talkTo: {
            title: "Vá ver alguém",
            open: "Clique em ⋯ ao lado do nome de alguém.",
            text: "**{talkTo}** leva você até a pessoa. **{locate}** mostra onde ela está.",
        },
        invite: {
            title: "Chame alguém para vir até você",
            open: "Clique no nome de alguém para ver a pessoa no mapa e abrir o menu dela.",
            text: "Clique em **{invite}**: a pessoa recebe uma notificação e, se aceitar, vem até você.",
        },
        walkToDesk: {
            title: "De volta à sua mesa",
            text: "Clique em **{desk}** ou pressione {keys} para voltar à sua mesa de qualquer lugar.",
            textWithoutKey: "Clique em **{desk}** para voltar à sua mesa de qualquer lugar.",
        },
        shareLink: {
            title: "Traga alguém até você",
            open: "Clique em **{share}** para obter um link para este mapa.",
            text: "Ative esta opção antes de copiar o link: quem abrir vai direto até você.",
        },
        explorerSearch: {
            title: "Encontre um lugar",
            open: "Clique aqui para explorar este mapa.",
            text: "Digite o nome de uma sala ou de um objeto para encontrá-lo no mapa.",
        },
    },
    presence: {
        status: {
            title: "Precisa se concentrar?",
            open: "Abra este menu para mudar seu status.",
            text: "Clique em **{doNotDisturb}**. Ninguém mais poderá iniciar uma conversa com você!",
        },
        sayThink: {
            title: "Falar ou pensar algo",
            open: "Clique neste botão para escrever uma mensagem acima do seu Woka.",
            say: {
                title: "Diga algo sem microfone",
                text: "Clique em **{say}**, ou pressione <kbd>{enter}</kbd>, e escreva. Todos que veem seu Woka podem ler.",
            },
            think: {
                title: "Deixe um pensamento",
                text: "Clique em **{think}**, ou pressione <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Um pensamento fica acima da sua cabeça até você se mover.",
            },
        },
        emotes: {
            title: "Reaja com um emoji",
            open: "Clique neste botão para ver seus emojis.",
            pick: "Escolha um emoji para reagir. As teclas <kbd>{first}</kbd> a <kbd>{last}</kbd> fazem o mesmo.",
            edit: "Clique em **{edit}** para escolher qualquer outro emoji.",
        },
        companion: {
            title: "Leve um companheiro com você",
            open: "Gosta de gatos e cachorros? Abra este menu para escolher um bichinho.",
            text: "Clique em **{companion}** e escolha o seu. Ele segue seu Woka por toda parte.",
        },
        woka: {
            title: "Mude seu visual",
            open: "O visual do seu Woka não é definitivo. Abra este menu para mudá-lo.",
            text: "Clique em **{woka}** sempre que quiser um novo visual.",
        },
    },
    worldAdmin: {
        openTab: "Abra as configurações de **{tab}**.",
        announcement: {
            title: "Enviar um anúncio",
            open: "Escreva para todos de uma vez: clique aqui para enviar um anúncio.",
            audience: "Escolha quem o recebe: as pessoas desta sala, ou todas as salas do mundo.",
            place: "Para reunir as pessoas, escolha uma área com nome: o anúncio ganha um botão que as leva até lá.",
        },
        goLive: {
            title: "Fale com todos",
            open: "Clique aqui para falar com todos de uma vez com o megafone, onde quer que estejam no mapa.",
            start: "Entre ao vivo quando estiver pronto: todos em **{whoHears}** veem e ouvem você. Um microfone basta, a câmera é opcional.",
        },
        megaphoneSetup: {
            title: "Configure o megafone",
            open: "Quer falar com todos de uma vez, para uma reunião geral ou um evento? Clique aqui para configurar o megafone.",
            enable: "Ative o megafone.",
            scope: "Escolha quem ouve uma transmissão: as pessoas desta sala, ou de todas as salas do mundo.",
            rights: "Escolha quem pode entrar ao vivo. Deixe vazio e qualquer um pode: adicione uma tag, **admin** por exemplo, para reservar a quem a tiver. Depois salve: **{goLive}** aparece no menu **{menu}** dessas pessoas.",
        },
        recordingSettings: {
            title: "Escolha quem pode gravar",
            open: "Clique aqui para escolher quem pode gravar conversas nesta sala.",
            rights: "Por enquanto, qualquer pessoa conectada pode gravar uma conversa. Adicione uma tag, **admin** por exemplo, para reservar a gravação a quem a tiver, depois salve.",
        },
    },
    app: {
        allSettings: "Clique em **{settings}**.",
        awayMode: {
            title: "Continue visível em outra janela",
            open: "Enquanto você estava em outra janela, sua câmera estava desligada: é o modo ausente. Abra este menu para mudar isso.",
            camera: "Ative isto: sua câmera continua ligada quando você muda para outra janela, e quem passa ainda vê você.",
        },
        notifications: {
            title: "Saiba quando alguém escreve para você",
            open: "Chegaram mensagens enquanto você estava em outra janela. Abra este menu para ser avisado da próxima vez.",
            switch: "Ative isto e depois permita as notificações no navegador: você saberá quando alguém escrever para você ou vier falar com você, mesmo em outra aba.",
        },
        desktop: {
            title: "Baixe o aplicativo desktop",
            text: "O WorkAdventure tem um aplicativo próprio para o seu computador. Uma minijanela mantém seus colegas à vista enquanto você trabalha em outros aplicativos, você pode fazer anotações nas telas que compartilha e ele pode iniciar junto com o computador.\n\n[Baixar o aplicativo desktop]({url})",
        },
        blockAmbient: {
            title: "O som deste lugar",
            volume: "Este lugar toca música ou som. Abaixe aqui, ou clique no alto-falante para silenciar. Para nunca ouvir sons ambientes e música, ative **{block}** em **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
