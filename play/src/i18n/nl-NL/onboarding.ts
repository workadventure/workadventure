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
        inMapEditor: "In de kaarteditor",
        inUserList: "In de gebruikerslijst",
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
} satisfies Translation["onboarding"];
