import * as Phaser from "phaser";
import { ResizableScene } from "../Login/ResizableScene";
import { SKIP_RENDER_OPTIMIZATIONS } from "../../Enum/EnvironmentVariable";

import GameObject = Phaser.GameObjects.GameObject;

/**
 * A scene that can track its dirty/pristine state.
 */
export abstract class DirtyScene extends ResizableScene {
    private isAlreadyTracking = false;
    protected dirty = true;
    private objectListChanged = true;
    private physicsEnabled = false;
    private lastCameraOffsetX = 0;
    private lastCameraOffsetY = 0;
    private dirtyOnNextPostUpdate = false;

    /**
     * Track all objects added to the scene and adds a callback each time an animation is added.
     * Whenever an object is added, removed, or when an animation is played, the dirty state is set to true.
     *
     * Note: this does not work with animations from sprites inside containers.
     */
    protected trackDirtyAnims(): void {
        if (this.isAlreadyTracking || SKIP_RENDER_OPTIMIZATIONS) {
            return;
        }
        this.isAlreadyTracking = true;
        const trackAnimationFunction = this.trackAnimation.bind(this);
        this.sys.updateList.on(Phaser.Structs.Events.PROCESS_QUEUE_ADD, (gameObject: GameObject) => {
            this.objectListChanged = true;
            gameObject.on(Phaser.Animations.Events.ANIMATION_UPDATE, trackAnimationFunction);
        });
        this.sys.updateList.on(Phaser.Structs.Events.PROCESS_QUEUE_REMOVE, (gameObject: GameObject) => {
            this.objectListChanged = true;
            gameObject.removeListener(Phaser.Animations.Events.ANIMATION_UPDATE, trackAnimationFunction);
        });

        this.events.on(Phaser.Scenes.Events.RENDER, () => {
            this.objectListChanged = false;
            this.dirty = false;
        });

        this.physics.disableUpdate();
        this.events.on(Phaser.Scenes.Events.POST_UPDATE, () => {
            let objectMoving = false;
            for (const body of this.physics.world.bodies.values()) {
                if (body.velocity.x !== 0 || body.velocity.y !== 0) {
                    this.objectListChanged = true;
                    objectMoving = true;
                    if (!this.physicsEnabled) {
                        this.physics.enableUpdate();
                        this.physicsEnabled = true;
                    }
                    break;
                }
            }
            if (!objectMoving && this.physicsEnabled) {
                this.physics.disableUpdate();
                this.physicsEnabled = false;
            }

            if (
                this.cameras.main.scrollX !== this.lastCameraOffsetX ||
                this.cameras.main.scrollY !== this.lastCameraOffsetY
            ) {
                this.dirty = true;
                this.lastCameraOffsetX = this.cameras.main.scrollX;
                this.lastCameraOffsetY = this.cameras.main.scrollY;
            }
        });
    }

    private trackAnimation(): void {
        this.objectListChanged = true;
    }

    public isDirty(): boolean {
        return this.dirty || this.objectListChanged;
    }

    public markDirty(): void {
        // Called once per stepped conversation bubble per frame: register one listener per frame, not one per call.
        // Phaser's EventEmitter removes each fired once-listener by copying the whole POST_UPDATE listener list.
        if (this.dirtyOnNextPostUpdate) {
            return;
        }
        this.dirtyOnNextPostUpdate = true;
        this.events.once(Phaser.Scenes.Events.POST_UPDATE, () => {
            this.dirtyOnNextPostUpdate = false;
            this.dirty = true;
        });
    }

    public onResize(): void {
        this.objectListChanged = true;
    }
}
