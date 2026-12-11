/* eslint-disable @typescript-eslint/ban-ts-comment */
import * as Phaser from "phaser";
import { SKIP_RENDER_OPTIMIZATIONS } from "../../Enum/EnvironmentVariable";
import { ResizableScene } from "../Login/ResizableScene";
import { countRender, isPerfFlagOn } from "../../Utils/PerfFlags";

/** Minimum time between two game steps with the `cap60` perf flag: 60 steps (hence renders) per second at most. */
const MIN_STEP_INTERVAL = 1000 / 60;

/**
 * A specialization of the main Phaser Game scene.
 * It comes with an optimization to skip rendering.
 *
 * Beware, the "step" function might vary in future versions of Phaser.
 *
 * It also automatically calls "onResize" on any scenes extending ResizableScene.
 */
export class Game extends Phaser.Game {
    private _isDirty = false;
    private nextStepTime = 0;
    private skippedDelta = 0;

    constructor(GameConfig: Phaser.Types.Core.GameConfig) {
        super(GameConfig);

        this.scale.on(Phaser.Scale.Events.RESIZE, () => {
            for (const scene of this.scene.getScenes(true)) {
                if (scene instanceof ResizableScene) {
                    scene.onResize();
                }
            }
        });
    }

    public step(time: number, delta: number) {
        // @ts-ignore
        if (this.pendingDestroy) {
            // @ts-ignore
            return this.runDestroy();
        }

        if (this.isPaused) {
            return;
        }

        // Phaser's own `fps.limit` is not used: it hands its leftover time to the step and carries it over too, so the
        // physics runs up to 40% too fast. Skipped frames add their delta up instead, and the next step gets exactly it.
        // The 1 ms tolerance keeps a 60 Hz screen from dropping frames on timestamp jitter.
        if (isPerfFlagOn("cap60")) {
            if (time < this.nextStepTime - 1) {
                this.skippedDelta += delta;
                return;
            }
            this.nextStepTime =
                time - this.nextStepTime > MIN_STEP_INTERVAL
                    ? time + MIN_STEP_INTERVAL
                    : this.nextStepTime + MIN_STEP_INTERVAL;
        }
        delta += this.skippedDelta;
        this.skippedDelta = 0;

        const eventEmitter = this.events;

        //  Global Managers like Input and Sound update in the prestep

        eventEmitter.emit(Phaser.Core.Events.PRE_STEP, time, delta);

        //  This is mostly meant for user-land code and plugins

        eventEmitter.emit(Phaser.Core.Events.STEP, time, delta);

        //  Update the Scene Manager and all active Scenes

        this.scene.update(time, delta);

        //  Our final event before rendering starts

        eventEmitter.emit(Phaser.Core.Events.POST_STEP, time, delta);

        // This "if" is the changed introduced by the new "Game" class to avoid rendering unnecessarily.
        if (SKIP_RENDER_OPTIMIZATIONS || isPerfFlagOn("alwaysRender") || this.isDirty()) {
            countRender();
            const renderer = this.renderer;

            //  Run the Pre-render (clearing the canvas, setting background colors, etc)

            renderer.preRender();

            eventEmitter.emit(Phaser.Core.Events.PRE_RENDER, renderer, time, delta);

            //  The main render loop. Iterates all Scenes and all Cameras in those scenes, rendering to the renderer instance.

            this.scene.render(renderer);

            //  The Post-Render call. Tidies up loose end, takes snapshots, etc.

            renderer.postRender();

            //  The final event before the step repeats. Your last chance to do anything to the canvas before it all starts again.

            eventEmitter.emit(Phaser.Core.Events.POST_RENDER, renderer, time, delta);
        } else {
            // @ts-ignore
            this.scene.isProcessing = false;
        }
    }

    private isDirty(): boolean {
        if (this._isDirty) {
            this._isDirty = false;
            return true;
        }

        //  Loop through the scenes in forward order
        for (let i = 0; i < this.scene.scenes.length; i++) {
            const scene = this.scene.scenes[i];
            const sys = scene.sys;

            if (
                sys.settings.visible &&
                sys.settings.status >= Phaser.Scenes.LOADING &&
                sys.settings.status < Phaser.Scenes.SLEEPING
            ) {
                // @ts-ignore
                if (typeof scene.isDirty === "function") {
                    // A paused tween changes nothing on screen: counting it would redraw every frame for as long as it
                    // exists (the walk destination marker keeps one, paused, for the whole game).
                    // @ts-ignore
                    const isDirty = scene.isDirty() || scene.tweens.getTweens().some((tween) => tween.isPlaying());
                    if (isDirty) {
                        return true;
                    }
                } else {
                    return true;
                }
            }
        }

        return false;
    }

    /**
     * Marks the game as needing to be redrawn.
     */
    public markDirty(): void {
        this._isDirty = true;
    }

    /**
     * Return the first scene found in the game
     */
    public findAnyScene(): Phaser.Scene {
        return this.scene.getScenes()[0];
    }
}
