import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "Bienvenue sur {worldName} ! 🚀",
        description:
            "Préparez-vous à explorer un monde virtuel où vous pouvez vous déplacer, discuter avec d'autres personnes et collaborer en temps réel. Faisons un petit tour pour vous aider à démarrer !",
    },
    movement: {
        title: "Se déplacer",
        descriptionDesktop:
            "Utilisez les touches fléchées ou WASD pour déplacer votre personnage. Vous pouvez aussi cliquer droit pour vous déplacer. Essayez de bouger maintenant !",
        descriptionTouch:
            "Appuyez sur la carte pour vous y rendre, et faites-la glisser pour regarder autour de vous. Essayez de bouger maintenant !",
        next: "Suivant",
    },
    communication: {
        title: "Bulles de communication",
        description:
            "Lorsque vous vous approchez d'autres joueurs, vous entrez automatiquement dans une bulle de communication. Vous pouvez discuter avec les autres dans la même bulle !",
    },
    lockBubble: {
        title: "Verrouiller votre conversation",
        description:
            "Cliquez sur le bouton de verrouillage pour empêcher les autres de rejoindre votre bulle de conversation. C'est utile pour les discussions privées !",
    },
    screenSharing: {
        title: "Partager votre écran",
        description:
            "Partagez votre écran avec les autres dans votre bulle de conversation. Parfait pour les présentations et la collaboration !",
    },
    pictureInPicture: {
        title: "Picture in Picture",
        description:
            "Utilisez le mode Picture in Picture pour garder les appels vidéo visibles pendant que vous naviguez sur la carte. Idéal pour le multitâche !",
    },
    complete: {
        title: "Vous êtes prêt ! 🎉",
        description:
            "Vous avez appris les bases de {worldName} ! N'hésitez pas à explorer, rencontrer de nouvelles personnes et vous amuser. Vous pouvez toujours accéder à l'aide depuis le menu si nécessaire.",
    },
    tips: {
        label: "Astuce",
        next: "Suivant",
        previous: "Précédent",
        gotIt: "J'ai compris",
        close: "Fermer",
        stopShowing: "Ne plus afficher d'astuces",
        restartTutorial: "Relancer le tutoriel",
        showMe: "Montrez-moi",
        notNow: "Plus tard",
    },
    help: {
        inConversation: "Pendant une conversation",
        inScreenShare: "Pendant un partage d'écran",
        inMapEditor: "Dans l'éditeur de carte",
        inUserList: "Dans la liste des utilisateurs",
        inChat: "Dans le chat",
        inWokaMenu: "Quand vous cliquez sur quelqu'un sur la carte",
        inMeetingBar: "Sur la barre de l'app de bureau, pendant que vous partagez votre écran",
        notHere: "Pas disponible ici pour le moment",
        remindMe: "Me le rappeler",
        showTips: "Afficher les astuces automatiquement",
        groups: {
            world: "Ce monde",
            tutorial: "Première visite",
            announcement: "Nouveautés",
            conversation: "Conversations",
            chat: "Chat",
            presence: "Statut et expression",
            mapEditor: "Éditeur de carte",
            navigation: "Trouver des personnes et des lieux",
            worldAdmin: "Outils d'administration du monde",
            app: "Application et paramètres",
        },
        unseen: "{count} à voir",
    },
    releaseNotes: {
        title: "Nouveautés de WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Placer du mobilier avec l'éditeur de carte",
        openMenu: {
            title: "Faites de ce lieu le vôtre",
            text: "Vous pouvez modifier cette carte. Ouvrez le menu **{menu}** pour commencer.",
        },
        openEditor: "Cliquez sur **{editor}**.",
        placeObject: {
            title: "Placer du mobilier",
            text: "Choisissez un objet dans cette liste, puis cliquez sur la carte pour le placer.",
            move: "Pour vous déplacer sur la carte, faites-la glisser avec le bouton du milieu de la souris, ou maintenez <kbd>{space}</kbd> en cliquant et en faisant glisser.",
        },
    },
    conversation: {
        background: {
            title: "Masquez ce qui est derrière vous",
            open: "Cliquez sur cette flèche pour ouvrir les paramètres de votre caméra.",
            text: "Cliquez sur **{background}** pour flouter votre arrière-plan ou le remplacer par une image.",
        },
        annotate: {
            title: "Dessinez sur l'écran partagé",
            text: "Cliquez sur le crayon pour montrer quelque chose ou dessiner. Tout le monde dans la conversation le voit en direct.",
        },
        desktopAnnotate: {
            title: "Dessinez sur ce que vous partagez",
            text: "Cliquez sur le crayon pour montrer quelque chose ou dessiner sur votre écran : ceux qui regardent le voient en direct. Cela fonctionne sur un écran entier : si vous partagez une fenêtre, choisissez un écran dans **…** > **{switchShare}**.",
        },
        raiseHand: {
            title: "Demandez la parole",
            text: "Cliquez sur ce bouton pour lever la main sans interrompre personne. Tout le monde voit à qui est le tour.",
            audience: "Cliquez sur ce bouton pour lever la main. L'orateur la voit et peut vous donner la parole.",
        },
        invite: {
            title: "Il manque quelqu'un ?",
            open: "Cliquez ici pour voir qui est dans cette conversation.",
            text: "Cliquez sur **{invite}** et choisissez quelqu'un dans la liste. Dès que cette personne accepte, elle vient vous rejoindre.",
        },
        recording: {
            title: "Gardez une trace de cette conversation",
            text: "Cliquez sur ce bouton pour l'enregistrer. Tout le monde est prévenu que l'enregistrement a commencé.",
        },
        follow: {
            title: "Faites visiter les lieux",
            text: "Cliquez sur ce bouton, ou appuyez sur {keys}. Ceux qui acceptent se déplacent avec vous.",
            textWithoutKey: "Cliquez sur ce bouton. Ceux qui acceptent se déplacent avec vous.",
        },
        resize: {
            title: "Agrandissez les vidéos",
            text: "Faites glisser cette poignée vers le bas pour donner plus de place aux vidéos.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Les objets peuvent faire plus",
            text: "Cliquez sur un objet de la carte pour lui ajouter un lien, un fichier ou un son.",
        },
        upload: {
            title: "Vos propres images",
            text: "Mettez votre logo, une affiche ou une photo sur la carte : déposez une image ici, ou cliquez pour en choisir une.",
        },
        link: {
            title: "Ouvrez un site web depuis la carte",
            text: "Cliquez ici pour que cet objet ou cette zone ouvre un site web ou un document : un tableau partagé, un formulaire, votre intranet.",
        },
        file: {
            title: "Partagez un document",
            text: "Cliquez ici pour que cet objet ou cette zone ouvre un fichier, comme un PDF ou une image.",
        },
        sound: {
            title: "Ajoutez un son",
            text: "Cliquez ici pour jouer un son ou de la musique.",
        },
        searchable: {
            title: "Facile à trouver",
            text: "Activez cette option pour qu'on trouve cet objet ou cette zone par son nom dans **{explore}**.",
        },
        areaTool: {
            title: "Créez des lieux, pas seulement un décor",
            text: "Cliquez ici, puis tracez une zone sur la carte et choisissez ce qui s'y passe : une salle de réunion, un bureau, un coin calme…",
        },
        meetingRoom: {
            title: "Une salle de réunion",
            open: "Cliquez ici pour faire de cette zone une salle de réunion : tous ceux qui y entrent rejoignent la même réunion, où qu'ils se trouvent.",
            name: "Donnez un nom à la salle si vous le souhaitez. Les personnes présentes dans deux zones différentes avec le même nom de salle participent à la même réunion.",
            options: "Cliquez ici pour plus d'options.",
            muted: "Utile dans une grande salle de réunion avec beaucoup de participants : les personnes qui arrivent ont leur micro coupé et n'interrompent pas l'orateur.",
        },
        desk: {
            title: "Des bureaux pour votre équipe",
            open: "Cliquez ici pour en faire un bureau que quelqu'un peut s'approprier. Quand vous avez un bureau, il devient votre point de départ.",
            claimMode:
                "**{dynamic}** : toute personne ayant les tags autorisés peut se l'approprier. **{static}** : vous choisissez son propriétaire.",
        },
        silent: {
            title: "Une zone calme",
            open: "Quand quelqu'un se trouve dans une zone silencieuse, personne ne peut y démarrer une conversation avec lui : on y vient pour se concentrer.",
        },
        start: {
            title: "Où arrivent les gens",
            open: "Cliquez ici pour que les gens arrivent dans cette zone.",
            type: "**{default}** : les gens arrivent ici quand ils ouvrent la carte. **{hash}** : seulement ceux qui arrivent par un lien qui se termine par **#** et le nom de cette zone, un lien que vous partagez ou la sortie d'une autre carte.",
            name: "C'est le nom qui suit le **#**, et celui que proposent les sorties des autres cartes. Choisissez un nom unique, sans espaces.",
        },
        exit: {
            title: "Une porte vers une autre carte",
            open: "Cliquez ici pour emmener les gens vers une autre carte quand ils entrent dans la zone.",
            map: "Choisissez la carte où ils vont.",
            startArea:
                "Puis l'endroit où ils arrivent : sa zone de départ par défaut, ou l'une de ses zones de départ nommées.",
        },
        tooltip: {
            title: "Un message à l'entrée",
            open: "Cliquez ici pour montrer une information aux personnes qui entrent dans la zone.",
            text: "Écrivez-la ici. Choisissez combien de temps elle reste à l'écran, ou laissez-la affichée.",
        },
        focusable: {
            title: "Cadrez toute la zone",
            open: "Cliquez ici pour que la vue zoome sur toute la zone quand quelqu'un y entre : pour une scène ou une table de réunion.",
            margin: "Laissez un peu d'espace autour de la zone, pour que ses bords soient visibles aussi.",
        },
        podium: {
            title: "Parlez à toute une audience",
            open: "Cliquez ici pour en faire un podium : qui s'y trouve parle à tout le monde dans la zone d'audience correspondante.",
            name: "Donnez-lui un nom. Puis cliquez sur la zone de son audience sur la carte, ou tracez-la.",
            audience: "Cliquez ici pour faire de cette zone l'audience.",
            link: "Choisissez le podium dans cette liste : tout le monde dans cette zone entend alors la personne qui s'y trouve.",
        },
        rights: {
            title: "Choisissez qui peut entrer",
            open: "Cliquez ici pour choisir qui peut entrer dans cette zone, et qui peut la modifier.",
            edit: "**{edit}** : les membres ayant l'un de ces tags peuvent placer, modifier ou supprimer des objets dans cette zone, même s'ils n'ont normalement pas accès à l'éditeur de carte.",
            access: "**{access}** : seuls les membres ayant l'un de ces tags peuvent entrer dans la zone. Laissez vide pour que tout le monde puisse entrer.",
        },
    },
    chat: {
        add: {
            title: "Partagez plus que des mots",
            open: "Cliquez ici pour voir ce que vous pouvez partager d'autre.",
            text: "Envoyez un fichier, lancez un sondage, ou ouvrez un document ou un tableau blanc partagé avec tout le monde dans cette discussion.",
            bubble: "Envoyez un fichier, lancez un sondage, recueillez les questions du groupe, ou ouvrez un document ou un tableau blanc partagé avec tout le monde ici.",
        },
        invitation: {
            title: "Quelqu'un veut discuter avec vous",
            text: "Cette personne veut vous écrire. Cliquez sur **{accept}** pour lire ses messages et lui répondre : la conversation est conservée dans votre chat. Cliquez sur ✕ pour refuser.",
        },
        directMessage: {
            title: "Écrivez à qui vous voulez",
            userList:
                "Cliquez ici pour démarrer une conversation avec cette personne. Contrairement au chat d'une bulle, elle est conservée : vous et cette personne la retrouverez plus tard dans le chat.",
            wokaMenu:
                "Cliquez sur **{sendMessage}** pour démarrer une conversation avec cette personne. Contrairement au chat d'une bulle, elle est conservée : vous et cette personne la retrouverez plus tard dans le chat.",
        },
        createRoom: {
            title: "Lancez une discussion",
            open: "Cliquez ici pour lancer une nouvelle discussion.",
            text: "**{createRoom}** pour un sujet ou une équipe : contrairement au chat d'une bulle, ses messages sont conservés. **{createFolder}** pour regrouper des discussions.",
        },
        mute: {
            title: "Une discussion trop bavarde ?",
            open: "Une discussion vous envoie beaucoup de notifications. Cliquez ici pour l'ouvrir.",
            panel: "Cliquez ici pour couper ses notifications.",
            text: "Cliquez sur **{mute}** : ses messages restent ici, sans notifications.",
        },
        inviteMembers: {
            title: "Faites entrer du monde",
            open: "Cliquez ici pour voir qui participe à cette discussion.",
            text: "Cliquez sur **{invite}** pour y ajouter des personnes.",
        },
        phone: {
            title: "Vos messages sur votre téléphone",
            open: "Ouvrez les paramètres du chat.",
            advanced: "Cliquez sur **{advanced}** pour voir l'adresse de votre serveur de chat.",
            text: "Installez Element sur votre téléphone, puis connectez-vous à ce serveur. Consultez la [documentation complète]({url}).",
        },
    },
    navigation: {
        openMenu: "Cliquez ici pour ouvrir le menu **{menu}**.",
        talkTo: {
            title: "Allez voir quelqu'un",
            open: "Cliquez sur ⋯ à côté du nom d'une personne.",
            text: "**{talkTo}** vous amène jusqu'à elle. **{locate}** vous montre où elle se trouve.",
        },
        invite: {
            title: "Proposez à quelqu'un de vous rejoindre",
            open: "Cliquez sur le nom d'une personne pour la voir sur la carte et ouvrir son menu.",
            text: "Cliquez sur **{invite}** : elle reçoit une notification, et si elle accepte, elle vient vous rejoindre.",
        },
        walkToDesk: {
            title: "Retour à votre bureau",
            text: "Cliquez sur **{desk}**, ou appuyez sur {keys}, pour retourner à votre bureau où que vous soyez.",
            textWithoutKey: "Cliquez sur **{desk}** pour retourner à votre bureau où que vous soyez.",
        },
        shareLink: {
            title: "Faites venir quelqu'un jusqu'à vous",
            open: "Cliquez sur **{share}** pour obtenir un lien vers cette carte.",
            text: "Activez cette option avant de copier le lien : la personne qui l'ouvre vient directement jusqu'à vous.",
        },
        explorerSearch: {
            title: "Trouvez un lieu",
            open: "Cliquez ici pour explorer cette carte.",
            text: "Tapez le nom d'une salle ou d'un objet pour le trouver sur la carte.",
        },
    },
    presence: {
        status: {
            title: "Besoin de vous concentrer ?",
            open: "Ouvrez ce menu pour changer votre statut.",
            text: "Cliquez sur **{doNotDisturb}**. Plus personne ne peut démarrer une conversation avec vous !",
        },
        sayThink: {
            title: "Dire ou penser quelque chose",
            open: "Cliquez sur ce bouton pour écrire un message au-dessus de votre Woka.",
            say: {
                title: "Dites quelque chose sans micro",
                text: "Cliquez sur **{say}**, ou appuyez sur <kbd>{enter}</kbd>, et écrivez. Tous ceux qui voient votre Woka peuvent vous lire.",
            },
            think: {
                title: "Laissez une pensée",
                text: "Cliquez sur **{think}**, ou appuyez sur <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Une pensée reste au-dessus de votre tête tant que vous ne bougez pas.",
            },
        },
        emotes: {
            title: "Réagissez avec une émoticône",
            open: "Cliquez sur ce bouton pour voir vos émoticônes.",
            pick: "Choisissez une émoticône pour réagir. Les touches <kbd>{first}</kbd> à <kbd>{last}</kbd> font la même chose.",
            edit: "Cliquez sur **{edit}** pour choisir n'importe quelle autre émoticône.",
        },
        companion: {
            title: "Emmenez un compagnon avec vous",
            open: "Vous aimez les chats et les chiens ? Ouvrez ce menu pour choisir un animal.",
            text: "Cliquez sur **{companion}** et choisissez le vôtre. Il suit votre Woka partout.",
        },
        woka: {
            title: "Changez d'apparence",
            open: "L'apparence de votre Woka n'est pas définitive. Ouvrez ce menu pour la changer.",
            text: "Cliquez sur **{woka}** dès que vous avez envie de changer d'apparence.",
        },
    },
    worldAdmin: {
        openTab: "Ouvrez les réglages **{tab}**.",
        announcement: {
            title: "Envoyer une annonce",
            open: "Écrivez à tout le monde d'un coup : cliquez ici pour envoyer une annonce.",
            audience: "Choisissez qui la reçoit : les personnes de cette salle, ou toutes les salles du monde.",
            place: "Pour rassembler les gens, choisissez une zone nommée : l'annonce aura un bouton qui les y emmène.",
        },
        goLive: {
            title: "Parler à tout le monde",
            open: "Cliquez ici pour parler à tout le monde d'un coup avec le mégaphone, où qu'ils soient sur la carte.",
            start: "Passez en direct quand vous êtes prêt : tous ceux indiqués sous **{whoHears}** vous voient et vous entendent. Un micro suffit, la caméra est facultative.",
        },
        megaphoneSetup: {
            title: "Configurer le mégaphone",
            open: "Envie de vous adresser à tout le monde d'un coup, pour une réunion générale ou un événement ? Cliquez ici pour configurer le mégaphone.",
            enable: "Activez le mégaphone.",
            scope: "Choisissez qui entend un direct : les personnes de cette salle, ou de toutes les salles du monde.",
            rights: "Choisissez qui peut passer en direct. Laissez vide et tout le monde le peut : ajoutez un tag, **admin** par exemple, pour le réserver à ceux qui l'ont. Puis sauvegardez : **{goLive}** apparaît dans leur menu **{menu}**.",
        },
        recordingSettings: {
            title: "Choisir qui peut enregistrer",
            open: "Cliquez ici pour choisir qui peut enregistrer les conversations de cette salle.",
            rights: "Pour l'instant, toute personne connectée peut enregistrer une conversation. Ajoutez un tag, **admin** par exemple, pour réserver l'enregistrement à ceux qui l'ont, puis sauvegardez.",
        },
    },
    app: {
        allSettings: "Cliquez sur **{settings}**.",
        awayMode: {
            title: "Restez visible depuis une autre fenêtre",
            open: "Pendant que vous étiez dans une autre fenêtre, votre caméra était coupée : c'est le mode absent. Ouvrez ce menu pour le changer.",
            camera: "Activez ceci : votre caméra reste allumée quand vous passez à une autre fenêtre, et les personnes qui passent vous voient toujours.",
        },
        notifications: {
            title: "Sachez quand on vous écrit",
            open: "Des messages sont arrivés pendant que vous étiez dans une autre fenêtre. Ouvrez ce menu pour être prévenu la prochaine fois.",
            switch: "Activez ceci, puis autorisez les notifications dans votre navigateur : vous saurez quand quelqu'un vous écrit ou vient vous parler, même dans un autre onglet.",
        },
        desktop: {
            title: "Installez l’application de bureau",
            text: "WorkAdventure a sa propre application pour votre ordinateur. Une mini-fenêtre garde vos collègues sous les yeux pendant que vous travaillez dans d’autres applications, vous pouvez annoter vos partages d’écran et elle peut se lancer au démarrage de votre ordinateur.\n\n[Télécharger l’application de bureau]({url})",
        },
        blockAmbient: {
            title: "Le son de ce lieu",
            volume: "Ce lieu joue de la musique ou un son. Baissez-le ici, ou cliquez sur le haut-parleur pour le couper. Pour ne jamais entendre les sons d'ambiance et la musique, activez **{block}** dans **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
