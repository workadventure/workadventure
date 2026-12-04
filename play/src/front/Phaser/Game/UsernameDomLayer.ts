import * as Phaser from "phaser";
import type { UsernameDisplay } from "../Components/UsernameDisplay";
import { waScaleManager, WaScaleManagerEvent } from "../Services/WaScaleManager";
import { DEPTH_INGAME_TEXT_INDEX } from "./DepthIndexes";
import type { GameScene } from "./GameScene";

// Side of the square probe used to measure the ancestor scale. Large enough that sub-pixel rounding
// on the measured on-screen size is negligible.
const SCALE_PROBE_SIZE = 100;
// When one game pixel is smaller than one screen pixel (zoomed-out), we zoom out the Woka names, but only up to
// CORRECTION_RATE. After that, the names stay at their current screen size even if we zoom out more (to keep the text
// readable).
const CORRECTION_RATE = 0.65;
// While the zoom keeps changing, names are only rescaled through their CSS transform (compositor only). Their real
// layout size, which re-lays out and re-rasterizes every name, is applied once the zoom has been still this long.
const ZOOM_SETTLE_DELAY_MS = 150;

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
    // The zoom is the same for every name, so the layer follows it once for all of them.
    private readonly usernames = new Set<UsernameDisplay>();
    private displayScale = UsernameDomLayer.computeDisplayScale(waScaleManager.zoomModifier);
    private transformPending = false;
    private zoomSettleTimeout: ReturnType<typeof setTimeout> | undefined;

    private readonly onZoomChanged = (zoomModifier: number): void => {
        this.displayScale = UsernameDomLayer.computeDisplayScale(zoomModifier);
        // The layer's on-screen scale changes with the zoom: applyStyles() measures it again once the zoom settles.
        this.invalidateAncestorScale();
        // Several wheel events can arrive in one frame: rescale the names once, in the frame Phaser renders.
        if (!this.transformPending) {
            this.transformPending = true;
            this.scene.events.once(Phaser.Scenes.Events.RENDER, () => {
                this.transformPending = false;
                for (const username of this.usernames) {
                    username.applyTransform();
                }
            });
        }
        clearTimeout(this.zoomSettleTimeout);
        this.zoomSettleTimeout = setTimeout(() => {
            this.zoomSettleTimeout = undefined;
            for (const username of this.usernames) {
                username.applyStyles();
            }
        }, ZOOM_SETTLE_DELAY_MS);
    };

    private static computeDisplayScale(zoomModifier: number): number {
        return Math.max(zoomModifier > 0 ? CORRECTION_RATE / zoomModifier : 1, 1);
    }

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

        scene.game.events.on(WaScaleManagerEvent.ZoomChanged, this.onZoomChanged);
    }

    public setVisible(visible: boolean): void {
        this.domElement.setVisible(visible);
    }

    public addUsername(username: UsernameDisplay, element: HTMLDivElement): void {
        this.usernames.add(username);
        this.container.appendChild(element);
    }

    public removeUsername(username: UsernameDisplay, element: HTMLDivElement): void {
        this.usernames.delete(username);
        element.remove();
    }

    /**
     * How much the names are enlarged on screen to stay readable when zoomed out. Same for every name.
     */
    public getDisplayScale(): number {
        return this.displayScale;
    }

    /**
     * Marks the measured ancestor scale as stale so it is re-measured on the next read. Call this
     * whenever the camera zoom or the display (resize, device pixel ratio change) may have changed.
     */
    public invalidateAncestorScale(): void {
        this.ancestorScaleStale = true;
    }

    /**
     * The scale the DOM layer currently applies to its children on screen, measured from the probe.
     * Measurement is lazy and cached: the (potentially layout-forcing) `getBoundingClientRect` runs
     * at most once per invalidation, shared by every username. Read it at render time, once Phaser
     * has applied the layer's transform for the current frame.
     */
    public getAncestorScale(): number {
        if (this.ancestorScaleStale) {
            const width = this.scaleProbe.getBoundingClientRect().width;
            // Guard against a 0 measurement (layer not laid out yet): keep the previous value and
            // stay stale so we re-measure later.
            if (width > 0) {
                this.ancestorScale = width / SCALE_PROBE_SIZE;
                this.ancestorScaleStale = false;
            }
        }
        return this.ancestorScale;
    }

    public destroy(): void {
        clearTimeout(this.zoomSettleTimeout);
        this.scene.game.events.off(WaScaleManagerEvent.ZoomChanged, this.onZoomChanged);
        this.usernames.clear();
        this.domElement.destroy();
    }
}
