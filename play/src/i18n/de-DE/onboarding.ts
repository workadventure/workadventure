import type { Translation } from "../i18n-types";

export default {
    welcome: {
        title: "Willkommen bei {worldName}! 🚀",
        description:
            "Bereiten Sie sich darauf vor, eine virtuelle Welt zu erkunden, in der Sie sich bewegen, mit anderen chatten und in Echtzeit zusammenarbeiten können. Machen wir eine kurze Tour, um Ihnen den Einstieg zu erleichtern!",
    },
    movement: {
        title: "Bewegen",
        descriptionDesktop:
            "Verwenden Sie die Pfeiltasten oder WASD, um Ihren Charakter zu bewegen. Sie können auch mit Rechtsklick bewegen. Versuchen Sie jetzt, sich zu bewegen!",
        descriptionTouch:
            "Tippen Sie auf die Karte, um dorthin zu gehen, und ziehen Sie, um sich umzusehen. Versuchen Sie jetzt, sich zu bewegen!",
        next: "Weiter",
    },
    communication: {
        title: "Kommunikationsblasen",
        description:
            "Wenn Sie sich anderen Spielern nähern, treten Sie automatisch in eine Kommunikationsblase ein. Sie können mit anderen in derselben Blase chatten!",
    },
    lockBubble: {
        title: "Ihre Unterhaltung sperren",
        description:
            "Klicken Sie auf die Sperrtaste, um zu verhindern, dass andere Ihrer Kommunikationsblase beitreten. Das ist nützlich für private Diskussionen!",
    },
    screenSharing: {
        title: "Ihren Bildschirm teilen",
        description:
            "Teilen Sie Ihren Bildschirm mit anderen in Ihrer Kommunikationsblase. Perfekt für Präsentationen und Zusammenarbeit!",
    },
    pictureInPicture: {
        title: "Bild-im-Bild",
        description:
            "Verwenden Sie den Bild-im-Bild-Modus, um Videoanrufe sichtbar zu halten, während Sie auf der Karte navigieren. Großartig für Multitasking!",
    },
    complete: {
        title: "Sie sind bereit! 🎉",
        description:
            "Sie haben die Grundlagen von {worldName} gelernt! Erkunden Sie gerne, treffen Sie neue Leute und haben Sie Spaß. Sie können jederzeit über das Menü auf Hilfe zugreifen, wenn Sie sie benötigen.",
    },
    tips: {
        label: "Tipp",
        next: "Weiter",
        previous: "Zurück",
        gotIt: "Verstanden",
        close: "Schließen",
        stopShowing: "Keine Tipps mehr anzeigen",
        restartTutorial: "Tutorial neu starten",
        showMe: "Zeigen Sie es mir",
        notNow: "Nicht jetzt",
    },
    help: {
        inConversation: "Während eines Gesprächs",
        inScreenShare: "Während einer Bildschirmfreigabe",
        inMapEditor: "Im Karteneditor",
        inUserList: "In der Benutzerliste",
        inChat: "Im Chat",
        inWokaMenu: "Wenn Sie auf der Karte auf jemanden klicken",
        inMeetingBar: "In der Leiste der Desktop-App, während du deinen Bildschirm teilst",
        notHere: "Hier gerade nicht verfügbar",
        remindMe: "Erinnern",
        showTips: "Tipps automatisch anzeigen",
        groups: {
            world: "Diese Welt",
            tutorial: "Erster Besuch",
            announcement: "Neuigkeiten",
            conversation: "Unterhaltungen",
            chat: "Chat",
            presence: "Status und Ausdruck",
            mapEditor: "Karteneditor",
            navigation: "Personen und Orte finden",
            worldAdmin: "Werkzeuge der Weltverwaltung",
            app: "App und Einstellungen",
        },
        unseen: "{count} neu",
    },
    releaseNotes: {
        title: "Neu in WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Möbel mit dem Karteneditor platzieren",
        openMenu: {
            title: "Gestalten Sie diesen Ort",
            text: "Sie können diese Karte bearbeiten. Öffnen Sie das Menü **{menu}**, um zu beginnen.",
        },
        openEditor: "Klicken Sie auf **{editor}**.",
        placeObject: {
            title: "Möbel platzieren",
            text: "Wählen Sie ein Objekt aus dieser Liste und klicken Sie dann auf die Karte, um es zu platzieren.",
            move: "Um sich auf der Karte umzusehen, ziehen Sie sie mit der mittleren Maustaste, oder halten Sie <kbd>{space}</kbd> gedrückt, während Sie klicken und ziehen.",
        },
    },
    conversation: {
        background: {
            title: "Verbergen Sie, was hinter Ihnen ist",
            open: "Klicken Sie auf diesen Pfeil, um Ihre Kameraeinstellungen zu öffnen.",
            text: "Klicken Sie auf **{background}**, um Ihren Hintergrund unscharf zu machen oder durch ein Bild zu ersetzen.",
        },
        annotate: {
            title: "Auf dem geteilten Bildschirm zeichnen",
            text: "Klicken Sie auf den Stift, um auf etwas zu zeigen oder zu zeichnen. Alle im Gespräch sehen es live.",
        },
        desktopAnnotate: {
            title: "Auf deiner Freigabe zeichnen",
            text: "Klicke auf den Stift, um auf etwas zu zeigen oder auf deinem Bildschirm zu zeichnen: Die Zuschauer sehen es live. Das funktioniert auf einem ganzen Bildschirm: Wenn du ein Fenster teilst, wähle einen Bildschirm unter **…** > **{switchShare}**.",
        },
        raiseHand: {
            title: "Ums Wort bitten",
            text: "Klicken Sie auf diese Schaltfläche, um die Hand zu heben, ohne jemanden zu unterbrechen. Alle sehen, wer als Nächstes dran ist.",
            audience:
                "Klicken Sie auf diese Schaltfläche, um die Hand zu heben. Die sprechende Person sieht es und kann Ihnen das Wort erteilen.",
        },
        invite: {
            title: "Fehlt noch jemand?",
            open: "Klicken Sie hier, um zu sehen, wer an diesem Gespräch teilnimmt.",
            text: "Klicken Sie auf **{invite}** und wählen Sie jemanden aus der Liste. Nimmt die Person an, kommt sie zu Ihnen.",
        },
        recording: {
            title: "Dieses Gespräch festhalten",
            text: "Klicken Sie auf diese Schaltfläche, um es aufzunehmen. Alle erfahren, dass die Aufnahme begonnen hat.",
        },
        follow: {
            title: "Andere herumführen",
            text: "Klicken Sie auf diese Schaltfläche oder drücken Sie {keys}. Wer zustimmt, läuft mit Ihnen mit.",
            textWithoutKey: "Klicken Sie auf diese Schaltfläche. Wer zustimmt, läuft mit Ihnen mit.",
        },
        resize: {
            title: "Videos vergrößern",
            text: "Ziehen Sie diesen Griff nach unten, um den Videos mehr Platz zu geben.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Objekte können mehr",
            text: "Klicken Sie auf ein Objekt auf der Karte, um ihm einen Link, eine Datei oder einen Ton hinzuzufügen.",
        },
        upload: {
            title: "Ihre eigenen Bilder",
            text: "Bringen Sie Ihr Logo, ein Plakat oder ein Foto auf die Karte: Ziehen Sie ein Bild hierher, oder klicken Sie, um eines auszuwählen.",
        },
        link: {
            title: "Eine Website von der Karte aus öffnen",
            text: "Klicken Sie hier, damit dieses Objekt oder diese Fläche eine Website oder ein Dokument öffnet: ein gemeinsames Board, ein Formular, Ihr Intranet.",
        },
        file: {
            title: "Ein Dokument teilen",
            text: "Klicken Sie hier, damit dieses Objekt oder diese Fläche eine Datei öffnet, zum Beispiel ein PDF oder ein Bild.",
        },
        sound: {
            title: "Einen Ton hinzufügen",
            text: "Klicken Sie hier, um einen Ton oder Musik abzuspielen.",
        },
        searchable: {
            title: "Leicht zu finden",
            text: "Schalten Sie dies ein, damit man dieses Objekt oder diese Fläche in **{explore}** über den Namen findet.",
        },
        areaTool: {
            title: "Orte gestalten, nicht nur dekorieren",
            text: "Klicken Sie hier, zeichnen Sie dann eine Fläche auf der Karte und wählen Sie, was darin passiert: ein Besprechungsraum, ein Schreibtisch, eine ruhige Ecke…",
        },
        meetingRoom: {
            title: "Ein Besprechungsraum",
            open: "Klicken Sie hier, um diese Fläche zu einem Besprechungsraum zu machen: Alle darin nehmen an derselben Besprechung teil, egal wo sie stehen.",
            name: "Geben Sie dem Raum optional einen Namen. Personen in zwei verschiedenen Flächen mit demselben Raumnamen nehmen an derselben Besprechung teil.",
            options: "Klicken Sie hier für weitere Optionen.",
            muted: "Nützlich in einem großen Besprechungsraum mit vielen Teilnehmenden: Wer hinzukommt, hat das Mikrofon aus und unterbricht die sprechende Person nicht.",
        },
        desk: {
            title: "Schreibtische für Ihr Team",
            open: "Klicken Sie hier, um daraus einen Schreibtisch zu machen, den jemand besitzen kann. Wer einen Schreibtisch besitzt, startet dort auf der Karte.",
            claimMode:
                "**{dynamic}**: Jede Person mit den erlaubten Tags kann ihn für sich beanspruchen. **{static}**: Sie legen fest, wem er gehört.",
        },
        silent: {
            title: "Eine ruhige Zone",
            open: "In einer stummen Fläche kann niemand ein Gespräch mit den Personen darin beginnen: Man kommt hierher, um sich zu konzentrieren.",
        },
        start: {
            title: "Wo man ankommt",
            open: "Klicken Sie hier, damit Personen in dieser Fläche ankommen.",
            type: "**{default}**: Man kommt hier an, wenn man die Karte öffnet. **{hash}**: Nur wer über einen Link kommt, der mit **#** und dem Namen dieser Fläche endet, etwa einen geteilten Link oder den Ausgang einer anderen Karte.",
            name: "Das ist der Name nach dem **#**, und der Name, den Ausgänge anderer Karten anbieten. Wählen Sie einen eindeutigen Namen ohne Leerzeichen.",
        },
        exit: {
            title: "Eine Tür zu einer anderen Karte",
            open: "Klicken Sie hier, um Personen beim Betreten auf eine andere Karte zu bringen.",
            map: "Wählen Sie die Karte, auf die sie gelangen.",
            startArea:
                "Dann, wo sie dort ankommen: in der Standard-Startfläche oder in einer ihrer benannten Startflächen.",
        },
        tooltip: {
            title: "Eine Nachricht beim Betreten",
            open: "Klicken Sie hier, um Personen beim Betreten eine Information anzuzeigen.",
            text: "Schreiben Sie sie hier. Wählen Sie, wie lange sie angezeigt wird, oder lassen Sie sie stehen.",
        },
        focusable: {
            title: "Die ganze Fläche ins Bild",
            open: "Klicken Sie hier, damit die Ansicht auf die ganze Fläche zoomt, wenn jemand sie betritt: für eine Bühne oder einen Besprechungstisch.",
            margin: "Lassen Sie etwas Abstand um die Fläche, damit auch ihre Ränder sichtbar sind.",
        },
        podium: {
            title: "Zu einem ganzen Publikum sprechen",
            open: "Klicken Sie hier, um daraus ein Podium zu machen: Wer darauf steht, spricht zu allen in der zugehörigen Publikumsfläche.",
            name: "Geben Sie ihm einen Namen. Klicken Sie dann auf der Karte auf die Fläche seines Publikums, oder zeichnen Sie sie.",
            audience: "Klicken Sie hier, um diese Fläche zum Publikum zu machen.",
            link: "Wählen Sie in dieser Liste das Podium: Alle in dieser Fläche hören dann, wer darauf steht.",
        },
        rights: {
            title: "Wählen Sie, wer hineindarf",
            open: "Klicken Sie hier, um zu wählen, wer diese Fläche betreten und wer sie ändern darf.",
            edit: "**{edit}**: Mitglieder mit einem dieser Tags können in dieser Fläche Objekte platzieren, ändern oder entfernen, auch wenn sie sonst keinen Zugriff auf den Karteneditor haben.",
            access: "**{access}**: Nur Mitglieder mit einem dieser Tags können die Fläche betreten. Leer lassen, um alle hereinzulassen.",
        },
    },
    chat: {
        add: {
            title: "Mehr als Worte teilen",
            open: "Klicken Sie hier, um zu sehen, was Sie sonst noch teilen können.",
            text: "Senden Sie eine Datei, starten Sie eine Umfrage oder öffnen Sie ein gemeinsames Dokument oder Whiteboard für alle in dieser Diskussion.",
            bubble: "Senden Sie eine Datei, starten Sie eine Umfrage, sammeln Sie die Fragen der Gruppe oder öffnen Sie ein gemeinsames Dokument oder Whiteboard für alle hier.",
        },
        invitation: {
            title: "Jemand möchte mit Ihnen chatten",
            text: "Diese Person möchte Ihnen schreiben. Klicken Sie auf **{accept}**, um ihre Nachrichten zu lesen und zu antworten: Die Unterhaltung bleibt in Ihrem Chat erhalten. Klicken Sie auf ✕, um abzulehnen.",
        },
        directMessage: {
            title: "Schreiben Sie jedem",
            userList:
                "Klicken Sie hier, um eine Unterhaltung mit dieser Person zu beginnen. Anders als der Chat einer Blase bleibt sie erhalten: Sie beide finden sie später im Chat wieder.",
            wokaMenu:
                "Klicken Sie auf **{sendMessage}**, um eine Unterhaltung mit dieser Person zu beginnen. Anders als der Chat einer Blase bleibt sie erhalten: Sie beide finden sie später im Chat wieder.",
        },
        createRoom: {
            title: "Eine Diskussion starten",
            open: "Klicken Sie hier, um eine neue Diskussion zu starten.",
            text: "**{createRoom}** für ein Thema oder ein Team: Anders als im Chat einer Blase bleiben die Nachrichten erhalten. **{createFolder}**, um Diskussionen zu gruppieren.",
        },
        mute: {
            title: "Eine lebhafte Diskussion?",
            open: "Eine Diskussion benachrichtigt Sie sehr oft. Klicken Sie hier, um sie zu öffnen.",
            panel: "Klicken Sie hier, um ihre Benachrichtigungen auszuschalten.",
            text: "Klicken Sie auf **{mute}**: Die Nachrichten bleiben hier, ohne Benachrichtigungen.",
        },
        inviteMembers: {
            title: "Holen Sie Leute dazu",
            open: "Klicken Sie hier, um zu sehen, wer an dieser Diskussion teilnimmt.",
            text: "Klicken Sie auf **{invite}**, um Personen hinzuzufügen.",
        },
        phone: {
            title: "Ihre Nachrichten auf dem Telefon",
            open: "Öffnen Sie die Chat-Einstellungen.",
            advanced: "Klicken Sie auf **{advanced}**, um die Adresse Ihres Chat-Servers zu sehen.",
            text: "Installieren Sie Element auf Ihrem Telefon und melden Sie sich dann bei diesem Server an. Siehe die [vollständige Dokumentation]({url}).",
        },
    },
    navigation: {
        openMenu: "Klicken Sie hier, um das Menü **{menu}** zu öffnen.",
        talkTo: {
            title: "Jemanden besuchen",
            open: "Klicken Sie auf ⋯ neben dem Namen einer Person.",
            text: "**{talkTo}** bringt Sie direkt zu ihr. **{locate}** zeigt Ihnen, wo sie ist.",
        },
        invite: {
            title: "Jemanden zu sich bitten",
            open: "Klicken Sie auf den Namen einer Person, um sie auf der Karte zu sehen und ihr Menü zu öffnen.",
            text: "Klicken Sie auf **{invite}**: Die Person erhält eine Benachrichtigung und kommt zu Ihnen, wenn sie annimmt.",
        },
        walkToDesk: {
            title: "Zurück an Ihren Schreibtisch",
            text: "Klicken Sie auf **{desk}** oder drücken Sie {keys}, um von überall an Ihren Schreibtisch zurückzukehren.",
            textWithoutKey: "Klicken Sie auf **{desk}**, um von überall an Ihren Schreibtisch zurückzukehren.",
        },
        shareLink: {
            title: "Jemanden zu sich holen",
            open: "Klicken Sie auf **{share}**, um einen Link zu dieser Karte zu erhalten.",
            text: "Schalten Sie das ein, bevor Sie den Link kopieren: Wer ihn öffnet, läuft direkt zu Ihnen.",
        },
        explorerSearch: {
            title: "Einen Ort finden",
            open: "Klicken Sie hier, um diese Karte zu erkunden.",
            text: "Geben Sie den Namen eines Raums oder eines Objekts ein, um es auf der Karte zu finden.",
        },
    },
    presence: {
        status: {
            title: "Sie müssen sich konzentrieren?",
            open: "Öffnen Sie dieses Menü, um Ihren Status zu ändern.",
            text: "Klicken Sie auf **{doNotDisturb}**. Dann kann niemand mehr ein Gespräch mit Ihnen beginnen!",
        },
        sayThink: {
            title: "Etwas sagen oder denken",
            open: "Klicken Sie auf diese Schaltfläche, um eine Nachricht über Ihrem Woka zu schreiben.",
            say: {
                title: "Sagen Sie etwas ohne Mikrofon",
                text: "Klicken Sie auf **{say}** oder drücken Sie <kbd>{enter}</kbd> und schreiben Sie. Alle, die Ihren Woka sehen, können es lesen.",
            },
            think: {
                title: "Hinterlassen Sie einen Gedanken",
                text: "Klicken Sie auf **{think}** oder drücken Sie <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. Ein Gedanke bleibt über Ihrem Kopf, bis Sie sich bewegen.",
            },
        },
        emotes: {
            title: "Reagieren Sie mit einem Emote",
            open: "Klicken Sie auf diese Schaltfläche, um Ihre Emotes zu sehen.",
            pick: "Wählen Sie ein Emote, um zu reagieren. Die Tasten <kbd>{first}</kbd> bis <kbd>{last}</kbd> bewirken dasselbe.",
            edit: "Klicken Sie auf **{edit}**, um ein beliebiges anderes Emote auszuwählen.",
        },
        companion: {
            title: "Nehmen Sie einen Begleiter mit",
            open: "Sie mögen Katzen und Hunde? Öffnen Sie dieses Menü, um ein Haustier auszuwählen.",
            text: "Klicken Sie auf **{companion}** und wählen Sie Ihren Begleiter. Er folgt Ihrem Woka überallhin.",
        },
        woka: {
            title: "Ändern Sie Ihr Aussehen",
            open: "Das Aussehen Ihres Woka ist nicht endgültig. Öffnen Sie dieses Menü, um es zu ändern.",
            text: "Klicken Sie auf **{woka}**, wann immer Sie anders aussehen möchten.",
        },
    },
    worldAdmin: {
        openTab: "Öffnen Sie die Einstellungen **{tab}**.",
        announcement: {
            title: "Eine Ankündigung senden",
            open: "Schreiben Sie allen auf einmal: Klicken Sie hier, um eine Ankündigung zu senden.",
            audience: "Wählen Sie, wer sie erhält: die Personen in diesem Raum oder alle Räume der Welt.",
            place: "Um Leute zusammenzubringen, wählen Sie eine benannte Fläche: Die Ankündigung bekommt einen Button, der sie dorthin führt.",
        },
        goLive: {
            title: "Zu allen sprechen",
            open: "Klicken Sie hier, um mit dem Megaphon zu allen auf einmal zu sprechen, wo auch immer sie auf der Karte sind.",
            start: "Gehen Sie live, wenn Sie bereit sind: Alle unter **{whoHears}** sehen und hören Sie. Ein Mikrofon genügt, die Kamera ist optional.",
        },
        megaphoneSetup: {
            title: "Das Megaphon einrichten",
            open: "Möchten Sie alle auf einmal ansprechen, für eine Betriebsversammlung oder ein Event? Klicken Sie hier, um das Megaphon einzurichten.",
            enable: "Schalten Sie das Megaphon ein.",
            scope: "Wählen Sie, wer eine Liveübertragung hört: die Personen in diesem Raum oder in allen Räumen der Welt.",
            rights: "Wählen Sie, wer live gehen darf. Leer gelassen darf es jeder: Fügen Sie einen Tag hinzu, zum Beispiel **admin**, um es diesen Personen vorzubehalten. Speichern Sie dann: **{goLive}** erscheint in deren Menü **{menu}**.",
        },
        recordingSettings: {
            title: "Wählen Sie, wer aufnehmen darf",
            open: "Klicken Sie hier, um zu wählen, wer Gespräche in diesem Raum aufnehmen darf.",
            rights: "Derzeit kann jede angemeldete Person ein Gespräch aufnehmen. Fügen Sie einen Tag hinzu, zum Beispiel **admin**, um Aufnahmen diesen Personen vorzubehalten, und speichern Sie dann.",
        },
    },
    app: {
        allSettings: "Klicken Sie auf **{settings}**.",
        awayMode: {
            title: "Bleiben Sie in einem anderen Fenster sichtbar",
            open: "Während Sie in einem anderen Fenster waren, war Ihre Kamera aus: Das ist der Abwesenheitsmodus. Öffnen Sie dieses Menü, um das zu ändern.",
            camera: "Schalten Sie das ein: Ihre Kamera bleibt an, wenn Sie in ein anderes Fenster wechseln, und Leute, die vorbeikommen, sehen Sie weiterhin.",
        },
        notifications: {
            title: "Wissen, wann Ihnen jemand schreibt",
            open: "Während Sie in einem anderen Fenster waren, sind Nachrichten eingegangen. Öffnen Sie dieses Menü, um beim nächsten Mal benachrichtigt zu werden.",
            switch: "Schalten Sie das ein und erlauben Sie dann Benachrichtigungen in Ihrem Browser: Sie erfahren, wenn Ihnen jemand schreibt oder mit Ihnen sprechen möchte, auch in einem anderen Tab.",
        },
        desktop: {
            title: "Holen Sie sich die Desktop-App",
            text: "WorkAdventure hat eine eigene App für Ihren Computer. Ein Mini-Fenster behält Ihre Kolleginnen und Kollegen im Blick, während Sie in anderen Apps arbeiten, Sie können Ihre geteilten Bildschirme mit Anmerkungen versehen, und die App kann mit Ihrem Computer starten.\n\n[Desktop-App herunterladen]({url})",
        },
        blockAmbient: {
            title: "Der Klang dieses Ortes",
            volume: "Dieser Ort spielt Musik oder Geräusche ab. Machen Sie es hier leiser oder klicken Sie auf den Lautsprecher, um es stummzuschalten. Um nie Umgebungsgeräusche und Musik zu hören, aktivieren Sie **{block}** unter **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
