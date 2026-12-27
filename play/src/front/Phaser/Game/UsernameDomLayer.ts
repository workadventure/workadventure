import * as Phaser from "phaser";
import { DEPTH_INGAME_TEXT_INDEX } from "./DepthIndexes";
import type { GameScene } from "./GameScene";

// Side of the square probe used to measure the ancestor scale. Large enough that sub-pixel rounding
// on the measured on-screen size is negligible.
const SCALE_PROBE_SIZE = 100;
// A name that starts talking while this many names talk (itself included) draws its sound waves as one ")))" image per
// side instead of three arcs fading on their own: 3 compositor layers per name instead of 8, whose style and layer
// updates cost the main thread about 0.15 ms per talker per frame (see .sonar-light in style.css). So at most 2 names
// draw the full waves at a time.
const MANY_TALKERS = 3;

export class UsernameDomLayer {
    private readonly container: HTMLDivElement;
    private readonly domElement: Phaser.GameObjects.DOMElement;
    // A hidden, fixed-size element living in the same container as the usernames. Phaser scales this
    // container to follow the camera, so the probe's measured on-screen width divided by its layout
    // width gives the exact scale the DOM layer applies on screen (`ancestorScale`). We measure it
    // rather than derive it from zoomModifier/actualZoom because the real value depends on the camera
    // zoom AND devicePixelRatio in a way those numbers do not capture (see UsernameDisplay).
    private readonly scaleProbe: HTMLDivElement;
    private ancestorScale = 1;
    private ancestorScaleStale = true;
    private talkers = 0;

    constructor(private readonly scene: GameScene) {
        this.container = document.createElement("div");
        this.container.style.position = "relative";
        this.container.style.pointerEvents = "none";
        this.container.style.overflow = "visible";

        this.scaleProbe = document.createElement("div");
        this.scaleProbe.style.position = "absolute";
        this.scaleProbe.style.top = "0";
        this.scaleProbe.style.left = "0";
        this.scaleProbe.style.width = `${SCALE_PROBE_SIZE}px`;
        this.scaleProbe.style.height = `${SCALE_PROBE_SIZE}px`;
        this.scaleProbe.style.visibility = "hidden";
        this.scaleProbe.style.pointerEvents = "none";
        this.container.appendChild(this.scaleProbe);

        this.domElement = scene.add.dom(0, 0, this.container).setOrigin(0, 0).setDepth(DEPTH_INGAME_TEXT_INDEX);

        this.domElement.pointerEvents = "none";

        // Registered before any username exists, so it runs before the usernames' own RENDER listeners
        // and they read the fresh value.
        scene.events.on(Phaser.Scenes.Events.RENDER, this.measureAncestorScale);
    }

    public setVisible(visible: boolean): void {
        this.domElement.setVisible(visible);
    }

    public addUsername(usernameDisplayElement: HTMLDivElement): void {
        this.container.appendChild(usernameDisplayElement);
    }

    /**
     * Counts the talking names, and tells whether one that starts talking now draws the light sound waves.
     */
    public countTalker(talking: boolean): boolean {
        this.talkers += talking ? 1 : -1;
        return this.talkers >= MANY_TALKERS;
    }

    /**
     * Marks the measured ancestor scale as stale so it is re-measured at the next render. Call this
     * whenever the camera zoom or the display (resize, device pixel ratio change) may have changed.
     */
    public invalidateAncestorScale(): void {
        this.ancestorScaleStale = true;
    }

    /**
     * The scale the DOM layer applies to its children on screen, as last measured from the probe.
     * Never measures: reading it outside render time (e.g. a username built from a timer) would
     * force a layout of every username, and could catch the transform of before a zoom change.
     */
    public getAncestorScale(): number {
        return this.ancestorScale;
    }

    /**
     * Re-measures at most once per invalidation, at render time: Phaser has applied the layer's
     * transform for this frame by then. `getBoundingClientRect` may force a layout.
     */
    private readonly measureAncestorScale = (): void => {
        if (!this.ancestorScaleStale) {
            return;
        }
        const width = this.scaleProbe.getBoundingClientRect().width;
        // Guard against a 0 measurement (layer not laid out yet): keep the previous value and
        // stay stale so we re-measure later.
        if (width > 0) {
            this.ancestorScale = width / SCALE_PROBE_SIZE;
            this.ancestorScaleStale = false;
        }
    };

    public destroy(): void {
        this.scene.events.off(Phaser.Scenes.Events.RENDER, this.measureAncestorScale);
        this.domElement.destroy();
    }
}
