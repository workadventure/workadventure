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
        inScreenShare: "Durant una compartició de pantalla",
        inMapEditor: "A l'editor de mapes",
        inUserList: "A la llista d'usuaris",
        inChat: "Al xat",
        inWokaMenu: "Quan fas clic a algú al mapa",
        inMeetingBar: "A la barra de l'app d'escriptori, mentre comparteixes la pantalla",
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
            move: "Per moure't pel mapa, arrossega'l amb el botó del mig del ratolí, o mantén premuda la tecla <kbd>{space}</kbd> mentre fas clic i arrossegues.",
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
        desktopAnnotate: {
            title: "Dibuixa sobre el que comparteixes",
            text: "Fes clic al llapis per assenyalar alguna cosa o dibuixar a la teva pantalla: qui mira ho veu en directe. Funciona en una pantalla sencera: si comparteixes una finestra, tria una pantalla a **…** > **{switchShare}**.",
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
        resize: {
            title: "Fes els vídeos més grans",
            text: "Arrossega aquesta nansa cap avall per donar més espai als vídeos.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Els objectes poden fer més",
            text: "Fes clic a un objecte del mapa per afegir-hi un enllaç, un fitxer o un so.",
        },
        upload: {
            title: "Les teves pròpies imatges",
            text: "Posa el teu logotip, un cartell o una foto al mapa: deixa anar una imatge aquí, o fes clic per triar-ne una.",
        },
        link: {
            title: "Obre un lloc web des del mapa",
            text: "Fes clic aquí perquè aquest objecte o aquesta àrea obri un lloc web o un document: una pissarra compartida, un formulari, la teva intranet.",
        },
        file: {
            title: "Comparteix un document",
            text: "Fes clic aquí perquè aquest objecte o aquesta àrea obri un fitxer, com ara un PDF o una imatge.",
        },
        sound: {
            title: "Afegeix un so",
            text: "Fes clic aquí per reproduir un so o música.",
        },
        searchable: {
            title: "Fàcil de trobar",
            text: "Activa aquesta opció perquè aquest objecte o aquesta àrea es pugui trobar pel seu nom a **{explore}**.",
        },
        areaTool: {
            title: "Crea llocs, no només decoració",
            text: "Fes clic aquí, després dibuixa una àrea al mapa i tria què hi passa: una sala de reunions, un escriptori, un racó tranquil…",
        },
        meetingRoom: {
            title: "Una sala de reunions",
            open: "Fes clic aquí per convertir aquesta àrea en una sala de reunions: tothom qui hi és s'uneix a la mateixa reunió, sigui on sigui.",
            name: "Si vols, posa un nom a la sala. Les persones de dues àrees diferents amb el mateix nom de sala participen en la mateixa reunió.",
            options: "Fes clic aquí per a més opcions.",
            muted: "Útil en una sala de reunions gran amb molts participants: qui s'hi uneix té el micròfon desactivat i no interromp qui parla.",
        },
        desk: {
            title: "Escriptoris per al teu equip",
            open: "Fes clic aquí per convertir-la en un escriptori que algú pot tenir com a seu. Quan tens un escriptori, es converteix en el teu punt de partida.",
            claimMode:
                "**{dynamic}**: qualsevol persona amb les etiquetes permeses el pot reclamar com a seu. **{static}**: tu tries a qui pertany.",
        },
        silent: {
            title: "Una zona tranquil·la",
            open: "Quan algú és en una àrea silenciosa, ningú no hi pot començar una conversa amb aquesta persona: la gent ve aquí per concentrar-se.",
        },
        start: {
            title: "On arriba la gent",
            open: "Fes clic aquí perquè la gent arribi a aquesta àrea.",
            type: "**{default}**: la gent arriba aquí quan obre el mapa. **{hash}**: només qui arriba per un enllaç que acaba amb **#** i el nom d'aquesta àrea, un enllaç que comparteixes o la sortida d'un altre mapa.",
            name: "Aquest és el nom que va després del **#**, i el que ofereixen les sortides d'altres mapes. Fes-lo únic, sense espais.",
        },
        exit: {
            title: "Una porta a un altre mapa",
            open: "Fes clic aquí per portar la gent a un altre mapa quan hi entri.",
            map: "Tria el mapa on van.",
            startArea:
                "Després, on hi arriben: la seva àrea d'inici per defecte o una de les seves àrees d'inici amb nom.",
        },
        tooltip: {
            title: "Un missatge a l'entrada",
            open: "Fes clic aquí per mostrar informació a qui hi entra.",
            text: "Escriu-la aquí. Tria quant de temps es mostra, o deixa-la visible.",
        },
        focusable: {
            title: "Enquadra tota l'àrea",
            open: "Fes clic aquí perquè la vista faci zoom a tota l'àrea quan algú hi entra: per a un escenari o una taula de reunions.",
            margin: "Deixa una mica d'espai al voltant de l'àrea perquè també se'n vegin les vores.",
        },
        podium: {
            title: "Parla a tota una audiència",
            open: "Fes clic aquí per convertir-la en un pòdium: qui hi és parla a tothom de l'àrea d'audiència corresponent.",
            name: "Posa-li un nom. Després fes clic a l'àrea de la seva audiència al mapa, o dibuixa-la.",
            audience: "Fes clic aquí per convertir aquesta àrea en l'audiència.",
            link: "Tria el pòdium en aquesta llista: tothom d'aquesta àrea sentirà qui hi és.",
        },
        rights: {
            title: "Tria qui hi entra",
            open: "Fes clic aquí per triar qui pot entrar en aquesta àrea i qui la pot modificar.",
            edit: "**{edit}**: els membres amb una d'aquestes etiquetes poden col·locar, modificar o treure objectes en aquesta àrea, encara que normalment no tinguin accés a l'editor de mapes.",
            access: "**{access}**: només els membres amb una d'aquestes etiquetes poden entrar a l'àrea. Deixa-ho buit perquè hi pugui entrar tothom.",
        },
    },
    chat: {
        add: {
            title: "Comparteix més que paraules",
            open: "Fes clic aquí per veure què més pots compartir.",
            text: "Envia un fitxer, comença una enquesta o obre un document o una pissarra compartits amb tothom en aquesta conversa.",
            bubble: "Envia un fitxer, comença una enquesta, recull les preguntes del grup o obre un document o una pissarra compartits amb tothom qui és aquí.",
        },
        invitation: {
            title: "Algú vol xatejar amb tu",
            text: "Aquesta persona et vol escriure. Fes clic a **{accept}** per llegir els seus missatges i respondre: la conversa es conserva al teu xat. Fes clic a ✕ per rebutjar-la.",
        },
        directMessage: {
            title: "Escriu a qui vulguis",
            userList:
                "Fes clic aquí per començar una conversa amb aquesta persona. A diferència del xat d'una bombolla, es conserva: la trobareu més tard al xat.",
            wokaMenu:
                "Fes clic a **{sendMessage}** per començar una conversa amb aquesta persona. A diferència del xat d'una bombolla, es conserva: la trobareu més tard al xat.",
        },
        createRoom: {
            title: "Comença una conversa",
            open: "Fes clic aquí per començar una conversa nova.",
            text: "**{createRoom}** per a un tema o un equip: a diferència del xat d'una bombolla, els seus missatges es conserven. **{createFolder}** per agrupar converses.",
        },
        mute: {
            title: "Una conversa massa activa?",
            open: "Una conversa t'envia moltes notificacions. Fes clic aquí per obrir-la.",
            panel: "Fes clic aquí per desactivar-ne les notificacions.",
            text: "Fes clic a **{mute}**: els seus missatges es queden aquí, sense notificacions.",
        },
        inviteMembers: {
            title: "Fes entrar més gent",
            open: "Fes clic aquí per veure qui hi ha en aquesta conversa.",
            text: "Fes clic a **{invite}** per afegir-hi persones.",
        },
        phone: {
            title: "Els teus missatges al mòbil",
            open: "Obre la configuració del xat.",
            advanced: "Fes clic a **{advanced}** per veure l'adreça del teu servidor de xat.",
            text: "Instal·la Element al mòbil i després inicia la sessió en aquest servidor. Consulta la [documentació completa]({url}).",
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
    worldAdmin: {
        openTab: "Obre la configuració de **{tab}**.",
        announcement: {
            title: "Enviar un anunci",
            open: "Escriu a tothom alhora: fes clic aquí per enviar un anunci.",
            audience: "Tria qui el rep: les persones d'aquesta sala, o totes les sales del món.",
            place: "Per reunir la gent, tria una àrea amb nom: l'anunci tindrà un botó que els hi porta.",
        },
        goLive: {
            title: "Parla a tothom",
            open: "Fes clic aquí per parlar a tothom alhora amb el megàfon, siguin on siguin al mapa.",
            start: "Emet en directe quan estiguis a punt: tothom qui apareix a **{whoHears}** et veu i et sent. N'hi ha prou amb un micròfon, la càmera és opcional.",
        },
        megaphoneSetup: {
            title: "Configura el megàfon",
            open: "Vols adreçar-te a tothom alhora, per a una reunió general o un esdeveniment? Fes clic aquí per configurar el megàfon.",
            enable: "Activa el megàfon.",
            scope: "Tria qui sent una emissió: les persones d'aquesta sala, o de totes les sales del món.",
            rights: "Tria qui pot emetre en directe. Si ho deixes buit, tothom pot: afegeix una etiqueta, **admin** per exemple, per reservar-ho a qui la tingui. Després desa: **{goLive}** apareix al seu menú **{menu}**.",
        },
        recordingSettings: {
            title: "Tria qui pot enregistrar",
            open: "Fes clic aquí per triar qui pot enregistrar les converses d'aquesta sala.",
            rights: "Ara per ara, qualsevol persona connectada pot enregistrar una conversa. Afegeix una etiqueta, **admin** per exemple, per reservar l'enregistrament a qui la tingui, i després desa.",
        },
    },
    app: {
        allSettings: "Fes clic a **{settings}**.",
        awayMode: {
            title: "Continua visible des d'una altra finestra",
            open: "Mentre eres en una altra finestra, la teva càmera estava apagada: és el mode no present. Obre aquest menú per canviar-ho.",
            camera: "Activa això: la càmera es queda encesa quan canvies a una altra finestra, i qui passa et continua veient.",
        },
        notifications: {
            title: "Assabenta't quan algú t'escriu",
            open: "Han arribat missatges mentre eres en una altra finestra. Obre aquest menú per rebre un avís la propera vegada.",
            switch: "Activa això i després permet les notificacions al navegador: sabràs quan algú t'escriu o ve a parlar amb tu, fins i tot en una altra pestanya.",
        },
        desktop: {
            title: "Aconsegueix l’aplicació d’escriptori",
            text: "WorkAdventure té la seva pròpia aplicació per al teu ordinador. Una minifinestra manté els teus companys a la vista mentre treballes en altres aplicacions, pots fer anotacions a les teves pantalles compartides i es pot iniciar amb l’ordinador.\n\n[Baixa l’aplicació d’escriptori]({url})",
        },
        blockAmbient: {
            title: "El so d'aquest lloc",
            volume: "Aquest lloc reprodueix música o so. Abaixa'l aquí, o fes clic a l'altaveu per silenciar-lo. Per no sentir mai sons ambientals ni música, activa **{block}** a **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
