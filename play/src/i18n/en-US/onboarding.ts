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
        inMapEditor: "In the map editor",
        inUserList: "In the user list",
        inChat: "In the chat",
        inWokaMenu: "When you click someone on the map",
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
} satisfies Translation["onboarding"];
