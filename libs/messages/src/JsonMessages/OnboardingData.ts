import { z } from "zod";

/**
 * The onboarding of a world: its own items, and which built-in ones it keeps. The SaaS admin serves it per world, and
 * a self-hosted install from `ONBOARDING_URL`. Exported as JSON Schema to docs/schema/onboarding.json.
 */

/**
 * The UI elements of WorkAdventure that onboarding items can point at, with the name the admin editor shows. The front
 * sets them with the `onboarding` attachment. World configs name them: while the feature is marked experimental, a
 * minor release may remove one, and its release notes say so. The id up to its first dot is an `OnboardingAnchorArea`.
 */
export const BuiltinOnboardingAnchor = z.union([
  z.literal("actionBar.mapMenu").describe("Tools menu button"),
  z.literal("actionBar.profileMenu").describe("Profile menu button"),
  z.literal("actionBar.camera").describe("Camera button"),
  z.literal("actionBar.microphone").describe("Microphone button"),
  z.literal("actionBar.screenShare").describe("Screen sharing button"),
  z.literal("actionBar.chat").describe("Chat button"),
  z
    .literal("actionBar.noisyChat")
    .describe(
      "Chat button, while the chat is closed on a discussion that notified 5 times within a minute",
    ),
  z.literal("actionBar.emoji").describe("Emoji reactions button"),
  z
    .literal("actionBar.lockBubble")
    .describe("Lock conversation button (in a conversation)"),
  z
    .literal("actionBar.pictureInPicture")
    .describe("Picture-in-picture button (in a conversation)"),
  z
    .literal("actionBar.mediaSettings")
    .describe("Camera and microphone settings arrow (in a conversation)"),
  z
    .literal("actionBar.participants")
    .describe("Participants button (in a conversation)"),
  z
    .literal("actionBar.raiseHand")
    .describe("Raise your hand button (in a conversation)"),
  z.literal("actionBar.follow").describe("Follow button (in a conversation)"),
  z
    .literal("actionBar.recording")
    .describe(
      "Recording button (in a conversation, for users who can start one)",
    ),
  z
    .literal("mediaSettings.background")
    .describe("Camera background tab (in the camera and microphone settings)"),
  z
    .literal("participantMenu.invite")
    .describe("Invite entry (in the participants menu)"),
  z
    .literal("conversation.annotate")
    .describe(
      "Pencil of a screen share, on its tile or enlarged, before drawing starts",
    ),
  z
    .literal("conversation.resizeHandle")
    .describe(
      "Handle under the videos that resizes them (in a conversation, while standing still)",
    ),
  z
    .literal("mapMenu.editMap")
    .describe(
      "Map editor entry (in the Tools menu), for users who can edit the map",
    ),
  z.literal("emojiMenu.firstEmote").describe("First emote (in the emoji menu)"),
  z.literal("emojiMenu.edit").describe("Edit button (in the emoji menu)"),
  z.literal("emojiMenu.say").describe("Say button (in the emoji menu)"),
  z.literal("emojiMenu.think").describe("Think button (in the emoji menu)"),
  z
    .literal("profileMenu.doNotDisturb")
    .describe("Do not disturb status (in the profile menu)"),
  z
    .literal("profileMenu.companion")
    .describe("Companion entry (in the profile menu)"),
  z.literal("profileMenu.woka").describe("Woka entry (in the profile menu)"),
  z
    .literal("profileMenu.settings")
    .describe("All settings entry (in the profile menu)"),
  z
    .literal("settings.awayCamera")
    .describe('"Keep camera active in away mode" switch (in the settings)'),
  z
    .literal("settings.notifications")
    .describe("Notifications switch (in the settings)"),
  z
    .literal("actionBar.musicVolume")
    .describe("Volume of the ambient sound (under its volume button)"),
  z.literal("actionBar.invite").describe("Share button"),
  z
    .literal("invite.walkToMe")
    .describe(
      '"Walk automatically to my position" switch (in the Share panel)',
    ),
  z
    .literal("mapMenu.myDesk")
    .describe(
      "Walk to my desk entry (in the Tools menu), for users who have a desk",
    ),
  z
    .literal("mapMenu.announcement")
    .describe(
      "Send an announcement entry (in the Tools menu), for world admins",
    ),
  z
    .literal("mapMenu.goLive")
    .describe(
      "Go live entry (in the Tools menu), for users who can use the megaphone",
    ),
  z
    .literal("announcement.audience")
    .describe("Who receives it? (in Send an announcement)"),
  z
    .literal("announcement.place")
    .describe("Place to join list (in Send an announcement)"),
  z.literal("goLive.start").describe("Go live button (in the Go live window)"),
  z
    .literal("explorer.open")
    .describe("Explore the room button (bottom right, under the zoom)"),
  z.literal("explorer.search").describe("Search field of Explore the room"),
  z
    .literal("userList.user")
    .describe("Name of someone on this map (in the user list)"),
  z
    .literal("wokaMenu.invite")
    .describe("Invite button (in the menu of someone's Woka)"),
  z
    .literal("wokaMenu.message")
    .describe("Send a message button (in the menu of someone's Woka)"),
  z
    .literal("userList.actions")
    .describe("⋯ button of someone on this map (in the user list)"),
  z
    .literal("userList.talkTo")
    .describe("Talk To entry (in the ⋯ menu of the user list)"),
  z
    .literal("userList.message")
    .describe("Send a message button of someone (in the user list)"),
  z
    .literal("chat.invitation")
    .describe(
      "Invitation from someone who wants to write to the user (in the room list of the chat)",
    ),
  z
    .literal("chat.add")
    .describe('"+" next to the message field of a discussion'),
  z
    .literal("chat.addPanel")
    .describe('What the "+" next to the message field opens'),
  z
    .literal("chat.roomsMenu")
    .describe("⋯ of the Rooms section (in the chat's room list)"),
  z
    .literal("chat.createRoom")
    .describe("Create a room entry (in the ⋯ of the Rooms section)"),
  z
    .literal("chat.createFolder")
    .describe("Create a folder entry (in the ⋯ of the Rooms section)"),
  z
    .literal("chat.noisyRoom")
    .describe(
      "Side panel button of an open discussion that notified 5 times within a minute",
    ),
  z
    .literal("chat.mute")
    .describe("Mute (in the ⋯ of a discussion, or in its side panel)"),
  z
    .literal("chat.roomPanel")
    .describe(
      "Side panel button of a group discussion with 2 members or fewer, for those who can invite to it",
    ),
  z
    .literal("chat.invite")
    .describe("Invite button (in the side panel of a discussion)"),
  z.literal("chat.settings").describe("Chat settings button"),
  z
    .literal("chat.advanced")
    .describe("Advanced section (in the chat settings)"),
  z
    .literal("chat.server")
    .describe(
      "Address of the chat server (in the Advanced section of the chat settings)",
    ),
  z
    .literal("userList.locate")
    .describe("Locate entry (in the ⋯ menu of the user list)"),
  z.literal("mapEditor.tool.area").describe("Area tool"),
  z.literal("mapEditor.tool.entity").describe("Furniture tool"),
  z.literal("mapEditor.tool.exploration").describe("Explore the room tool"),
  z.literal("mapEditor.entityList").describe("Object list"),
  z
    .literal("mapEditor.upload")
    .describe("Zone to upload an image, under the object list"),
  z
    .literal("mapEditor.objectOptions")
    .describe("Options of an object, open once it is clicked on the map"),
  z
    .literal("mapEditor.property.link")
    .describe("Open Link button (in the options of an object or an area)"),
  z
    .literal("mapEditor.property.file")
    .describe("Open file button (in the options of an object or an area)"),
  z
    .literal("mapEditor.property.sound")
    .describe(
      "Play Audio File button (in the options of an object or an area)",
    ),
  z
    .literal("mapEditor.searchable")
    .describe(
      "Searchable in the exploration mode switch (in the options of an object or an area)",
    ),
  z
    .literal("mapEditor.areaName")
    .describe("Name field of an area (in its options)"),
  z
    .literal("mapEditor.property.meetingRoom")
    .describe("Meeting Room button (in the options of an area)"),
  z
    .literal("mapEditor.meetingRoom.name")
    .describe("Room Name field of a meeting room"),
  z
    .literal("mapEditor.meetingRoom.options")
    .describe(
      "More Options button of a meeting room (in the options of an area)",
    ),
  z
    .literal("mapEditor.meetingRoom.muted")
    .describe(
      "Start with microphone muted switch, in the more options of a meeting room",
    ),
  z
    .literal("mapEditor.property.desk")
    .describe("Personal area button (in the options of an area)"),
  z
    .literal("mapEditor.desk.claimMode")
    .describe("Access claim mode list of a personal area"),
  z
    .literal("mapEditor.property.silent")
    .describe("Silent button (in the options of an area)"),
  z
    .literal("mapEditor.property.start")
    .describe("Start area button (in the options of an area)"),
  z
    .literal("mapEditor.start.type")
    .describe("Start position type list of a start area"),
  z
    .literal("mapEditor.property.exit")
    .describe("Exit area button (in the options of an area)"),
  z.literal("mapEditor.exit.map").describe("Exit map list of an exit area"),
  z
    .literal("mapEditor.exit.startArea")
    .describe("Start area list of an exit area, once a map is chosen"),
  z
    .literal("mapEditor.property.tooltip")
    .describe("Info bubble button (in the options of an area)"),
  z.literal("mapEditor.tooltip.text").describe("Text field of an info bubble"),
  z
    .literal("mapEditor.property.focusable")
    .describe("Focusable button (in the options of an area)"),
  z
    .literal("mapEditor.focusable.margin")
    .describe("Zoom Margin field of a focusable area"),
  z
    .literal("mapEditor.property.podium")
    .describe("Podium button (in the options of an area)"),
  z.literal("mapEditor.podium.name").describe("Name field of a podium"),
  z
    .literal("mapEditor.property.audience")
    .describe(
      "Audience button (in the options of an area that is not a podium)",
    ),
  z
    .literal("mapEditor.audience.podium")
    .describe("Podium Name list of an audience"),
  z
    .literal("mapEditor.property.rights")
    .describe("Add rights button (in the options of an area)"),
  z
    .literal("mapEditor.rights.edit")
    .describe("Edition rights field of an area with rights"),
  z
    .literal("mapEditor.rights.access")
    .describe("Access rights field of an area with rights"),
  z
    .literal("mapEditor.tool.settings")
    .describe("Configure my room tool, for users with full map editor rights"),
  z
    .literal("mapEditor.settings.megaphone")
    .describe("Megaphone tab (in Configure my room)"),
  z
    .literal("mapEditor.settings.recording")
    .describe("Recording tab (in Configure my room), for admins and editors"),
  z
    .literal("mapEditor.megaphone.enabled")
    .describe("Switch that turns the megaphone on (in Configure my room)"),
  z
    .literal("mapEditor.megaphone.scope")
    .describe("Scope list of the megaphone (in Configure my room)"),
  z
    .literal("mapEditor.megaphone.rights")
    .describe("Rights field of the megaphone (in Configure my room)"),
  z
    .literal("mapEditor.recording.rights")
    .describe("Rights field of the recording settings (in Configure my room)"),
  z
    .literal("tutorial.simulatedUser")
    .describe("Video of the tutorial's fake user"),
  z
    .literal("meetingBar.annotate")
    .describe("Pencil of the desktop app's meeting bar"),
]);
export type BuiltinOnboardingAnchor = z.infer<typeof BuiltinOnboardingAnchor>;

/** Where an anchor is, for the admin editor to group anchors: the anchor id up to its first dot. */
export const OnboardingAnchorArea = z.union([
  z.literal("actionBar").describe("Action bar"),
  z.literal("mapMenu").describe("Tools menu"),
  z.literal("emojiMenu").describe("Emoji menu"),
  z.literal("profileMenu").describe("Profile menu"),
  z.literal("settings").describe("Settings"),
  z
    .literal("mediaSettings")
    .describe("Camera and microphone settings (in a conversation)"),
  z.literal("participantMenu").describe("Participants menu"),
  z.literal("invite").describe("Share panel"),
  z.literal("explorer").describe("Explore the room"),
  z.literal("userList").describe("User list"),
  z.literal("chat").describe("Chat"),
  z.literal("wokaMenu").describe("Menu of someone's Woka"),
  z.literal("conversation").describe("Conversation"),
  z.literal("mapEditor").describe("Map editor"),
  z.literal("tutorial").describe("Tutorial"),
  z.literal("announcement").describe("Send an announcement window"),
  z.literal("goLive").describe("Go live window"),
  z
    .literal("meetingBar")
    .describe("Desktop app's meeting bar (while sharing the screen)"),
]);

export const OnboardingAnchor = z
  .union([
    BuiltinOnboardingAnchor,
    z
      .string()
      .regex(/^actionBar\.custom\..+/)
      // Narrows the type, so that a typo in a built-in anchor still fails type checking.
      .refine((anchor): anchor is `actionBar.custom.${string}` =>
        anchor.startsWith("actionBar.custom."),
      )
      .describe(
        "A button that a map script added with WA.ui.actionBar.addButton({ id }): actionBar.custom.<id>.",
      ),
  ])
  .describe("A UI element the step points at.");
export type OnboardingAnchor = z.infer<typeof OnboardingAnchor>;

/**
 * The topics of the built-in items, with their English name. A built-in id is `wa.<group>` or `wa.<group>.<name>`: the
 * second segment of the id is its group.
 */
export const OnboardingTipGroup = z.union([
  z.literal("tutorial").describe("First visit"),
  z.literal("announcement").describe("What's new"),
  z.literal("conversation").describe("Conversations"),
  z.literal("chat").describe("Chat"),
  z.literal("presence").describe("Status and expression"),
  z.literal("mapEditor").describe("Map editor"),
  z.literal("navigation").describe("Finding people and places"),
  z.literal("worldAdmin").describe("World admin tools"),
  z.literal("app").describe("App and settings"),
]);
export type OnboardingTipGroup = z.infer<typeof OnboardingTipGroup>;

/**
 * The built-in tours a world can turn off, with the label the admin editor shows. Every built-in tour's id goes here:
 * play types each tour's id with this list, so a tip missing from it does not compile, and a test fails on an id left
 * here without its tip.
 */
export const BuiltinTourId = z.union([
  z
    .literal("wa.mapEditor.furniture")
    .describe("Map editor: placing furniture (for map editors)"),
  z
    .literal("wa.mapEditor.upload")
    .describe("Tip: uploading an image as an object"),
  z
    .literal("wa.mapEditor.selectObject")
    .describe("Tip: clicking an object to open its options"),
  z
    .literal("wa.mapEditor.link")
    .describe("Tip: making an object or an area open a website"),
  z
    .literal("wa.mapEditor.file")
    .describe("Tip: making an object or an area open a file"),
  z
    .literal("wa.mapEditor.sound")
    .describe("Tip: making an object or an area play a sound"),
  z
    .literal("wa.mapEditor.searchable")
    .describe("Tip: listing an object in Explore the room"),
  z.literal("wa.mapEditor.areaTool").describe("Tip: drawing an area"),
  z
    .literal("wa.mapEditor.meetingRoom")
    .describe("Tip: making an area a meeting room"),
  z.literal("wa.mapEditor.desk").describe("Tip: making an area a desk"),
  z.literal("wa.mapEditor.silent").describe("Tip: making an area silent"),
  z.literal("wa.mapEditor.start").describe("Tip: making an area a start area"),
  z
    .literal("wa.mapEditor.exit")
    .describe("Tip: making an area an exit to another map"),
  z
    .literal("wa.mapEditor.tooltip")
    .describe("Tip: showing an info bubble in an area"),
  z
    .literal("wa.mapEditor.focusable")
    .describe("Tip: making the view frame an area"),
  z.literal("wa.mapEditor.podium").describe("Tip: a podium and its audience"),
  z
    .literal("wa.mapEditor.rights")
    .describe("Tip: choosing who can enter or edit an area"),
  z.literal("wa.presence.status").describe("Tip: setting a status"),
  z.literal("wa.presence.sayThink").describe("Tip: saying and thinking"),
  z.literal("wa.presence.emotes").describe("Tip: emotes"),
  z.literal("wa.presence.companion").describe("Tip: adding a companion"),
  z.literal("wa.presence.woka").describe("Tip: changing the Woka's look"),
  z
    .literal("wa.conversation.lockBubble")
    .describe("Tip: locking a conversation"),
  z.literal("wa.conversation.screenShare").describe("Tip: sharing the screen"),
  z
    .literal("wa.conversation.pictureInPicture")
    .describe("Tip: picture-in-picture"),
  z.literal("wa.conversation.background").describe("Tip: camera background"),
  z
    .literal("wa.conversation.annotate")
    .describe("Tip: drawing on a shared screen"),
  z
    .literal("wa.conversation.desktopAnnotate")
    .describe("Tip: drawing on one's shared screen (desktop app)"),
  z.literal("wa.conversation.raiseHand").describe("Tip: raising one's hand"),
  z
    .literal("wa.conversation.invite")
    .describe("Tip: inviting someone to a conversation"),
  z
    .literal("wa.conversation.recording")
    .describe("Tip: recording a conversation"),
  z.literal("wa.conversation.follow").describe("Tip: asking people to follow"),
  z.literal("wa.conversation.resize").describe("Tip: resizing the videos"),
  z
    .literal("wa.navigation.talkTo")
    .describe("Tip: walking up to someone from the user list"),
  z
    .literal("wa.navigation.invite")
    .describe("Tip: inviting someone to join you, from the user list"),
  z.literal("wa.navigation.walkToDesk").describe("Tip: walking to one's desk"),
  z
    .literal("wa.navigation.shareLink")
    .describe("Tip: a link that brings people to you"),
  z
    .literal("wa.navigation.explorerSearch")
    .describe("Tip: finding a place in Explore the room"),
  z
    .literal("wa.chat.add")
    .describe('Tip: what the "+" next to the message field offers'),
  z
    .literal("wa.chat.invitation")
    .describe("Tip: the first invitation from someone who wants to write"),
  z
    .literal("wa.chat.directMessage")
    .describe("Tip: writing to someone from the user list"),
  z
    .literal("wa.chat.wokaMessage")
    .describe("Tip: writing to someone from the menu of their Woka"),
  z.literal("wa.chat.createRoom").describe("Tip: creating a chat room"),
  z.literal("wa.chat.mute").describe("Tip: muting a busy discussion"),
  z
    .literal("wa.chat.inviteMembers")
    .describe("Tip: inviting people to a discussion"),
  z
    .literal("wa.chat.phone")
    .describe("Tip: getting the chat's messages on a phone"),
  z
    .literal("wa.worldAdmin.announcement")
    .describe("Tip: sending an announcement (for world admins)"),
  z
    .literal("wa.worldAdmin.goLive")
    .describe("Tip: speaking to everyone with the megaphone"),
  z
    .literal("wa.worldAdmin.megaphoneSetup")
    .describe("Tip: turning the megaphone on (for map editors)"),
  z
    .literal("wa.worldAdmin.recordingSettings")
    .describe("Tip: choosing who can record (for admins and editors)"),
  z
    .literal("wa.app.awayMode")
    .describe("Tip: keeping the camera on in away mode"),
  z
    .literal("wa.app.notifications")
    .describe("Tip: turning on browser notifications"),
  z
    .literal("wa.app.desktop")
    .describe("Tip: getting the desktop app (on a computer)"),
  z
    .literal("wa.app.blockAmbient")
    .describe("Tip: the volume of a map's music, and blocking it"),
]);
export type BuiltinTourId = z.infer<typeof BuiltinTourId>;

export const OnboardingText = z
  .union([z.string(), z.record(z.string(), z.string())])
  .describe(
    'Text or Markdown, the same for everyone or by locale ({ "en-US": "…", "fr-FR": "…" }). A user gets their locale, then their language, then en-US, then the first one.',
  );
export type OnboardingText = z.infer<typeof OnboardingText>;

// A function: each step gets its own schemas, which the JSON Schema export inlines instead of pointing into the other.
const stepContent = () => ({
  title: OnboardingText.optional(),
  text: OnboardingText,
  image: z.string().url().optional().describe("An image above the text."),
  video: z
    .string()
    .url()
    .optional()
    .describe("A video above the text, muted and looping."),
  // An anchor a later release added, or this one removed, leaves the step without skipIfUsed instead of dropping the
  // item. The JSON Schema export ignores the catch, so editors still flag it.
  skipIfUsed: OnboardingAnchor.optional()
    .catch(undefined)
    .describe(
      "The step never shows to someone who already clicked this anchor.",
    ),
});

export const OnboardingStepData = z.discriminatedUnion("type", [
  z
    .object({
      type: z
        .literal("modal")
        .describe(
          "Centered, with Next, or Got it on the last step. A --- line splits its text into pages.",
        ),
      ...stepContent(),
    })
    .strict(),
  z
    .object({
      type: z.literal("popover").describe("Attached to `anchor`."),
      anchor: OnboardingAnchor,
      side: z.enum(["top", "right", "bottom", "left"]).optional(),
      advance: z
        .enum(["next", "click"])
        .optional()
        .describe(
          'A click on the anchor always completes the step. "next" (the default) also shows a Next button, "click" does not.',
        ),
      ...stepContent(),
    })
    .strict(),
]);
export type OnboardingStepData = z.infer<typeof OnboardingStepData>;

export const OnboardingItemData = z
  .object({
    id: z
      .string()
      .max(100)
      .regex(/^(?!wa\.)./, "World item ids cannot start with wa.")
      .describe(
        "Unique and stable: what each user saw is recorded by id, so a new id shows the item again.",
      ),
    kind: z
      .enum(["tour", "announcement"])
      .describe(
        "A tour waits until the user has been in the world for a while. An announcement starts at load, and only the first pending one does.",
      ),
    title: OnboardingText.optional().describe(
      "Its name in the Help menu. Defaults to the first title of its steps.",
    ),
    published: z
      .boolean()
      .optional()
      .describe(
        "Defaults to true. An unpublished item never starts by itself: only users with the admin tag see it, in the Help menu, to preview it.",
      ),
    audience: z
      .object({
        tags: z
          .array(z.string())
          .optional()
          .describe("The user has at least one of them."),
        excludeTags: z
          .array(z.string())
          .optional()
          .describe("The user has none of them."),
        guests: z
          .boolean()
          .optional()
          .describe("true: guests only. false: logged users only."),
        touch: z
          .boolean()
          .optional()
          .describe("true: touch devices only. false: the others."),
      })
      .strict()
      .optional()
      .describe("Who gets the item. All conditions apply."),
    when: z
      .object({
        minDaysSinceFirstVisit: z
          .number()
          .int()
          .min(0)
          .optional()
          .describe("Day 0 is the user's first visit to the world."),
        maxDaysSinceFirstVisit: z.number().int().min(0).optional(),
        expiresAt: z
          .union([z.string().date(), z.string().datetime({ offset: true })])
          .optional(),
        after: z
          .union([
            z.string(),
            z
              .object({ item: z.string(), minHours: z.number().min(0) })
              .strict(),
          ])
          .optional()
          .describe(
            "An item that must be over first (done, dismissed, skipped, or one that can never show to this user), and how long ago it ended.",
          ),
        onAnchor: OnboardingAnchor.optional().describe(
          "Starts when this anchor appears instead of at load.",
        ),
      })
      .strict()
      .optional(),
    steps: z.array(OnboardingStepData).min(1),
  })
  .strict();
export type OnboardingItemData = z.infer<typeof OnboardingItemData>;

export const DEFAULT_QUIET_PERIOD_MINUTES = 60;

// Not strict, as the root below: a field of a later release is dropped, so an older front still reads the file.
// zod-to-json-schema exports both with `additionalProperties: false` all the same, so editors flag a misspelled field.
// Items stay strict: a field a later release adds to an item may limit who sees it, and an older front must drop that
// item rather than show it to more people.
const OnboardingBuiltin = z.object({
  announcements: z
    .boolean()
    .optional()
    .describe(
      "false turns off every WorkAdventure announcement (the release notes).",
    ),
  disabledTours: z
    .array(BuiltinTourId)
    .optional()
    .describe(
      "The built-in tours this world turns off. The tutorial has its own switch.",
    ),
  disabledGroups: z
    .array(OnboardingTipGroup)
    .optional()
    .describe(
      "The groups of built-in items this world turns off, including items later releases add to them. `announcement` does what `announcements: false` does; `tutorial` turns the tutorial off in this world.",
    ),
});

export const OnboardingData = z
  .object({
    $schema: z.string().optional(),
    version: z.literal(1),
    quietPeriodMinutes: z
      .number()
      .int()
      .min(0)
      .max(10080)
      .default(DEFAULT_QUIET_PERIOD_MINUTES)
      .describe(
        "No item starts by itself within this many minutes of the last one that did. 0 leaves only one item at a time and the `after` delays.",
      ),
    builtin: OnboardingBuiltin.optional().describe(
      "The built-in content this world keeps. Everything is on by default.",
    ),
    items: z
      .array(OnboardingItemData)
      .default([])
      .describe(
        "The world's own items, in priority order, before the built-in ones.",
      ),
  })
  .describe(
    "The onboarding of a WorkAdventure world. It is public: guests read it too, so nothing secret goes in it.",
  );
export type OnboardingData = z.infer<typeof OnboardingData>;

/**
 * The root, with the items and the built-in tour ids left to check one by one. `extend()` keeps the unknown-keys mode,
 * so it drops unknown keys at the root and in `builtin` too.
 */
const OnboardingRoot = OnboardingData.extend({
  builtin: OnboardingBuiltin.extend({
    disabledTours: z.array(z.string()).optional(),
    disabledGroups: z.array(z.string()).optional(),
  }).optional(),
  items: z.array(z.unknown()).default([]),
});

/** The keys of `raw` that parsing dropped. */
function droppedKeys(raw: unknown, parsed: object | undefined): string[] {
  if (typeof raw !== "object" || raw === null) {
    return [];
  }
  return Object.keys(raw).filter((key) => !parsed || !(key in parsed));
}

function describeIssues(error: z.ZodError): string {
  return error.issues
    .map((issue) => `${issue.path.join(".") || "(root)"}: ${issue.message}`)
    .join("; ");
}

/**
 * Checks each item on its own, so a broken one does not take the others down. `data` holds the valid items, and is
 * undefined when the root itself is wrong. A tour id this release does not know is left out: a tour removed in a
 * later release does not break the worlds that had turned it off. So is a field of the root or of `builtin`: a file
 * written for a later release still works.
 */
export function parseOnboardingData(json: unknown): {
  data?: OnboardingData;
  errors: string[];
} {
  const root = OnboardingRoot.safeParse(json);
  if (!root.success) {
    return { errors: [describeIssues(root.error)] };
  }
  const errors: string[] = [
    ...droppedKeys(json, root.data).map(
      (key) => `unknown field "${key}" is ignored`,
    ),
    ...droppedKeys(
      (json as { builtin?: unknown }).builtin,
      root.data.builtin,
    ).map((key) => `builtin: unknown field "${key}" is ignored`),
  ];
  const disabledTours = root.data.builtin?.disabledTours?.filter(
    (id): id is BuiltinTourId => {
      const known = BuiltinTourId.safeParse(id).success;
      if (!known) {
        errors.push(`builtin.disabledTours: "${id}" is not a built-in tour`);
      }
      return known;
    },
  );
  const disabledGroups = root.data.builtin?.disabledGroups?.filter(
    (group): group is OnboardingTipGroup => {
      const known = OnboardingTipGroup.safeParse(group).success;
      if (!known) {
        errors.push(
          `builtin.disabledGroups: "${group}" is not a group of this release`,
        );
      }
      return known;
    },
  );
  const ids = new Set<string>();
  const items: OnboardingItemData[] = [];
  root.data.items.forEach((raw, index) => {
    const item = OnboardingItemData.safeParse(raw);
    const rawId = (raw as { id?: unknown } | null)?.id;
    const name = `items.${index}${typeof rawId === "string" ? ` ("${rawId}")` : ""}`;
    if (!item.success) {
      errors.push(`${name} is ignored: ${describeIssues(item.error)}`);
    } else if (ids.has(item.data.id)) {
      errors.push(`${name} is ignored: an earlier item has the same id`);
    } else {
      ids.add(item.data.id);
      items.push(item.data);
    }
  });
  const builtin = root.data.builtin && {
    ...root.data.builtin,
    disabledTours,
    disabledGroups,
  };
  return { data: { ...root.data, builtin, items }, errors };
}
