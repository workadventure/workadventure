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
        inMapEditor: "Dans l'éditeur de carte",
        inUserList: "Dans la liste des utilisateurs",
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
} satisfies Translation["onboarding"];
