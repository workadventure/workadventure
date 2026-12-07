import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "Welcome to {worldName}! 🚀",
        description:
            "Get ready to explore a virtual world where you can move around, chat with others, and collaborate in real-time. Let's take a quick tour to help you get started!",
    },
    movement: {
        title: "Move around",
        descriptionDesktop:
            "Use your keyboard arrow keys or WASD to move your character. You can also right-click to move. Try moving now!",
        descriptionTouch: "Tap on the map to walk there, and drag to look around. Try moving now!",
        next: "Next",
    },
    communication: {
        title: "Communication bubbles",
        description:
            "When you get close to other players, you'll automatically enter a communication bubble. You can chat with others in the same bubble!",
    },
    lockBubble: {
        title: "Lock your conversation",
        description:
            "Click the lock button to prevent others from joining your conversation bubble. This is useful for private discussions!",
    },
    screenSharing: {
        title: "Share your screen",
        description:
            "Share your screen with others in your conversation bubble. Perfect for presentations and collaboration!",
    },
    pictureInPicture: {
        title: "Picture in Picture",
        description:
            "Use Picture in Picture mode to keep video calls visible while you navigate the map. Great for multitasking!",
    },
    complete: {
        title: "You're all set! 🎉",
        description:
            "You've learned the basics of {worldName}! Feel free to explore, meet new people, and have fun. You can always access help from the menu if you need it.",
    },
    tips: {
        label: "Consell",
        next: "Següent",
        previous: "Anterior",
        gotIt: "Entesos",
        close: "Tanca",
        stopShowing: "No mostris més consells",
        restartTutorial: "Reinicia el tutorial",
        showMe: "Mostra-m'ho",
        notNow: "Ara no",
    },
    help: {
        inConversation: "Durant una conversa",
        inMapEditor: "A l'editor de mapes",
        inUserList: "A la llista d'usuaris",
        notHere: "No disponible aquí ara mateix",
        remindMe: "Recorda-m'ho",
        showTips: "Mostra els consells automàticament",
        groups: {
            world: "Aquest món",
            tutorial: "Primera visita",
            announcement: "Novetats",
            conversation: "Converses",
            chat: "Xat",
            presence: "Estat i expressió",
            mapEditor: "Editor de mapa",
            navigation: "Trobar persones i llocs",
            worldAdmin: "Eines d'administració del món",
            app: "Aplicació i configuració",
        },
        unseen: "{count} nous",
    },
    releaseNotes: {
        title: "Novetats de WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Col·loca mobles amb l'editor de mapes",
        openMenu: {
            title: "Fes teu aquest lloc",
            text: "Pots modificar aquest mapa. Obre el menú **{menu}** per començar.",
        },
        openEditor: "Fes clic a **{editor}**.",
        placeObject: {
            title: "Col·loca mobles",
            text: "Tria un objecte d'aquesta llista i fes clic al mapa per col·locar-lo.",
        },
    },
    conversation: {
        background: {
            title: "Amaga el que tens darrere",
            open: "Fes clic en aquesta fletxa per obrir la configuració de la càmera.",
            text: "Fes clic a **{background}** per difuminar el teu fons o substituir-lo per una imatge.",
        },
        annotate: {
            title: "Dibuixa a la pantalla compartida",
            text: "Fes clic al llapis per assenyalar alguna cosa o dibuixar. Tothom a la conversació ho veu en directe.",
        },
        raiseHand: {
            title: "Demana la paraula",
            text: "Fes clic en aquest botó per aixecar la mà sense interrompre. Tothom veu a qui li toca.",
            audience:
                "Fes clic en aquest botó per aixecar la mà. La persona que parla la veu i et pot donar la paraula.",
        },
        invite: {
            title: "Falta algú?",
            open: "Fes clic aquí per veure qui hi ha en aquesta conversació.",
            text: "Fes clic a **{invite}** i tria algú de la llista. Quan accepti, vindrà fins a tu.",
        },
        recording: {
            title: "Guarda un registre d'aquesta conversació",
            text: "Fes clic en aquest botó per enregistrar-la. Tothom rep l'avís que l'enregistrament ha començat.",
        },
        follow: {
            title: "Ensenya el lloc als altres",
            text: "Fes clic en aquest botó o prem {keys}. Els qui acceptin caminaran amb tu.",
            textWithoutKey: "Fes clic en aquest botó. Els qui acceptin caminaran amb tu.",
        },
    },
    navigation: {
        openMenu: "Fes clic aquí per obrir el menú **{menu}**.",
        talkTo: {
            title: "Ves a veure algú",
            open: "Fes clic a ⋯ al costat del nom d'algú.",
            text: "**{talkTo}** et porta fins a aquesta persona. **{locate}** et mostra on és.",
        },
        invite: {
            title: "Demana a algú que s'uneixi a tu",
            open: "Fes clic al nom d'algú per veure'l al mapa i obrir el seu menú.",
            text: "Fes clic a **{invite}**: rebrà una notificació i, si accepta, vindrà fins a tu.",
        },
        walkToDesk: {
            title: "Torna al teu escriptori",
            text: "Fes clic a **{desk}** o prem {keys} per tornar al teu escriptori des de qualsevol lloc.",
            textWithoutKey: "Fes clic a **{desk}** per tornar al teu escriptori des de qualsevol lloc.",
        },
        shareLink: {
            title: "Fes que algú vingui fins a tu",
            open: "Fes clic a **{share}** per obtenir un enllaç a aquest mapa.",
            text: "Activa aquesta opció abans de copiar l'enllaç: qui l'obri anirà directament fins a tu.",
        },
        explorerSearch: {
            title: "Troba un lloc",
            open: "Fes clic aquí per explorar aquest mapa.",
            text: "Escriu el nom d'una sala o d'un objecte per trobar-lo al mapa.",
        },
    },
    presence: {
        status: {
            title: "Necessites concentrar-te?",
            open: "Obre aquest menú per canviar el teu estat.",
            text: "Fes clic a **{doNotDisturb}**. Ja ningú podrà iniciar una conversa amb tu!",
        },
        sayThink: {
            title: "Dir o pensar alguna cosa",
            open: "Fes clic en aquest botó per escriure un missatge sobre el teu Woka.",
            say: {
                title: "Digues alguna cosa sense micròfon",
                text: "Fes clic a **{say}**, o prem <kbd>{enter}</kbd>, i escriu. Tothom qui veu el teu Woka ho pot llegir.",
            },
            think: {
                title: "Deixa un pensament",
                text: "Fes clic a **{think}**, o prem <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Un pensament es queda sobre el teu cap fins que et mous.",
            },
        },
        emotes: {
            title: "Reacciona amb una emoticona",
            open: "Fes clic en aquest botó per veure les teves emoticones.",
            pick: "Tria una emoticona per reaccionar. Les tecles <kbd>{first}</kbd> a <kbd>{last}</kbd> fan el mateix.",
            edit: "Fes clic a **{edit}** per triar qualsevol altra emoticona.",
        },
        companion: {
            title: "Emporta't un company",
            open: "T'agraden els gats i els gossos? Obre aquest menú per triar una mascota.",
            text: "Fes clic a **{companion}** i tria el teu. Segueix el teu Woka a tot arreu.",
        },
        woka: {
            title: "Canvia el teu aspecte",
            open: "L'aspecte del teu Woka no és definitiu. Obre aquest menú per canviar-lo.",
            text: "Fes clic a **{woka}** sempre que vulguis canviar d'aspecte.",
        },
    },
} satisfies Translation["onboarding"];
