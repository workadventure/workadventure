# GameScene refactoring plan

> [!NOTE]
> This is a proposal. Nothing described under "Target" exists yet. The figures and line links were taken at commit
> `eef6e4d` (December 22, 2026).

[`GameScene.ts`](../../../play/src/front/Phaser/Game/GameScene.ts) is 4,952 lines long. This document explains what it
is responsible for, what should move out, what should stay, and in which order to do it.

**In short:** split it, in small pull requests and without changing its public API, and keep `GameScene` as the
coordinator. Unify the cleanup first, move the scripting API next, and leave the connection sequence for last. The file
should end up around 2,000 lines (an estimate).

## What GameScene does today

The class has 125 methods, for 4,247 lines:

| Responsibility                              | Lines | Where it should go                |
| ------------------------------------------- | ----: | --------------------------------- |
| Scripting API                               |   923 | `ScriptingApi`                    |
| Connecting and joining the room             |   577 | `RoomSession`, last               |
| Preparing the scene (`preload`, `create`)   |   565 | stays                             |
| Map and tiles                               |   303 | `MapLoader`                       |
| Accessors, sounds, zoom, miscellaneous      |   275 | stays: public facade              |
| Reactions to stores                         |   273 | `RoomSession` and small functions |
| Moving the player along a path              |   202 | `PlayerNavigator`                 |
| Changing map, error screens                 |   179 | stays                             |
| Remote players                              |   175 | `RemotePlayers`                   |
| Cleanup                                     |   163 | stays, made shorter by `Lifetime` |
| `update()` loop                             |   162 | stays, delegates                  |
| Conversation bubbles                        |   162 | `ConversationBubbles`             |
| Sending the position and the viewport       |   146 | `PositionPublisher`               |
| Extension modules, map editor opened by URL |   142 | small functions                   |

## The main problem is the hidden order

The length matters less than the fact that nothing in the code says what exists at which moment:

- 74 of the 124 fields can be empty: 35 are declared with `!`, 39 are optional.
- Cleanup goes through 10 different mechanisms, plus 35 `unregisterAnswerer` calls listed by hand.
- No unit test instantiates `GameScene`.
- It is the most modified file of the front: 71 commits in six months. The next one has 33.

Four steps fill the fields at startup. The scene can be closed during any of them, and only one place checks for it:

```mermaid
flowchart TB
    preload["<b>preload</b><br/>84 scripting API handlers,<br/>before the map and the player exist"]
    create["<b>create</b><br/>17 fields: map, camera,<br/>inputs, pathfinding"]
    connect["<b>connect</b><br/>16 fields: connection,<br/>CurrentPlayer, spaces, follow"]
    check{"only check<br/>of cleanupDone"}
    joinRoom["<b>joinRoom</b><br/>10 fields: variables,<br/>chat, megaphone"]
    ready(["scene ready"])
    preload -->|map loaded| create
    create -->|opens the socket| connect
    connect -->|socket, scripts and entities ready| check
    check --> joinRoom
    joinRoom -->|textures loaded| ready
```

## Target

`GameScene` coordinates, the components do the work. The files that use the scene today see no difference.

```mermaid
flowchart TB
    users["66 files import GameScene:<br/>Svelte, chat, WebRTC, map editor, tests"]
    scene["<b>GameScene</b><br/>Phaser hooks, order of update(),<br/>map changes, public facade"]
    session["<b>RoomSession</b><br/>connection, player, spaces, chat:<br/>never undefined"]
    scripting["<b>ScriptingApi</b><br/>one module per domain"]
    navigator["<b>PlayerNavigator</b><br/>paths, reroutes,<br/>personal desk"]
    publisher["<b>PositionPublisher</b><br/>position, viewport"]
    remote["<b>RemotePlayers</b><br/>remote Wokas,<br/>interpolation"]
    bubbles["<b>ConversationBubbles</b><br/>bubbles,<br/>current bubble"]
    loader["<b>MapLoader</b><br/>WAM, TMJ, tilesets"]
    users -->|same API as today| scene
    scene -->|creates once connected| session
    scene -->|registers| scripting
    scene -->|moveTo| navigator
    scene -->|hasMoved| publisher
    scene -->|step| remote
    scene -->|step| bubbles
    scene -->|mount| loader
    bubbles -.->|reads positions| remote
```

`ConversationBubbles` reads the positions of `RemotePlayers`, never the other way around. `ScriptingApi` goes through the
facade of `GameScene`, like any outside caller.

### The order of update() stays in one place

The steps of a frame depend on each other, so `GameScene` keeps calling them directly, without an event bus:

1. Recompute the camera offset: `GameScene`
2. Move the player, or the camera in the map editor: `GameScene`
3. Apply arrivals, moves, detail updates and departures: `RemotePlayers.applyPending()`
4. Apply created, updated and deleted bubbles: `ConversationBubbles.applyPending()`
5. Interpolate the positions of remote players: `RemotePlayers.interpolate()`
6. Redraw the bubbles affected by a move: `ConversationBubbles.step()`

### Nested lifetimes replace the fields that may be empty

Each level receives the previous one in its constructor, so the compiler checks the order:

```mermaid
flowchart LR
    subgraph map["Map"]
        m["<i>from create() to the cleanup</i><br/>collisions, camera,<br/>inputs, pathfinding"]
        subgraph sess["RoomSession"]
            s["<i>receives the map and the open socket</i><br/>connection, CurrentPlayer,<br/>spaces, follow, emotes"]
            subgraph joined["Joined room"]
                j["<i>receives the session and roomJoined</i><br/>variables, proximity chat,<br/>megaphone, store subscriptions"]
            end
        end
    end
    m --> s --> j
```

## What moves out

| Component             | What it takes over                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Why                                                                                                               | Risk   |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- | ------ |
| `ScriptingApi`        | [`listenToIframeEvents`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2978), split by domain                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | A fifth of the file, with only 17 lines changed in six months: few conflicts. Covered by the scripting e2e tests. | Low    |
| Small functions       | [`AudioContext` state](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2362), [extension modules](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2669), [map editor by URL](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L3961), [new media device](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2862), two toasts | Unrelated to Phaser.                                                                                              | Low    |
| `PlayerNavigator`     | [`moveTo`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4103), [blocked destinations](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4156), [`walkToMoveTarget`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4058), [personal desk](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4228)                        | Recent and subtle code that only needs the map, the pathfinding and the player.                                   | Low    |
| `PositionPublisher`   | [`pushPlayerPosition`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4396), [viewport](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L1730)                                                                                                                                                                                                                                                                                                                                                       | Pure logic, easy to test.                                                                                         | Low    |
| `RemotePlayers`       | [`doAddPlayer`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4469), [moves](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4625), spatial index, interpolation                                                                                                                                                                                                                                                                                                                                   | Critical for performance, without a direct test today.                                                            | Medium |
| `ConversationBubbles` | [`doShareGroupPosition`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4695), [avatars](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L1572), [facing the bubble](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4663)                                                                                                                                                                                     | Four methods change the current bubble. It needs one owner.                                                       | Medium |
| `MapLoader`           | [`onMapLoad`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L1933), [TMJ](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L1919), [`loadTileset`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L3588), tile animations                                                                                                                                                                                       | One way to mount a map, for `create` and `loadTileset`.                                                           | Medium |
| `RoomSession`         | [`connect`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2086), [`joinRoom`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2428), [`subscribeToStores`](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2737)                                                                                                                                                                                             | Removes many of the fields that may be empty.                                                                     | High   |

> [!WARNING]
> `ScriptingApi` is registered in `preload`, before the map and the player exist, and `loadTileset` replaces
> `gameMapFrontWrapper` later on. Its modules must read these objects when they are called, not receive them once.

### Lifetime, the first building block

`registerAnswerer` throws when a key is already registered. Forgetting one `unregisterAnswerer` in the list therefore
breaks the `preload` of the next map. With `Lifetime`, registering and unregistering go together (`AnswererCallback` has
to be exported from `IframeListener.ts`):

```ts
export class Lifetime {
    private cleanups: Array<() => void> = [];
    private closed = false;

    /** Once closed, cleans up right away: nothing outlives the scene. */
    add(cleanup: () => void): void {
        if (this.closed) cleanup();
        else this.cleanups.push(cleanup);
    }

    answer<T extends keyof IframeQueryMap>(key: T, callback: AnswererCallback<T>): void {
        if (this.closed) return;
        iframeListener.registerAnswerer(key, callback);
        this.add(() => iframeListener.unregisterAnswerer(key));
    }

    close(): void {
        this.closed = true;
        for (const cleanup of this.cleanups.splice(0)) cleanup();
    }
}
```

`cleanupClosingScene` keeps the sensitive order explicit, for example stopping the megaphone before `BroadcastService`.

## What stays in GameScene

- **The Phaser hooks and `update()`.** The order of the steps is the real responsibility of the scene.
- **The public API.** At least 43 files read `.connection` and 22 read `.CurrentPlayer`. The accessors stay and delegate.
  Migrating the callers is another project.
- **Map changes.** `onMapExit` and `createSuccessorGameScene` drive `scene.start`, `stop` and `remove`: few lines, very
  sensitive.
- **Zoom and mouse wheel.** About thirty lines that already delegate to `CameraManager`.

Two things to avoid: moving code into `GameManager` or `GameMapFrontWrapper` (already 1,700 lines), which would only move
the problem, and adding a dependency injection framework. Classes with a short constructor are enough, as `FollowManager`
already shows.

## Bugs found while reading

| Bug                                                                                                                                                                        | Where                                                                                                                                               | Status                                                                                                  |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| If the very first move goes down, no position is sent until the player stops or turns: `lastSentTick` is still `undefined`, and down is the default direction.             | [L4414](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4414) | Reproduced by running the extracted method: 0 positions sent in 3 seconds, against 15 when moving right |
| `loadTileset` creates a new `GameMapFrontWrapper` without calling `initialize()` or `initializeAreaManager()` again. On a WAM map, entities and areas should stop working. | [L3652](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L3652) | Found by reading, to be reproduced                                                                      |
| `connect` does not check `cleanupDone`. If a script changes map while connecting, the socket opens for a closed scene.                                                     | [L2095](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2095) | Found by reading, to be reproduced                                                                      |
| An extension module that cannot be found prevents the next ones from loading: `return` instead of `continue`.                                                              | [L2678](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L2678) | Found by reading                                                                                        |
| `onPlayerMovementEnded` callbacks run on every move, not only at the end.                                                                                                  | [L4322](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L4322) | Found by reading, intent to be confirmed                                                                |

## Order of the pull requests

Each step can be merged on its own, and we can stop after any of them.

1. **Fix the bugs, except `loadTileset`, and remove dead code** (fields that are never read, two empty subscriptions,
   commented blocks). Done when each fix has a test.
2. **Add `Lifetime`.** Done when `cleanupClosingScene` has no `unregisterAnswerer` left.
3. **Move `ScriptingApi`**, one pull request per group of domains. `loadTileset` waits for step 7. Done when the
   `scripting_*`, `iframe_script` and `api_players` e2e tests pass.
4. **Move the small functions.** Done when `connect` no longer deals with audio.
5. **Move `PlayerNavigator` and `PositionPublisher`.** Done when unit tests cover a blocked path and the first move.
6. **Move `RemotePlayers`, then `ConversationBubbles`.** `MapPlayersByKey` stays available on the scene. `RemotePlayers`
   returns the players who stopped, and the scene passes them to the bubbles. Done when `update()` fits on one screen.
7. **Move `MapLoader`.** Done when `loadTileset` works on a WAM map.
8. **Create `RoomSession`**, with a check after each wait. Done when reconnecting and changing map are tested during each
   step.

Three rules for every pull request: a move changes no behavior, the public API of `GameScene` stays the same, and an
extracted component comes with its unit tests and receives only what it uses.

## Open questions

- **Remove the Tiled "computer" objects?** The code calls itself [superseded and probably wrong](https://github.com/workadventure/workadventure/blob/eef6e4df987c3adb1c0cf6d8e9dcfeda6a1bb1ce/play/src/front/Phaser/Game/GameScene.ts#L1992). Suggestion:
  remove it, after checking that no map in use relies on it.
- **Go as far as `RoomSession`?** It brings the most and risks the most. Suggestion: decide after step 7.
- **What does `onPlayerMovementEnded` promise?** External modules may rely on the current behavior. Suggestion: make it
  match its name, after checking them.
