import type { NativeStrings } from "./en";

const de: NativeStrings = {
    "landing.heading": "Ihr Arbeitsplatz, nur eine E-Mail entfernt.",
    "landing.intro":
        "Melden Sie sich mit Ihrer geschäftlichen E-Mail-Adresse an, um Ihre Welten zu finden, oder öffnen Sie einen Raum über seinen Link. Der Raum, in dem Sie zuletzt waren, wird beim nächsten Mal automatisch wieder geöffnet.",
    "landing.recentRooms": "Zuletzt besuchte Räume",
    "landing.emailTitle": "Mit Ihrer E-Mail-Adresse anmelden",
    "landing.emailHint": "Wir finden die Welten, denen Sie angehören, und melden Sie an.",
    "landing.emailLabel": "Ihre geschäftliche E-Mail-Adresse",
    "landing.continue": "Weiter",
    "landing.searching": "Suche läuft…",
    "landing.emailInvalid": "Bitte geben Sie eine gültige E-Mail-Adresse ein.",
    "landing.yourWorlds": "Ihre Welten",
    "landing.useAnotherEmail": "Andere E-Mail-Adresse verwenden",
    "landing.signIn": "Anmelden",
    "landing.signingIn": "Anmeldung läuft…",
    "landing.noWorldFound": "Keine Welt für {email} gefunden",
    "landing.noWorldHint":
        "Prüfen Sie die Adresse oder bitten Sie Ihren Administrator, Sie einzuladen. Sie können auch eine Welt für Ihr Team erstellen.",
    "landing.lookupFailed":
        "Die Suche nach Ihren Welten ist fehlgeschlagen. Fügen Sie stattdessen den Link zu einem Raum ein.",
    "landing.lookupThrottled": "Zu viele Suchanfragen. Bitte warten Sie eine Minute und versuchen Sie es erneut.",
    "landing.joinTitle": "Link zu einem Raum öffnen",
    "landing.joinHint": "Fügen Sie den vollständigen Link aus Ihrer Einladung oder Ihrem Browser ein.",
    "landing.urlLabel": "Link zum Raum",
    "landing.open": "Öffnen",
    "landing.or": "oder",
    "landing.newHere": "Neu bei WorkAdventure?",
    "landing.createWorld": "Welt erstellen",
    "landing.explore": "Entdecken",
    "landing.opening": "Wird geöffnet…",
    "landing.pinRoom": "Raum anheften",
    "landing.unpinRoom": "Raum lösen",
    "landing.urlRequired": "Bitte geben Sie den Link zu einem Raum ein.",
    "landing.urlInvalid":
        "Dieser Link ist ungültig. Kopieren Sie den vollständigen Link zum Raum aus Ihrer Einladung oder Ihrem Browser.",
    "landing.urlProtocol": "Der Link muss mit https:// oder http:// beginnen.",
    "landing.urlHost":
        "Dieser Link ist unvollständig oder enthält einen Benutzernamen oder ein Passwort. Kopieren Sie den Link zum Raum aus Ihrer Einladung.",
    "landing.urlNotAllowed":
        "Diese Adresse liegt auf keinem WorkAdventure-Server, den die App kennt. Prüfen Sie den Link oder fragen Sie Ihren Administrator.",
    "landing.unreachable":
        "{host} ist nicht erreichbar ({code}). Prüfen Sie Ihre Internetverbindung, Ihr VPN oder Ihre Firewall und versuchen Sie es erneut.",
    "landing.trustTitle": "Diesen Server hinzufügen?",
    "landing.trustBody":
        "{origin} ist kein WorkAdventure-Server, den die App kennt. Fügen Sie nur einen Server hinzu, dem Sie vertrauen, zum Beispiel den Ihres Unternehmens.",
    "landing.trustConfirm": "Hinzufügen und öffnen",
    "landing.trustCancel": "Abbrechen",
    "landing.openRoomFailed": "Dieser Raum konnte nicht geöffnet werden. Bitte versuchen Sie es erneut.",
    "landing.signInFailed": "Die Anmeldung bei dieser Welt ist fehlgeschlagen. Bitte versuchen Sie es erneut.",
    "landing.signupFailed": "Die Registrierungsseite konnte nicht geöffnet werden.",
    "landing.desktopOnly": "Diese Aktion ist nur in der Desktop-App verfügbar.",
    "landing.roomNotLoaded":
        "Dieser Raum konnte nicht geladen werden. Bitte prüfen Sie den Link und versuchen Sie es erneut.",
    "landing.loadFailure":
        "Dieser Raum konnte nicht geladen werden. Sein Server ist möglicherweise offline oder der Link ist falsch.",
    "landing.loadTimeout":
        "Das Laden dieses Raums dauert zu lange. Sein Server ist möglicherweise offline oder Ihre Verbindung ist unterbrochen.",

    "landing.screenPermissionTitle": "Bildschirmfreigabe erlauben",
    "landing.screenPermissionBody":
        "macOS fragt vor der ersten Freigabe nach der Erlaubnis, Ihren Bildschirm aufzunehmen, und startet WorkAdventure danach neu. Erteilen Sie sie jetzt statt mitten in einem Gespräch.",
    "landing.screenPermissionAllow": "Erlauben",
    "landing.screenPermissionLater": "Später",
    "landing.screenPermissionNext":
        "Aktivieren Sie WorkAdventure in den Systemeinstellungen: macOS bietet danach einen Neustart an.",
    "screenPermission.title": "WorkAdventure darf Ihren Bildschirm nicht aufnehmen",
    "screenPermission.detail":
        "Aktivieren Sie WorkAdventure unter Systemeinstellungen › Datenschutz & Sicherheit › Bildschirmaufnahme und starten Sie es dann neu: macOS übernimmt diese Erlaubnis erst beim Start der App.",
    "screenPermission.openSettings": "Systemeinstellungen öffnen",
    "screenPermission.restart": "WorkAdventure neu starten",
    "screenPermission.cancel": "Abbrechen",

    "tabs.newTab": "Neuer Tab",
    "tabs.closeTab": "Tab schließen",

    "menu.file": "Datei",
    "menu.newTab": "Neuer Tab",
    "menu.closeTab": "Tab schließen",
    "menu.reload": "Neu laden",
    "menu.nextTab": "Nächster Tab",
    "menu.previousTab": "Vorheriger Tab",
    "menu.showTabBar": "Tableiste anzeigen",
    "menu.settings": "Einstellungen…",
    "menu.openRoom": "Raum öffnen…",
    "menu.pinnedRooms": "Angeheftete Räume",
    "menu.recentRooms": "Zuletzt besuchte Räume",
    "menu.noPinnedRooms": "Keine angehefteten Räume",
    "menu.noRecentRooms": "Keine zuletzt besuchten Räume",
    "menu.addedServers": "Hinzugefügte Server",
    "menu.noAddedServers": "Keine hinzugefügten Server",
    "menu.removeServer": "{origin} entfernen…",
    "menu.removeServerTitle": "Diesen Server entfernen?",
    "menu.removeServerDetail": "{origin} wird in der App nicht mehr geöffnet, bis Sie ihn erneut hinzufügen.",
    "menu.removeServerConfirm": "Entfernen",
    "menu.hideTabBarTitle": "Tableiste ausblenden?",
    "menu.cancel": "Abbrechen",
    "menu.closeOneOtherTab": "Anderen Tab schließen und Leiste ausblenden",
    "menu.closeOtherTabs": "{count} andere Tabs schließen und Leiste ausblenden",
    "menu.hideTabBarDetailOne":
        "Sie haben {total} Tabs geöffnet. Beim Ausblenden der Tableiste bleibt dieser Tab geöffnet und der andere wird geschlossen.",
    "menu.hideTabBarDetail":
        "Sie haben {total} Tabs geöffnet. Beim Ausblenden der Tableiste bleibt dieser Tab geöffnet und die {count} anderen werden geschlossen.",

    "tray.status.offline": "Offline",
    "tray.microphone": "Mikrofon",
    "tray.camera": "Kamera",
    "tray.miniWindow": "Mini-Fenster",
    "tray.showHide": "Anzeigen / Ausblenden",
    "tray.rooms": "Räume",
    "windowMode.later": "Später",
    "windowMode.x11Failed":
        "WorkAdventure konnte nicht im Kompatibilitätsmodus (X11) starten und verwendet jetzt den nativen Wayland-Modus. Sie können in seinen Einstellungen zurückwechseln.",
    "windowMode.openSettings": "Einstellungen öffnen",
    "tray.quit": "Beenden",
    "closeToTray.stillRunning":
        "WorkAdventure läuft weiter und Sie sind weiterhin in Ihrer Welt. Zum Beenden verwenden Sie das Symbol im Infobereich.",

    "settings.title": "Einstellungen",
    "settings.general": "Allgemein",
    "settings.startAtLogin": "WorkAdventure bei der Anmeldung am Computer starten",
    "settings.showTabBar": "Tableiste anzeigen",
    "settings.showTabBarHint": "Die Tableiste erscheint, sobald mehrere Tabs geöffnet sind.",
    "settings.closeToTray": "WorkAdventure weiterlaufen lassen, wenn ich das Fenster schließe",
    "settings.closeToTrayHint":
        "Sie bleiben in Ihrer Welt. Zum Beenden verwenden Sie das WorkAdventure-Symbol im Infobereich.",
    "settings.miniWindowOnTop": "Mini-Fenster über anderen Fenstern halten",
    "settings.miniWindowOnTopHint": "Wenn deaktiviert, können andere Fenster es verdecken.",
    "settings.miniWindowOnTopWayland":
        "Natives Wayland kann kein Fenster über anderen Apps halten. Wähle dafür Kompatibilität (X11) unter Fenstermodus.",
    "settings.windowMode": "Fenstermodus",
    "settings.windowModeX11": "Kompatibilität (X11), empfohlen",
    "settings.windowModeX11Description":
        "Bild-in-Bild und die Präsentationsleiste öffnen sich dort, wo Sie sie zuletzt platziert haben, und bleiben über anderen Anwendungen. Die Tastenkürzel für Mikrofon und Kamera funktionieren nur, solange WorkAdventure im Vordergrund ist. Beansprucht die Grafikkarte etwas stärker, wenn Ihre Bildschirme unterschiedlich skaliert sind.",
    "settings.windowModeWayland": "Natives Wayland",
    "settings.windowModeWaylandDescription":
        "Die Tastenkürzel für Mikrofon und Kamera funktionieren in jeder Anwendung. Bild-in-Bild öffnet sich jedes Mal in der Mitte des Bildschirms und kann nicht über anderen Anwendungen bleiben: Sie müssen es selbst verschieben. Schont die Grafikkarte, wenn Ihre Bildschirme unterschiedlich skaliert sind.",
    "settings.windowModeSetByCommandLine":
        "Der Modus ist über die Befehlszeile festgelegt (--ozone-platform), daher hat diese Auswahl keine Wirkung.",
    "settings.windowModeX11Unavailable": "Der Kompatibilitätsmodus benötigt XWayland, das nicht läuft.",
    "settings.windowModeWaylandAfterRestart":
        "Nach dem Neustart öffnet sich Bild-in-Bild in der Mitte Ihres Bildschirms und bleibt nicht über anderen Anwendungen.",
    "settings.windowModeRestartNeeded":
        "Starten Sie WorkAdventure neu, um diesen Modus zu verwenden. Sie verlassen dabei ein laufendes Meeting.",
    "settings.restartNow": "Jetzt neu starten",
    "settings.shortcuts": "Tastenkürzel",
    "settings.shortcutsHint": "Klicken Sie auf ein Tastenkürzel und drücken Sie dann die neuen Tasten. Esc bricht ab.",
    "settings.shortcutMute": "Mikrofon",
    "settings.shortcutCamera": "Kamera",
    "settings.shortcutMiniWindow": "Mini-Fenster",
    "settings.shortcutNone": "Keines",
    "settings.shortcutPress": "Tasten drücken…",
    "settings.shortcutClear": "Löschen",
    "settings.shortcutNeedsModifier": "Fügen Sie eine Zusatztaste wie Strg oder Alt hinzu.",
    "settings.shortcutDuplicate": "Wird bereits für eine andere Aktion verwendet.",
    "settings.shortcutTaken":
        "Eine andere Anwendung verwendet dieses Tastenkürzel bereits, daher funktioniert es nicht.",
    "settings.updates": "Updates",
    "settings.version": "Version {version}",
    "settings.checkForUpdates": "Nach Updates suchen",
    "settings.troubleshooting": "Fehlerbehebung",
    "settings.openLogs": "Protokolle öffnen",
    "settings.openDevTools": "Entwicklertools öffnen",

    "auth.pageTitle": "WorkAdventure-Anmeldung",
    "auth.signingInTitle": "Anmeldung läuft…",
    "auth.signingInMessage":
        "Schließen Sie die Anmeldung in Ihrem Browser ab. Sie kehren danach automatisch zur App zurück.",
    "auth.signingOutTitle": "Abmeldung läuft…",
    "auth.signingOutMessage":
        "Schließen Sie die Abmeldung in Ihrem Browser ab. Sie kehren danach automatisch zur App zurück.",
    "auth.reopenBrowser": "Browser erneut öffnen",
    "auth.back": "Zurück",
    "auth.signedIn": "Angemeldet. Sie können zu WorkAdventure zurückkehren.",
    "auth.signedOut": "Abgemeldet. Sie können zu WorkAdventure zurückkehren.",
    "auth.backToApp": "Sie können zu WorkAdventure zurückkehren.",
    "auth.closeWindow": "Sie können dieses Fenster schließen.",

    "screenIdentify.clickToShare": "Klicken, um diesen Bildschirm zu teilen · {size}",
    "update.checking": "Suche nach Updates…",
    "update.title": "WorkAdventure-Update",
    "update.ready": "Ihr Update ist bereit. Starten Sie WorkAdventure neu, um es zu installieren.",
    "update.installAndRestart": "Installieren und neu starten",
    "update.installLater": "Später installieren",
    "update.availableTitle": "WorkAdventure-Update verfügbar",
    "update.availableBody":
        "Es wird mit den Systemaktualisierungen installiert. Um es sofort zu installieren: sudo apt update && sudo apt upgrade",
    "update.none": "Kein Update verfügbar.",
};

export default de;
