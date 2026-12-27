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
        inScreenShare: "Durante una condivisione dello schermo",
        inMapEditor: "Nell'editor della mappa",
        inUserList: "Nell'elenco degli utenti",
        inChat: "Nella chat",
        inWokaMenu: "Quando fai clic su qualcuno sulla mappa",
        inMeetingBar: "Nella barra dell'app desktop, mentre condividi lo schermo",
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
        desktopAnnotate: {
            title: "Disegna su ciò che condividi",
            text: "Fai clic sulla matita per indicare qualcosa o disegnare sul tuo schermo: chi guarda lo vede in diretta. Funziona su uno schermo intero: se condividi una finestra, scegli uno schermo in **…** > **{switchShare}**.",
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
        resize: {
            title: "Ingrandisci i video",
            text: "Trascina questa maniglia verso il basso per dare più spazio ai video.",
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
        areaTool: {
            title: "Crea luoghi, non solo arredamento",
            text: "Fai clic qui, poi disegna un'area sulla mappa e scegli cosa succede al suo interno: una sala riunioni, una scrivania, un angolo tranquillo…",
        },
        meetingRoom: {
            title: "Una sala riunioni",
            open: "Fai clic qui per trasformare quest'area in una sala riunioni: tutti quelli che sono dentro partecipano alla stessa riunione, ovunque si trovino.",
            name: "Se vuoi, dai un nome alla sala. Le persone in due aree diverse con lo stesso nome di sala partecipano alla stessa riunione.",
            options: "Fai clic qui per altre opzioni.",
            muted: "Utile in una sala riunioni grande con molti partecipanti: chi entra ha il microfono spento e non interrompe chi sta parlando.",
        },
        desk: {
            title: "Scrivanie per il tuo team",
            open: "Fai clic qui per trasformarla in una scrivania che qualcuno può avere come propria. Quando hai una scrivania, diventa il tuo punto di partenza.",
            claimMode:
                "**{dynamic}**: chiunque abbia i tag consentiti può rivendicarla come propria. **{static}**: scegli tu a chi appartiene.",
        },
        silent: {
            title: "Una zona tranquilla",
            open: "Quando qualcuno si trova in un'area silenziosa, nessuno può iniziare lì dentro una conversazione con quella persona: ci si viene per concentrarsi.",
        },
        start: {
            title: "Dove arrivano le persone",
            open: "Fai clic qui per far arrivare le persone in quest'area.",
            type: "**{default}**: le persone arrivano qui quando aprono la mappa. **{hash}**: solo chi arriva da un link che termina con **#** e il nome di quest'area, un link che condividi o l'uscita di un'altra mappa.",
            name: "Questo è il nome che segue il **#**, e quello che propongono le uscite delle altre mappe. Rendilo unico, senza spazi.",
        },
        exit: {
            title: "Una porta verso un'altra mappa",
            open: "Fai clic qui per portare le persone su un'altra mappa quando entrano.",
            map: "Scegli la mappa in cui vanno.",
            startArea:
                "Poi dove arrivano: la sua area di partenza predefinita o una delle sue aree di partenza con nome.",
        },
        tooltip: {
            title: "Un messaggio all'ingresso",
            open: "Fai clic qui per mostrare un'informazione a chi entra.",
            text: "Scrivila qui. Scegli per quanto tempo resta sullo schermo, oppure lasciala visibile.",
        },
        focusable: {
            title: "Inquadra tutta l'area",
            open: "Fai clic qui perché la vista si adatti a tutta l'area quando qualcuno entra: per un palco o un tavolo riunioni.",
            margin: "Lascia un po' di spazio intorno all'area, così si vedono anche i bordi.",
        },
        podium: {
            title: "Parla a tutto un pubblico",
            open: "Fai clic qui per trasformarla in un podio: chi ci sta sopra parla a tutti quelli nell'area del pubblico corrispondente.",
            name: "Dagli un nome. Poi fai clic sull'area del suo pubblico sulla mappa, oppure disegnala.",
            audience: "Fai clic qui per trasformare quest'area nel pubblico.",
            link: "Scegli il podio in questo elenco: tutti in quest'area sentiranno chi ci sta sopra.",
        },
        rights: {
            title: "Scegli chi può entrare",
            open: "Fai clic qui per scegliere chi può entrare in quest'area e chi può modificarla.",
            edit: "**{edit}**: i membri con uno di questi tag possono posizionare, modificare o rimuovere oggetti in quest'area, anche se normalmente non hanno accesso all'editor della mappa.",
            access: "**{access}**: solo i membri con uno di questi tag possono entrare nell'area. Lascialo vuoto per far entrare tutti.",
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
    worldAdmin: {
        openTab: "Apri le impostazioni **{tab}**.",
        announcement: {
            title: "Invia un annuncio",
            open: "Scrivi a tutti in una volta: fai clic qui per inviare un annuncio.",
            audience: "Scegli chi lo riceve: le persone in questa stanza, o tutte le stanze del mondo.",
            place: "Per radunare le persone, scegli un'area con un nome: l'annuncio avrà un pulsante che le porta lì.",
        },
        goLive: {
            title: "Parla a tutti",
            open: "Fai clic qui per parlare a tutti in una volta con il megafono, ovunque si trovino sulla mappa.",
            start: "Vai in diretta quando sei pronto: tutti quelli indicati sotto **{whoHears}** ti vedono e ti sentono. Basta un microfono, la videocamera è facoltativa.",
        },
        megaphoneSetup: {
            title: "Configura il megafono",
            open: "Vuoi rivolgerti a tutti in una volta, per una riunione generale o un evento? Fai clic qui per configurare il megafono.",
            enable: "Attiva il megafono.",
            scope: "Scegli chi sente una diretta: le persone in questa stanza, o in tutte le stanze del mondo.",
            rights: "Scegli chi può andare in diretta. Se lo lasci vuoto, può farlo chiunque: aggiungi un tag, **admin** per esempio, per riservarlo a chi lo ha. Poi salva: **{goLive}** compare nel loro menu **{menu}**.",
        },
        recordingSettings: {
            title: "Scegli chi può registrare",
            open: "Fai clic qui per scegliere chi può registrare le conversazioni in questa stanza.",
            rights: "Per ora, chiunque abbia effettuato l'accesso può registrare una conversazione. Aggiungi un tag, **admin** per esempio, per riservare la registrazione a chi lo ha, poi salva.",
        },
    },
    app: {
        allSettings: "Fai clic su **{settings}**.",
        awayMode: {
            title: "Resta visibile da un'altra finestra",
            open: "Mentre eri in un'altra finestra, la tua videocamera era spenta: è la modalità assente. Apri questo menu per cambiarlo.",
            camera: "Attiva questa opzione: la videocamera resta accesa quando passi a un'altra finestra, e chi passa continua a vederti.",
        },
        notifications: {
            title: "Sappi quando qualcuno ti scrive",
            open: "Sono arrivati messaggi mentre eri in un'altra finestra. Apri questo menu per ricevere una notifica la prossima volta.",
            switch: "Attiva questa opzione, poi consenti le notifiche nel browser: saprai quando qualcuno ti scrive o viene a parlarti, anche in un'altra scheda.",
        },
        desktop: {
            title: "Scarica l’app desktop",
            text: "WorkAdventure ha una sua app per il tuo computer. Una mini finestra tiene i tuoi colleghi sott’occhio mentre lavori in altre app, puoi fare annotazioni sugli schermi che condividi e può avviarsi insieme al computer.\n\n[Scarica l’app desktop]({url})",
        },
        blockAmbient: {
            title: "Il suono di questo luogo",
            volume: "Questo luogo riproduce musica o suoni. Abbassa il volume qui, oppure fai clic sull'altoparlante per disattivarlo. Per non sentire mai suoni d'ambiente e musica, attiva **{block}** in **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
