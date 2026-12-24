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
            "Use your keyboard arrow keys or WASD to move your character around the map. You can also right-click to move. Try moving now!",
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
        label: "Tip",
        next: "Next",
        previous: "Previous",
        gotIt: "Got it",
        close: "Close",
        stopShowing: "Stop showing tips",
        restartTutorial: "Restart the tutorial",
        showMe: "Show me",
        notNow: "Not now",
    },
    help: {
        // Where the target of an item shows up, under an item of the Help menu that cannot start here.
        inConversation: "During a conversation",
        inScreenShare: "During a screen share",
        inMapEditor: "In the map editor",
        inUserList: "In the user list",
        inChat: "In the chat",
        inWokaMenu: "When you click someone on the map",
        inMeetingBar: "On the desktop app's bar, while you share your screen",
        notHere: "Not available here right now",
        // A toggle: the item starts when its target shows up.
        remindMe: "Remind me",
        // A switch: off once the user clicked "Stop showing tips".
        showTips: "Show tips automatically",
        // The groups of the Help menu: the world's own items, then WorkAdventure's, by topic.
        groups: {
            world: "This world",
            tutorial: "First visit",
            announcement: "What's new",
            conversation: "Conversations",
            chat: "Chat",
            presence: "Status and expression",
            mapEditor: "Map editor",
            navigation: "Finding people and places",
            worldAdmin: "World admin tools",
            app: "App and settings",
        },
        // Next to a group's name: how many of its items the user has not seen yet.
        unseen: "{count} new",
    },
    releaseNotes: {
        title: "What's new in WorkAdventure {version}",
    },
    mapEditorTour: {
        title: "Place furniture with the map editor",
        openMenu: {
            title: "Make this place yours",
            text: "You can change this map. Open the **{menu}** menu to start.",
        },
        openEditor: "Click **{editor}**.",
        placeObject: {
            title: "Place furniture",
            text: "Pick an object in this list, then click on the map to place it.",
            // A paragraph of its own, after the text. {space}: the name of the key.
            move: "To look around the map, drag it with the middle mouse button, or hold <kbd>{space}</kbd> while you click and drag.",
        },
    },
    conversation: {
        background: {
            title: "Hide what's behind you",
            open: "Click this arrow to open your camera settings.",
            text: "Click **{background}** to blur your background or replace it with an image.",
        },
        annotate: {
            title: "Draw on the shared screen",
            text: "Click the pencil to point at something or draw. Everyone in the conversation sees it live.",
        },
        desktopAnnotate: {
            title: "Draw on what you share",
            text: "Click the pencil to point at something or draw on your screen: the people watching see it live. It works on a whole screen: if you share a window, choose a screen in **…** > **{switchShare}**.",
        },
        raiseHand: {
            title: "Ask to speak",
            text: "Click this button to raise your hand without interrupting. Everyone sees whose turn is next.",
            // In the audience of a podium: only the speaker and the admins see the raised hands in order.
            audience: "Click this button to raise your hand. The speaker sees it and can give you the floor.",
        },
        invite: {
            title: "Someone missing?",
            open: "Click here to see who is in this conversation.",
            text: "Click **{invite}** and pick someone in the list. Once they accept, they walk over to you.",
        },
        recording: {
            title: "Keep a record of this conversation",
            text: "Click this button to record it. Everyone is told that the recording has started.",
        },
        follow: {
            title: "Show people around",
            // {keys}: the key of the shortcut, or its keys.
            text: "Click this button, or press {keys}. Those who accept walk with you.",
            // On a touch screen, or with the shortcut removed.
            textWithoutKey: "Click this button. Those who accept walk with you.",
        },
        resize: {
            title: "Make the videos bigger",
            text: "Drag this handle down to give more space to videos.",
        },
    },
    mapEditor: {
        selectObject: {
            title: "Objects can do more",
            text: "Click an object on the map to give it a link, a file or a sound.",
        },
        upload: {
            title: "Your own images",
            text: "Put your logo, a poster or a photo on the map: drop an image here, or click to choose one.",
        },
        // The three buttons are icons, the same for an object and an area.
        link: {
            title: "Open a website from the map",
            text: "Click here to make this object or area open a website or a document: a shared board, a form, your intranet.",
        },
        file: {
            title: "Share a document",
            text: "Click here to make this object or area open a file, such as a PDF or an image.",
        },
        sound: {
            title: "Add a sound",
            text: "Click here to play a sound or music.",
        },
        searchable: {
            title: "Easy to find",
            // {explore}: the name of the Explore the room button.
            text: "Turn this on to make this object or zone searchable by its name in **{explore}**.",
        },
        areaTool: {
            title: "Make places, not just decor",
            text: "Click here, then draw a zone on the map and choose what happens in it: a meeting room, a desk, a quiet corner…",
        },
        // The tours of the options of an area: "open" points at the button of the option, the others at its form.
        meetingRoom: {
            title: "A meeting room",
            open: "Click here to make this area a meeting room: everyone inside joins the same meeting, wherever they stand.",
            // The room name field.
            name: "Optionally name the room. People in two different zones with the same room name are part of the same meeting.",
            options: "Click here for more options.",
            // The "Start with microphone muted" switch, in the dialog of the more options.
            muted: "Useful in a large meeting room with many participants: people who join have their microphone off, and do not interrupt the speaker.",
        },
        desk: {
            title: "Desks for your team",
            open: "Click here to turn it into a desk that someone can own. When you own a desk, the desk becomes your starting point.",
            // {dynamic}, {static}: the two choices of the list.
            claimMode:
                "**{dynamic}**: anyone with the allowed tags can claim it as their own. **{static}**: you choose its owner.",
        },
        silent: {
            title: "A quiet zone",
            open: "When someone is in a silent zone, nobody can start a conversation inside with them: people come here to focus.",
        },
        start: {
            title: "Where people arrive",
            open: "Click here to make people arrive in this zone.",
            // {default}, {hash}: the two choices of the list.
            type: "**{default}**: people arrive here when they open the map. **{hash}**: only people coming through a link that ends with **#** and the name of this zone, from a link you share or from the exit of another map.",
            // The name field of the area.
            name: "This is the name that comes after the **#**, and the one that exits of other maps offer. Make it unique, without spaces.",
        },
        exit: {
            title: "A door to another map",
            open: "Click here to take people to another map when they walk in.",
            map: "Choose the map they go to.",
            startArea: "Then where they arrive on it: its default start area, or one of its named start areas.",
        },
        tooltip: {
            title: "A message on the way in",
            open: "Click here to show some information to the people who walk in.",
            text: "Write it here. Choose how long it stays on screen, or keep it there.",
        },
        focusable: {
            title: "Frame the whole zone",
            open: "Click here so that the view zooms to the whole zone when someone walks in: for a stage or a meeting table.",
            margin: "Leave some room around the zone, so that its edges show too.",
        },
        podium: {
            title: "Speak to a whole audience",
            open: "Click here to make it a podium: whoever stands on it speaks to everyone in its matching audience zone.",
            // The name field of the podium. The tour goes on in another area.
            name: "Give it a name. Then click the zone of its audience on the map, or draw it.",
            audience: "Click here to make this zone the audience.",
            // The list of podiums, in the options of the audience.
            link: "Pick the podium in this list: everyone in this zone then hears whoever stands on it.",
        },
        rights: {
            title: "Choose who gets in",
            open: "Click here to choose who can enter this zone, and who can change it.",
            // {edit}, {access}: the titles of the two fields.
            edit: "**{edit}**: members with one of these tags can place, change or remove objects in this zone, even if they normally don't have access to the map editor.",
            access: "**{access}**: only members with one of these tags can enter the zone. Leave it empty to allow everyone in.",
        },
    },
    chat: {
        add: {
            title: "Share more than words",
            open: "Click here to see what else you can share.",
            text: "Send a file, start a poll, or open a shared document or whiteboard for everyone in this discussion.",
            // In the chat of a bubble, which can also collect the group's questions.
            bubble: "Send a file, start a poll, collect the group's questions, or open a shared document or whiteboard for everyone here.",
        },
        invitation: {
            title: "Someone wants to chat",
            // {accept}: the button of the invitation. ✕ declines it.
            text: "This person wants to write to you. Click **{accept}** to read their messages and answer: the conversation is kept in your chat. Click ✕ to decline.",
        },
        directMessage: {
            title: "Write to anyone",
            // The button of the user list is an icon.
            userList:
                "Click here to start a conversation with them. Unlike the chat of a bubble, it is kept: you will both find it in the chat later.",
            // {sendMessage}: the entry of the menu of their Woka.
            wokaMenu:
                "Click **{sendMessage}** to start a conversation with them. Unlike the chat of a bubble, it is kept: you will both find it in the chat later.",
        },
        createRoom: {
            title: "Start a discussion",
            open: "Click here to start a new discussion.",
            // {createRoom}, {createFolder}: the entries of the menu.
            text: "**{createRoom}** for a topic or a team: unlike the chat of a bubble, its messages are kept. **{createFolder}** to group discussions.",
        },
        mute: {
            title: "A busy discussion?",
            open: "A discussion notifies you a lot. Click here to open it.",
            panel: "Click here to turn off its notifications.",
            text: "Click **{mute}**: its messages stay here, without notifications.",
        },
        inviteMembers: {
            title: "Bring people in",
            open: "Click here to see who is in this discussion.",
            text: "Click **{invite}** to add people to it.",
        },
        phone: {
            title: "Your messages on your phone",
            open: "Open the chat settings.",
            // {advanced}: the name of the section.
            advanced: "Click **{advanced}** to see the address of your chat server.",
            // {url}: the page of the documentation that shows how, step by step.
            text: "Install Element on your phone, then sign in on this server. See the [full documentation]({url}).",
        },
    },
    navigation: {
        // {menu}: the name of the Tools menu.
        openMenu: "Click here to open the **{menu}** menu.",
        talkTo: {
            title: "Go see someone",
            open: "Click ⋯ next to someone's name.",
            text: "**{talkTo}** walks you up to them. **{locate}** shows you where they are.",
        },
        invite: {
            title: "Ask someone to join you",
            open: "Click someone's name to see them on the map and open their menu.",
            text: "Click **{invite}**: they get a notification, and if they accept, they walk over to you.",
        },
        walkToDesk: {
            title: "Back to your desk",
            // {keys}: the key of the shortcut, or its keys.
            text: "Click **{desk}**, or press {keys}, to go back to your desk from anywhere.",
            // On a touch screen, or with the shortcut removed.
            textWithoutKey: "Click **{desk}** to go back to your desk from anywhere.",
        },
        shareLink: {
            title: "Bring someone to you",
            open: "Click **{share}** to get a link to this map.",
            text: "Turn this on before you copy the link: whoever opens it walks straight to you.",
        },
        explorerSearch: {
            title: "Find a place",
            open: "Click here to explore this map.",
            text: "Type the name of a room or an object to find it on the map.",
        },
    },
    presence: {
        status: {
            title: "Need to focus?",
            open: "Open this menu to change your status.",
            text: "Click **{doNotDisturb}**. Nobody can start a conversation with you anymore!",
        },
        sayThink: {
            title: "Say or think something",
            open: "Click this button to write a message above your Woka.",
            say: {
                title: "Say something without a microphone",
                text: "Click **{say}**, or press <kbd>{enter}</kbd>, and type. Everyone who sees your Woka can read it.",
            },
            think: {
                title: "Leave a thought",
                text: "Click **{think}**, or press <kbd>{ctrl}</kbd> + <kbd>{enter}</kbd>. A thought stays above your head until you move.",
            },
        },
        emotes: {
            title: "React with an emote",
            open: "Click this button to see your emotes.",
            pick: "Pick an emote to react. Keys <kbd>{first}</kbd> to <kbd>{last}</kbd> do the same.",
            edit: "Click **{edit}** to choose any other emote.",
        },
        companion: {
            title: "Take a companion with you",
            open: "Love cats and dogs? Open this menu to choose a pet.",
            text: "Click **{companion}** and pick yours. It follows your Woka everywhere.",
        },
        woka: {
            title: "Change your look",
            open: "Your Woka's look is not final. Open this menu to change it.",
            text: "Click **{woka}** any time you want a new look.",
        },
    },
    worldAdmin: {
        openTab: "Open the **{tab}** settings.",
        announcement: {
            title: "Send an announcement",
            open: "Write to everyone at once: click here to send an announcement.",
            audience: "Choose who receives it: the people in this room, or every room of the world.",
            place: "To gather people, pick a named area: the announcement gets a button that walks them there.",
        },
        goLive: {
            title: "Speak to everyone",
            open: "Click here to speak to everyone at once with the megaphone, wherever they are on the map.",
            start: "Go live when you are ready: everyone under **{whoHears}** sees and hears you. A microphone is enough, the camera is optional.",
        },
        megaphoneSetup: {
            title: "Set up the megaphone",
            open: "Want to address everyone at once, for a town hall or an event? Click here to set up the megaphone.",
            enable: "Turn the megaphone on.",
            scope: "Choose who hears a live: the people in this room, or in every room of the world.",
            rights: "Choose who can go live. Leave it empty and anyone can: add a tag, **admin** for example, to keep it to them. Then save: **{goLive}** shows in their **{menu}** menu.",
        },
        recordingSettings: {
            title: "Choose who can record",
            open: "Click here to choose who can record conversations in this room.",
            rights: "For now, anyone logged in can record a conversation. Add a tag, **admin** for example, to keep recording to them, then save.",
        },
    },
    app: {
        allSettings: "Click **{settings}**.",
        awayMode: {
            title: "Stay visible in another window",
            open: "While you were in another window, your camera was off: that is away mode. Open this menu to change it.",
            camera: "Turn this on: your camera stays on when you switch to another window, and people walking by still see you.",
        },
        notifications: {
            title: "Know when someone writes to you",
            open: "Messages arrived while you were in another window. Open this menu to be notified next time.",
            switch: "Turn this on, then allow notifications in your browser: you will know when someone writes to you or comes to talk to you, even in another tab.",
        },
        desktop: {
            title: "Get the desktop app",
            text: "WorkAdventure has its own app for your computer. A mini window keeps your colleagues in view while you work in other apps, you can annotate your shared screens and it can start with your computer.\n\n[Download the desktop app]({url})",
        },
        blockAmbient: {
            title: "The sound of this place",
            volume: "This place plays music or sound. Lower it here, or click the speaker to mute it. To never hear ambient sounds and music, turn on **{block}** in **{settings}**.",
        },
    },
} satisfies Translation["onboarding"];
