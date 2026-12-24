import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "Welkom bij {worldName}! 🚀",
        description:
            "Maak je klaar om een virtuele wereld te verkennen waar je kunt bewegen, chatten met anderen en in realtime samenwerken. Laten we een snelle rondleiding maken om je op weg te helpen!",
    },
    movement: {
        title: "Bewegen",
        descriptionDesktop:
            "Gebruik de pijltjestoetsen of WASD om je personage te bewegen. Je kunt ook rechtsklikken om te bewegen. Probeer nu te bewegen!",
        descriptionTouch: "Tik op de kaart om erheen te lopen en sleep om rond te kijken. Probeer nu te bewegen!",
        next: "Volgende",
    },
    communication: {
        title: "Communicatiebellen",
        description:
            "Wanneer je dicht bij andere spelers komt, kom je automatisch in een communicatiebel. Je kunt chatten met anderen in dezelfde bel!",
    },
    lockBubble: {
        title: "Je gesprek vergrendelen",
        description:
            "Klik op de vergrendelknop om te voorkomen dat anderen zich bij je communicatiebel voegen. Dit is handig voor privégesprekken!",
    },
    screenSharing: {
        title: "Je scherm delen",
        description: "Deel je scherm met anderen in je communicatiebel. Perfect voor presentaties en samenwerking!",
    },
    pictureInPicture: {
        title: "Picture in Picture",
        description:
            "Gebruik de Picture in Picture-modus om videogesprekken zichtbaar te houden terwijl je op de kaart navigeert. Geweldig voor multitasking!",
    },
    complete: {
        title: "Je bent klaar! 🎉",
        description:
            "Je hebt de basis van {worldName} geleerd! Voel je vrij om te verkennen, nieuwe mensen te ontmoeten en plezier te hebben. Je kunt altijd hulp openen via het menu als je het nodig hebt.",
    },
    tips: {
        label: "Tip",
        next: "Volgende",
        previous: "Vorige",
        gotIt: "Begrepen",
        close: "Sluiten",
        stopShowing: "Geen tips meer tonen",
        restartTutorial: "Tutorial opnieuw starten",
        showMe: "Laat zien",
        notNow: "Niet nu",
    },
    help: {
        inConversation: "Tijdens een gesprek",
        inScreenShare: "Tijdens het delen van een scherm",
        inMapEditor: "In de kaarteditor",
        inUserList: "In de gebruikerslijst",
        inChat: "In de chat",
        inWokaMenu: "Als je op iemand op de kaart klikt",
        inMeetingBar: "In de balk van de desktop-app, terwijl je je scherm deelt",
        notHere: "Hier nu niet beschikbaar",
        remindMe: "Herinner me",
        showTips: "Tips automatisch tonen",
        groups: {
            world: "Deze wereld",
            tutorial: "Eerste bezoek",
            announcement: "Nieuw",
            conversation: "Gesprekken",
            chat: "Chat",
            presence: "Status en expressie",
            mapEditor: "Kaarteditor",
            navigation: "Mensen en plekken vinden",
            worldAdmin: "Hulpmiddelen voor wereldbeheer",
            app: "App en instellingen",
        },
        unseen: "{count} nieuw",
    },
    releaseNotes: {
        title: "Nieuw in WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Meubels plaatsen met de kaarteditor",
        openMenu: {
            title: "Maak deze plek de jouwe",
            text: "Je kunt deze kaart aanpassen. Open het menu **{menu}** om te beginnen.",
        },
        openEditor: "Klik op **{editor}**.",
        placeObject: {
            title: "Meubels plaatsen",
            text: "Kies een object uit deze lijst en klik dan op de kaart om het te plaatsen.",
            move: "Om rond te kijken, sleep je de kaart met de middelste muisknop, of houd je <kbd>{space}</kbd> ingedrukt terwijl je klikt en sleept.",
        },
    },
    conversation: {
        background: {
            title: "Verberg wat er achter je is",
            open: "Klik op deze pijl om je camera-instellingen te openen.",
            text: "Klik op **{background}** om je achtergrond te vervagen of te vervangen door een afbeelding.",
        },
        annotate: {
            title: "Teken op het gedeelde scherm",
            text: "Klik op het potlood om iets aan te wijzen of te tekenen. Iedereen in het gesprek ziet het live.",
        },
        desktopAnnotate: {
            title: "Teken op wat je deelt",
            text: "Klik op het potlood om iets aan te wijzen of op je scherm te tekenen: wie kijkt, ziet het live. Dit werkt op een heel scherm: deel je een venster, kies dan een scherm via **…** > **{switchShare}**.",
        },
        raiseHand: {
            title: "Vraag het woord",
            text: "Klik op deze knop om je hand op te steken zonder te onderbreken. Iedereen ziet wie er aan de beurt is.",
            audience: "Klik op deze knop om je hand op te steken. De spreker ziet het en kan je het woord geven.",
        },
        invite: {
            title: "Ontbreekt er iemand?",
            open: "Klik hier om te zien wie er in dit gesprek is.",
            text: "Klik op **{invite}** en kies iemand in de lijst. Zodra die persoon accepteert, komt die naar je toe.",
        },
        recording: {
            title: "Leg dit gesprek vast",
            text: "Klik op deze knop om het op te nemen. Iedereen krijgt te zien dat de opname is gestart.",
        },
        follow: {
            title: "Leid mensen rond",
            text: "Klik op deze knop of druk op {keys}. Wie accepteert, loopt met je mee.",
            textWithoutKey: "Klik op deze knop. Wie accepteert, loopt met je mee.",
        },
        resize: {
            title: "Maak de video's groter",
            text: "Sleep deze greep omlaag om de video's meer ruimte te geven.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Objecten kunnen meer",
            text: "Klik op een object op de kaart om er een link, een bestand of een geluid aan toe te voegen.",
        },
        upload: {
            title: "Je eigen afbeeldingen",
            text: "Zet je logo, een poster of een foto op de kaart: sleep hier een afbeelding naartoe, of klik om er een te kiezen.",
        },
        link: {
            title: "Open een website vanaf de kaart",
            text: "Klik hier om dit object of dit gebied een website of een document te laten openen: een gedeeld bord, een formulier, je intranet.",
        },
        file: {
            title: "Deel een document",
            text: "Klik hier om dit object of dit gebied een bestand te laten openen, zoals een pdf of een afbeelding.",
        },
        sound: {
            title: "Voeg een geluid toe",
            text: "Klik hier om een geluid of muziek af te spelen.",
        },
        searchable: {
            title: "Makkelijk te vinden",
            text: "Zet dit aan om dit object of dit gebied op naam vindbaar te maken in **{explore}**.",
        },
        areaTool: {
            title: "Maak plekken, niet alleen decor",
            text: "Klik hier, teken dan een gebied op de kaart en kies wat er gebeurt: een vergaderruimte, een bureau, een rustig hoekje…",
        },
        meetingRoom: {
            title: "Een vergaderruimte",
            open: "Klik hier om van dit gebied een vergaderruimte te maken: iedereen erin neemt deel aan dezelfde vergadering, waar ze ook staan.",
            name: "Geef de ruimte eventueel een naam. Mensen in twee verschillende gebieden met dezelfde ruimtenaam nemen deel aan dezelfde vergadering.",
            options: "Klik hier voor meer opties.",
            muted: "Handig in een grote vergaderruimte met veel deelnemers: wie binnenkomt, heeft de microfoon uit en onderbreekt de spreker niet.",
        },
        desk: {
            title: "Bureaus voor je team",
            open: "Klik hier om er een bureau van te maken dat iemand kan claimen. Als je een bureau hebt, wordt dat je startpunt.",
            claimMode:
                "**{dynamic}**: iedereen met de toegestane tags kan het claimen. **{static}**: jij kiest wie de eigenaar is.",
        },
        silent: {
            title: "Een stille zone",
            open: "In een stil gebied kan niemand een gesprek beginnen met wie erin staat: mensen komen hier om zich te concentreren.",
        },
        start: {
            title: "Waar mensen aankomen",
            open: "Klik hier om mensen in dit gebied te laten aankomen.",
            type: "**{default}**: mensen komen hier aan als ze de kaart openen. **{hash}**: alleen wie binnenkomt via een link die eindigt op **#** en de naam van dit gebied, een link die je deelt of de uitgang van een andere kaart.",
            name: "Dit is de naam na de **#**, en de naam die uitgangen van andere kaarten aanbieden. Maak hem uniek, zonder spaties.",
        },
        exit: {
            title: "Een deur naar een andere kaart",
            open: "Klik hier om mensen naar een andere kaart te brengen als ze binnenlopen.",
            map: "Kies de kaart waar ze naartoe gaan.",
            startArea: "Daarna waar ze aankomen: het standaard startgebied, of een van de startgebieden met een naam.",
        },
        tooltip: {
            title: "Een bericht bij binnenkomst",
            open: "Klik hier om informatie te tonen aan wie binnenloopt.",
            text: "Schrijf het hier. Kies hoe lang het in beeld blijft, of laat het staan.",
        },
        focusable: {
            title: "Het hele gebied in beeld",
            open: "Klik hier zodat het beeld inzoomt op het hele gebied als iemand binnenloopt: voor een toneel of een vergadertafel.",
            margin: "Laat wat ruimte rond het gebied, zodat ook de randen zichtbaar zijn.",
        },
        podium: {
            title: "Spreek een heel publiek toe",
            open: "Klik hier om er een podium van te maken: wie erop staat, spreekt iedereen in het bijbehorende publieksgebied toe.",
            name: "Geef het een naam. Klik daarna op de kaart op het gebied van het publiek, of teken het.",
            audience: "Klik hier om dit gebied het publiek te maken.",
            link: "Kies het podium in deze lijst: iedereen in dit gebied hoort dan wie erop staat.",
        },
        rights: {
            title: "Kies wie erin mag",
            open: "Klik hier om te kiezen wie dit gebied in mag, en wie het mag aanpassen.",
            edit: "**{edit}**: leden met een van deze tags kunnen in dit gebied objecten plaatsen, wijzigen of verwijderen, ook als ze normaal geen toegang tot de kaarteditor hebben.",
            access: "**{access}**: alleen leden met een van deze tags kunnen het gebied in. Laat het leeg om iedereen binnen te laten.",
        },
    },
    chat: {
        add: {
            title: "Deel meer dan woorden",
            open: "Klik hier om te zien wat je nog meer kunt delen.",
            text: "Stuur een bestand, start een peiling, of open een gedeeld document of whiteboard voor iedereen in deze discussie.",
            bubble: "Stuur een bestand, start een peiling, verzamel de vragen van de groep, of open een gedeeld document of whiteboard voor iedereen hier.",
        },
        invitation: {
            title: "Iemand wil met je chatten",
            text: "Deze persoon wil je een bericht sturen. Klik op **{accept}** om de berichten te lezen en te antwoorden: het gesprek blijft bewaard in je chat. Klik op ✕ om te weigeren.",
        },
        directMessage: {
            title: "Schrijf naar iedereen",
            userList:
                "Klik hier om een gesprek met deze persoon te beginnen. Anders dan de chat van een bel blijft het bewaard: jullie vinden het later allebei terug in de chat.",
            wokaMenu:
                "Klik op **{sendMessage}** om een gesprek met deze persoon te beginnen. Anders dan de chat van een bel blijft het bewaard: jullie vinden het later allebei terug in de chat.",
        },
        createRoom: {
            title: "Start een discussie",
            open: "Klik hier om een nieuwe discussie te starten.",
            text: "**{createRoom}** voor een onderwerp of een team: anders dan in de chat van een bel blijven de berichten bewaard. **{createFolder}** om discussies te groeperen.",
        },
        mute: {
            title: "Een drukke discussie?",
            open: "Een discussie stuurt je veel meldingen. Klik hier om die te openen.",
            panel: "Klik hier om de meldingen ervan uit te zetten.",
            text: "Klik op **{mute}**: de berichten blijven hier, zonder meldingen.",
        },
        inviteMembers: {
            title: "Haal mensen erbij",
            open: "Klik hier om te zien wie er in deze discussie zit.",
            text: "Klik op **{invite}** om mensen toe te voegen.",
        },
        phone: {
            title: "Je berichten op je telefoon",
            open: "Open de chatinstellingen.",
            advanced: "Klik op **{advanced}** om het adres van je chatserver te zien.",
            text: "Installeer Element op je telefoon en log daarna in op deze server. Bekijk de [volledige documentatie]({url}).",
        },
    },
    navigation: {
        openMenu: "Klik hier om het menu **{menu}** te openen.",
        talkTo: {
            title: "Ga bij iemand langs",
            open: "Klik op ⋯ naast iemands naam.",
            text: "**{talkTo}** brengt je naar die persoon. **{locate}** laat zien waar die is.",
        },
        invite: {
            title: "Vraag iemand om bij je te komen",
            open: "Klik op iemands naam om die persoon op de kaart te zien en het menu te openen.",
            text: "Klik op **{invite}**: die persoon krijgt een melding, en als die accepteert, komt die naar je toe.",
        },
        walkToDesk: {
            title: "Terug naar je bureau",
            text: "Klik op **{desk}** of druk op {keys} om van overal terug te gaan naar je bureau.",
            textWithoutKey: "Klik op **{desk}** om van overal terug te gaan naar je bureau.",
        },
        shareLink: {
            title: "Haal iemand naar je toe",
            open: "Klik op **{share}** om een link naar deze kaart te krijgen.",
            text: "Zet dit aan voordat je de link kopieert: wie hem opent, loopt meteen naar je toe.",
        },
        explorerSearch: {
            title: "Vind een plek",
            open: "Klik hier om deze kaart te verkennen.",
            text: "Typ de naam van een ruimte of een object om het op de kaart te vinden.",
        },
    },
    presence: {
        status: {
            title: "Even concentreren?",
            open: "Open dit menu om je status te wijzigen.",
            text: "Klik op **{doNotDisturb}**. Niemand kan nu nog een gesprek met je beginnen!",
        },
        sayThink: {
            title: "Iets zeggen of denken",
            open: "Klik op deze knop om een bericht boven je Woka te schrijven.",
            say: {
                title: "Zeg iets zonder microfoon",
                text: "Klik op **{say}**, of druk op <kbd>{enter}</kbd>, en typ. Iedereen die je Woka ziet, kan het lezen.",
            },
            think: {
                title: "Laat een gedachte achter",
                text: "Klik op **{think}**, of druk op <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Een gedachte blijft boven je hoofd tot je beweegt.",
            },
        },
        emotes: {
            title: "Reageer met een emote",
            open: "Klik op deze knop om je emotes te zien.",
            pick: "Kies een emote om te reageren. De toetsen <kbd>{first}</kbd> tot en met <kbd>{last}</kbd> doen hetzelfde.",
            edit: "Klik op **{edit}** om een andere emote te kiezen.",
        },
        companion: {
            title: "Neem een metgezel mee",
            open: "Hou je van katten en honden? Open dit menu om een huisdier te kiezen.",
            text: "Klik op **{companion}** en kies de jouwe. Hij volgt je Woka overal.",
        },
        woka: {
            title: "Verander je uiterlijk",
            open: "Het uiterlijk van je Woka ligt niet vast. Open dit menu om het te veranderen.",
            text: "Klik op **{woka}** wanneer je er anders uit wilt zien.",
        },
    },
    worldAdmin: {
        openTab: "Open de instellingen **{tab}**.",
        announcement: {
            title: "Een aankondiging versturen",
            open: "Schrijf iedereen tegelijk: klik hier om een aankondiging te versturen.",
            audience: "Kies wie hem ontvangt: de mensen in deze ruimte, of alle ruimtes van de wereld.",
            place: "Wil je mensen samenbrengen? Kies een gebied met een naam: de aankondiging krijgt een knop die hen erheen brengt.",
        },
        goLive: {
            title: "Spreek iedereen toe",
            open: "Klik hier om met de megafoon iedereen tegelijk toe te spreken, waar ze ook zijn op de kaart.",
            start: "Ga live wanneer je klaar bent: iedereen onder **{whoHears}** ziet en hoort je. Een microfoon is genoeg, de camera is optioneel.",
        },
        megaphoneSetup: {
            title: "De megafoon instellen",
            open: "Wil je iedereen tegelijk toespreken, voor een town hall of een evenement? Klik hier om de megafoon in te stellen.",
            enable: "Zet de megafoon aan.",
            scope: "Kies wie een livestream hoort: de mensen in deze ruimte, of in alle ruimtes van de wereld.",
            rights: "Kies wie live mag gaan. Laat je het leeg, dan mag iedereen het: voeg een tag toe, bijvoorbeeld **admin**, om het voor hen te houden. Sla daarna op: **{goLive}** verschijnt in hun menu **{menu}**.",
        },
        recordingSettings: {
            title: "Kies wie mag opnemen",
            open: "Klik hier om te kiezen wie gesprekken in deze ruimte mag opnemen.",
            rights: "Op dit moment kan iedereen die is ingelogd een gesprek opnemen. Voeg een tag toe, bijvoorbeeld **admin**, om opnemen voor hen te houden, en sla daarna op.",
        },
    },
    app: {
        allSettings: "Klik op **{settings}**.",
        awayMode: {
            title: "Blijf zichtbaar vanuit een ander venster",
            open: "Terwijl je in een ander venster was, stond je camera uit: dat is de afwezigheidsmodus. Open dit menu om dat te veranderen.",
            camera: "Zet dit aan: je camera blijft aan als je naar een ander venster gaat, en mensen die langslopen zien je nog steeds.",
        },
        notifications: {
            title: "Weet wanneer iemand je schrijft",
            open: "Er kwamen berichten binnen terwijl je in een ander venster was. Open dit menu om de volgende keer een melding te krijgen.",
            switch: "Zet dit aan en sta daarna meldingen toe in je browser: je weet dan wanneer iemand je schrijft of met je komt praten, ook in een ander tabblad.",
        },
        desktop: {
            title: "Haal de desktop-app",
            text: "WorkAdventure heeft een eigen app voor je computer. Een minivenster houdt je collega’s in beeld terwijl je in andere apps werkt, je kunt aantekeningen maken op je gedeelde schermen en de app kan met je computer opstarten.\n\n[Desktop-app downloaden]({url})",
        },
        blockAmbient: {
            title: "Het geluid van deze plek",
            volume: "Deze plek speelt muziek of geluid af. Zet het hier zachter, of klik op de luidspreker om het te dempen. Wil je nooit omgevingsgeluiden en muziek horen? Zet **{block}** aan in **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
