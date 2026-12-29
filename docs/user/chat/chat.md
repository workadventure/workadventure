---
sidebar_position: 10
---

# Using the chat

:::note
Global settings for the chat are available in the admin panel. See the [admin documentation for more information](/admin/chat).
:::

The chat system can be accessed by clicking on the chat icon in the action bar.

![Chat icon](../images/chat-button.png)

2 types of chat rooms are available in WorkAdventure:

- **The Proximity chat room**
- **The "Matrix" chat rooms**

## Proximity chat room

This chat room comes with special rules.

It is the chat that is displayed in the conversation bubbles. It is always available.

Chat messages in the Proximity Chat are **only visible to users that are in the same conversation bubble as you**.

When a user moves in a conversation bubble, they cannot see the chat messages that were sent before they entered the bubble.

Messages in the Proximity Chat are **not stored**. If you refresh the page, the proximity chat room will be empty.

Files sent in the Proximity Chat are not stored either: they go directly from your browser to the people in the bubble.
See [Sharing files](file-sharing.md).

## "Matrix" chat rooms

Matrix chat rooms take their name from the Matrix protocol, which is used to provide chat features in WorkAdventure.

Matrix chat rooms are **persistent chat rooms**.

### Creating a chat room

Anyone who is logged in can create a chat room.

In the chat, click **…** next to **Group Conversations**, then **Create new discussion**.

![The "…" menu next to Group Conversations](../images/create-room-button.png)

The form opens in the chat panel:

![The "New room" form, with "More options" open](../images/create-room-popup.png)

- **Name** is the only required field. **Topic** tells what the room is for.
- **Who can join**: a room created here is for **Only the people invited**. To create a room that is open to the members
  of a [folder](#folders), use the **…** menu of the folder.
- **Invite**: the people to invite. Search for them by name, or type their Matrix ID to invite somebody who uses Matrix
  outside WorkAdventure.

**More options** holds two settings:

**Activate end to end encryption** encrypts the messages of the room using end-to-end encryption.
It means nobody except the participants of the room can read the messages. Not even the WorkAdventure server administrators.
Once a room has encryption enabled, it cannot be disabled.

**Visibility of previous messages** decides what part of the chat history is visible to new users joining the room.

- **Messages sent after joining are visible** (the default): new users can only read the messages sent after they joined the room.
- **Messages sent after being invited are visible**: new users can read the messages sent after they were invited to the room, even if they did not join the room at that time.
- **All messages are visible**: new users can read the entire chat history.

:::info
If you are using the SAAS version of WorkAdventure, there is another way to create a Matrix room that [automatically
binds members to a room based on their tags](/admin/chat/matrix-admin-managed-rooms).
:::

### Folders

Rooms can be organized in folders. To create a folder, click **…** next to **Group Conversations**, then
**Create new folder**. The **…** menu of a folder creates rooms and folders inside it.

The folder notion in WorkAdventure is usually called a "space" in other Matrix client.

### Invitations

In order to open a chat with another user in your WorkAdventure world, you need to invite them to a chat room.
For a one-to-one conversation, use the [user list](../user-list.md#sending-a-message) instead: it creates the room for you.
A room that is not open to the members of a folder also needs invitations: nobody can join it without one.
To invite somebody to an existing room, click the ⓘ button at the top of the chat, then **Participants**.

Invited users will receive a notification in the chat room list and they can accept or decline the invitation.

## Sharing files

You can send files in any chat room, and in the proximity chat. In chat rooms, files stay in the room history. In the
proximity chat, they go directly to the people around you and are not stored. See [Sharing files](file-sharing.md).

## User list

The user list shows everyone in your world, grouped by map, and lets you walk up to them, locate them or send them a
message. See [Finding people: the user list](../user-list.md).

## Meeting invitations
WorkAdventure allows users to invite other users to join their meeting directly from the chat interface.

### Inviting users to meetings

You can invite other users to join your current meeting in two ways:

- In the user list, click **…** next to the user, then **Invite**
- Click the user's Woka on the map (or their name in the user list) to open their card, then **Invite**

When you send an invitation, a sound notification will play to confirm the invitation was sent.

### Receiving meeting invitations
When another user invites you to their meeting, you will see a popup notification with:

The name of the user inviting you
An "Accept" button to join the meeting
A "Decline" button to reject the invitation
If you accept the invitation, you will automatically move to join the meeting with the inviting user. If they are on another map, you are first taken to their map.

### Rate limits and restrictions
To prevent spam, meeting invitations have the following limits:
- Each user can send a maximum of 3 invitation requests to the same user per 10 minutes
- The system allows a maximum of 50 total invitation requests per user per 10 minutes
- If you reach these limits, you will see a notification asking you to try again later

### Notifications
You will receive toast notifications for:
- When your invitation is accepted by another user
- When your invitation is declined by another user
- When you reach the rate limit for invitations

## End-to-end encryption

End-to-end encryption brings the highest level of security, ensuring that even WorkAdventure administrators cannot read 
your messages. However, this means users become responsible for keeping their encryption key safe.

The first time you use encryption, WorkAdventure generates an encryption key that can be saved using a recovery passphrase.
Be sure to store this key securely or remember the recovery passphrase.

Since the encryption key is stored in your browser and never reaches WorkAdventure servers, if you access WorkAdventure 
from another browser, you'll need to provide this encryption key again to read your message history.
While **Encrypted messages are locked** is shown at the bottom of the chat, click **Set up**, then choose:

- **Use another device** to compare emojis with a device where you are already signed in,
- **Use your security passphrase** to type your passphrase or your recovery key.

To keep WorkAdventure simple and avoid burdening first-time users, encryption is not enabled by default when you create 
a room or chat with a user. Enabling encryption is as easy as checking the **Activate end to end encryption** box, under
**More options**, when creating a room.

Please note that if you receive a message while you're away, WorkAdventure will send a **notification email**. In encrypted 
rooms, WorkAdventure cannot include a conversation snippet in the email because we can't decrypt the content. 
Therefore, we advise enabling end-to-end encryption only if you truly need the added level of privacy.

### Resetting Your Key Storage

If you need to reset your key storage, you can do so via the **Reset your key storage** button of the **Chat settings**
(the gear icon at the top of the chat). However, proceed with caution:

**Only proceed if you have no other device with which to verify your session.**

Resetting the key storage will remove your current session and all trusted users. You could lose access to some past messages, and you will no longer be recognized as a trusted user. Make sure you fully understand the consequences of this action before proceeding.
