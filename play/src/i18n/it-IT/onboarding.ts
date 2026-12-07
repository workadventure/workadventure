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
        inUserList: "Nell'elenco degli utenti",
        inChat: "Nella chat",
        inWokaMenu: "Quando fai clic su qualcuno sulla mappa",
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
            move: "Per muoverti sulla mappa, trascinala con il tasto centrale del mouse, oppure tieni premuto <kbd>{space}</kbd> mentre fai clic e trascini.",
        },
    },
    conversation: {
        background: {
            title: "Nascondi ciò che hai alle spalle",
            open: "Fai clic su questa freccia per aprire le impostazioni della fotocamera.",
            text: "Fai clic su **{background}** per sfocare lo sfondo o sostituirlo con un'immagine.",
        },
        annotate: {
            title: "Disegna sullo schermo condiviso",
            text: "Fai clic sulla matita per indicare qualcosa o disegnare. Tutti nella conversazione lo vedono in diretta.",
        },
        raiseHand: {
            title: "Chiedi la parola",
            text: "Fai clic su questo pulsante per alzare la mano senza interrompere. Tutti vedono a chi tocca.",
            audience: "Fai clic su questo pulsante per alzare la mano. Chi sta parlando la vede e può darti la parola.",
        },
        invite: {
            title: "Manca qualcuno?",
            open: "Fai clic qui per vedere chi partecipa a questa conversazione.",
            text: "Fai clic su **{invite}** e scegli qualcuno dall'elenco. Appena accetta, ti raggiunge.",
        },
        recording: {
            title: "Conserva una traccia di questa conversazione",
            text: "Fai clic su questo pulsante per registrarla. Tutti vengono avvisati che la registrazione è iniziata.",
        },
        follow: {
            title: "Fai da guida agli altri",
            text: "Fai clic su questo pulsante o premi {keys}. Chi accetta cammina con te.",
            textWithoutKey: "Fai clic su questo pulsante. Chi accetta cammina con te.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Gli oggetti possono fare di più",
            text: "Fai clic su un oggetto della mappa per aggiungergli un link, un file o un suono.",
        },
        upload: {
            title: "Le tue immagini",
            text: "Metti il tuo logo, un poster o una foto sulla mappa: trascina qui un'immagine, oppure fai clic per sceglierne una.",
        },
        link: {
            title: "Apri un sito web dalla mappa",
            text: "Fai clic qui per far aprire a questo oggetto o a quest'area un sito web o un documento: una lavagna condivisa, un modulo, la tua intranet.",
        },
        file: {
            title: "Condividi un documento",
            text: "Fai clic qui per far aprire a questo oggetto o a quest'area un file, come un PDF o un'immagine.",
        },
        sound: {
            title: "Aggiungi un suono",
            text: "Fai clic qui per riprodurre un suono o della musica.",
        },
        searchable: {
            title: "Facile da trovare",
            text: "Attiva questa opzione per rendere questo oggetto o quest'area ricercabile per nome in **{explore}**.",
        },
    },
    chat: {
        add: {
            title: "Condividi più delle parole",
            open: "Fai clic qui per vedere cos'altro puoi condividere.",
            text: "Invia un file, avvia un sondaggio o apri un documento o una lavagna condivisi con tutti in questa discussione.",
            bubble: "Invia un file, avvia un sondaggio, raccogli le domande del gruppo o apri un documento o una lavagna condivisi con tutti i presenti.",
        },
        invitation: {
            title: "Qualcuno vuole chattare con te",
            text: "Questa persona vuole scriverti. Fai clic su **{accept}** per leggere i suoi messaggi e rispondere: la conversazione resta nella tua chat. Fai clic su ✕ per rifiutare.",
        },
        directMessage: {
            title: "Scrivi a chiunque",
            userList:
                "Fai clic qui per iniziare una conversazione con questa persona. A differenza della chat di una bolla, viene conservata: la ritroverete più tardi nella chat.",
            wokaMenu:
                "Fai clic su **{sendMessage}** per iniziare una conversazione con questa persona. A differenza della chat di una bolla, viene conservata: la ritroverete più tardi nella chat.",
        },
        createRoom: {
            title: "Avvia una discussione",
            open: "Fai clic qui per avviare una nuova discussione.",
            text: "**{createRoom}** per un argomento o un team: a differenza della chat di una bolla, i suoi messaggi vengono conservati. **{createFolder}** per raggruppare le discussioni.",
        },
        mute: {
            title: "Una discussione troppo attiva?",
            open: "Una discussione ti invia molte notifiche. Fai clic qui per aprirla.",
            panel: "Fai clic qui per disattivare le sue notifiche.",
            text: "Fai clic su **{mute}**: i suoi messaggi restano qui, senza notifiche.",
        },
        inviteMembers: {
            title: "Fai entrare altre persone",
            open: "Fai clic qui per vedere chi partecipa a questa discussione.",
            text: "Fai clic su **{invite}** per aggiungere persone.",
        },
        phone: {
            title: "I tuoi messaggi sul telefono",
            open: "Apri le impostazioni della chat.",
            advanced: "Fai clic su **{advanced}** per vedere l'indirizzo del tuo server di chat.",
            text: "Installa Element sul telefono, poi accedi a questo server. Consulta la [documentazione completa]({url}).",
        },
    },
    navigation: {
        openMenu: "Fai clic qui per aprire il menu **{menu}**.",
        talkTo: {
            title: "Vai a trovare qualcuno",
            open: "Fai clic su ⋯ accanto al nome di qualcuno.",
            text: "**{talkTo}** ti porta fino a quella persona. **{locate}** ti mostra dove si trova.",
        },
        invite: {
            title: "Chiedi a qualcuno di raggiungerti",
            open: "Fai clic sul nome di qualcuno per vederlo sulla mappa e aprire il suo menu.",
            text: "Fai clic su **{invite}**: riceve una notifica e, se accetta, ti raggiunge.",
        },
        walkToDesk: {
            title: "Torna alla tua scrivania",
            text: "Fai clic su **{desk}** o premi {keys} per tornare alla tua scrivania da qualsiasi punto.",
            textWithoutKey: "Fai clic su **{desk}** per tornare alla tua scrivania da qualsiasi punto.",
        },
        shareLink: {
            title: "Fai venire qualcuno da te",
            open: "Fai clic su **{share}** per ottenere un link a questa mappa.",
            text: "Attiva questa opzione prima di copiare il link: chi lo apre arriva direttamente da te.",
        },
        explorerSearch: {
            title: "Trova un luogo",
            open: "Fai clic qui per esplorare questa mappa.",
            text: "Digita il nome di una stanza o di un oggetto per trovarlo sulla mappa.",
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
