import { get } from "svelte/store";
import type { PlayAudioPropertyData } from "@workadventure/map-editor";
import {
    audioManagerFileStore,
    audioManagerVisibilityStore,
    audioManagerVolumeStore,
} from "../../../Stores/AudioManagerStore";
import type { GameScene } from "../GameScene";
import type { AreaPropertyHandler } from "./AreaPropertyHandler";
import type { EntityContext, EntityPropertyHandler } from "./EntityPropertyHandler";

export class PlayAudioPropertyHandler
    implements AreaPropertyHandler<PlayAudioPropertyData>, EntityPropertyHandler<PlayAudioPropertyData>
{
    constructor(private readonly scene: GameScene) {}

    /**
     * An entity was activated. Its sound may be meant for every player, so it goes through the entity audio
     * manager, which owns that broadcast.
     */
    public activate(property: PlayAudioPropertyData, { entityId }: EntityContext): void {
        this.scene.getEntityAudioManager().play(entityId, property);
    }

    public canActivate(): boolean {
        return true;
    }

    /** The sound of an area plays while the player is in it. */
    public onEnter(property: PlayAudioPropertyData): void {
        // playAudioLoop is supposedly deprecated. Should we ignore it?
        audioManagerFileStore.playAudio(property.audioLink, this.scene.getMapUrl(), property.volume);
        audioManagerVisibilityStore.set("visible");
    }

    public onUpdate(oldProperty: PlayAudioPropertyData, property: PlayAudioPropertyData): void {
        audioManagerFileStore.unloadAudio();
        audioManagerFileStore.playAudio(property.audioLink, this.scene.getMapUrl(), property.volume);
    }

    public onLeave(): void {
        if (get(audioManagerFileStore) != "") audioManagerVolumeStore.stopSound(true);
        if (get(audioManagerFileStore) != "") audioManagerFileStore.unloadAudio();
        audioManagerVisibilityStore.set("hidden");
    }
}
