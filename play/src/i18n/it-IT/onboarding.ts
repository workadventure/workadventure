import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "Benvenuto su {worldName}! 🚀",
        description:
            "Preparati ad esplorare un mondo virtuale dove puoi muoverti, chattare con altri e collaborare in tempo reale. Facciamo un breve tour per aiutarti a iniziare!",
    },
    movement: {
        title: "Muoversi",
        descriptionDesktop:
            "Usa i tasti freccia o WASD per muovere il tuo personaggio. Puoi anche fare clic destro per muoverti. Prova a muoverti ora!",
        descriptionTouch:
            "Tocca la mappa per raggiungere quel punto e trascina per guardarti intorno. Prova a muoverti ora!",
        next: "Avanti",
    },
    communication: {
        title: "Bolle di comunicazione",
        description:
            "Quando ti avvicini ad altri giocatori, entrerai automaticamente in una bolla di comunicazione. Puoi chattare con altri nella stessa bolla!",
    },
    lockBubble: {
        title: "Blocca la tua conversazione",
        description:
            "Clicca sul pulsante di blocco per impedire ad altri di unirsi alla tua bolla di conversazione. Utile per discussioni private!",
    },
    screenSharing: {
        title: "Condividi il tuo schermo",
        description:
            "Condividi il tuo schermo con altri nella tua bolla di conversazione. Perfetto per presentazioni e collaborazione!",
    },
    pictureInPicture: {
        title: "Immagine nell'immagine",
        description:
            "Usa la modalità Immagine nell'immagine per mantenere visibili le videochiamate mentre navighi sulla mappa. Ottimo per il multitasking!",
    },
    complete: {
        title: "Sei pronto! 🎉",
        description:
            "Hai imparato le basi di {worldName}! Sentiti libero di esplorare, incontrare nuove persone e divertirti. Puoi sempre accedere all'aiuto dal menu se ne hai bisogno.",
    },
    tips: {
        label: "Suggerimento",
        next: "Avanti",
        previous: "Indietro",
        gotIt: "Ho capito",
        close: "Chiudi",
        stopShowing: "Non mostrare più suggerimenti",
        restartTutorial: "Riavvia il tutorial",
        showMe: "Mostrami",
        notNow: "Non ora",
    },
    help: {
        inConversation: "Durante una conversazione",
        inMapEditor: "Nell'editor della mappa",
        notHere: "Non disponibile qui al momento",
        remindMe: "Ricordamelo",
        showTips: "Mostra i suggerimenti automaticamente",
        groups: {
            world: "Questo mondo",
            tutorial: "Prima visita",
            announcement: "Novità",
            conversation: "Conversazioni",
            chat: "Chat",
            presence: "Stato ed espressione",
            mapEditor: "Editor mappe",
            navigation: "Trovare persone e luoghi",
            worldAdmin: "Strumenti di amministrazione del mondo",
            app: "App e impostazioni",
        },
        unseen: "{count} nuovi",
    },
    releaseNotes: {
        title: "Novità di WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Posiziona arredi con l'editor della mappa",
        openMenu: {
            title: "Rendi tuo questo spazio",
            text: "Puoi modificare questa mappa. Apri il menu **{menu}** per iniziare.",
        },
        openEditor: "Fai clic su **{editor}**.",
        placeObject: {
            title: "Posiziona arredi",
            text: "Scegli un oggetto da questo elenco, poi fai clic sulla mappa per posizionarlo.",
        },
    },
    presence: {
        status: {
            title: "Hai bisogno di concentrarti?",
            open: "Apri questo menu per cambiare il tuo stato.",
            text: "Fai clic su **{doNotDisturb}**. Nessuno potrà più avviare una conversazione con te!",
        },
        sayThink: {
            title: "Dire o pensare qualcosa",
            open: "Fai clic su questo pulsante per scrivere un messaggio sopra il tuo Woka.",
            say: {
                title: "Di' qualcosa senza microfono",
                text: "Fai clic su **{say}**, oppure premi <kbd>{enter}</kbd>, e scrivi. Chiunque veda il tuo Woka può leggerlo.",
            },
            think: {
                title: "Lascia un pensiero",
                text: "Fai clic su **{think}**, oppure premi <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Un pensiero resta sopra la tua testa finché non ti muovi.",
            },
        },
        emotes: {
            title: "Reagisci con un'emoticon",
            open: "Fai clic su questo pulsante per vedere le tue emoticon.",
            pick: "Scegli un'emoticon per reagire. I tasti da <kbd>{first}</kbd> a <kbd>{last}</kbd> fanno la stessa cosa.",
            edit: "Fai clic su **{edit}** per scegliere qualsiasi altra emoticon.",
        },
        companion: {
            title: "Porta con te un compagno",
            open: "Ami i gatti e i cani? Apri questo menu per scegliere un animale.",
            text: "Fai clic su **{companion}** e scegli il tuo. Segue il tuo Woka ovunque.",
        },
        woka: {
            title: "Cambia il tuo aspetto",
            open: "L'aspetto del tuo Woka non è definitivo. Apri questo menu per cambiarlo.",
            text: "Fai clic su **{woka}** ogni volta che vuoi cambiare aspetto.",
        },
    },
} satisfies Translation["onboarding"];
