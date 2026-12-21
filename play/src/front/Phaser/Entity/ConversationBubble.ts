import * as Phaser from "phaser";
import { Subject } from "rxjs";
import type { Movable, PositionInterface } from "@workadventure/shared-utils";
import type { GameScene } from "../Game/GameScene";
import { DEPTH_CONVERSATION_BUBBLE_INDEX } from "../Game/DepthIndexes";
import { MINIMUM_DISTANCE } from "../../Enum/EnvironmentVariable";
import type { Character } from "./Character";
import { RemotePlayer } from "./RemotePlayer";

import Graphics = Phaser.GameObjects.Graphics;
import Vector2 = Phaser.Math.Vector2;
import Linear = Phaser.Math.Linear;
import Spline = Phaser.Curves.Spline;

/** Angular samples of the radius (higher = smoother). MUST match the `SEG` constant in FRAG_SHADER. */
const SEGMENTS = 64;
// cos and sin of each sample's angle, computed once: step() and the Graphics renderer run for every moving bubble on
// every frame.
const SEGMENT_COS = Float64Array.from({ length: SEGMENTS }, (_, s) => Math.cos((s / SEGMENTS) * Math.PI * 2));
const SEGMENT_SIN = Float64Array.from({ length: SEGMENTS }, (_, s) => Math.sin((s / SEGMENTS) * Math.PI * 2));
/** Max deformation per avatar (px). Also used to size the WebGL render quad. */
const BUBBLE_AMP = 20;
/** Fall-off distance of an avatar's influence (px). */
const INFLUENCE_FALLOFF = 40;
/** How far from its center an avatar still reshapes a bubble (px). The same for every bubble. */
export const CONVERSATION_BUBBLE_INFLUENCE_RADIUS = MINIMUM_DISTANCE + INFLUENCE_FALLOFF * 2;

/**
 * Fragment shader that draws the jelly bubble directly on the GPU (WebGL renderer only).
 *
 * The bubble is a closed blob defined by SEGMENTS radii around its center. That is a radial
 * signed-distance field: for a fragment at distance `r` and angle `θ` from the center, it is "inside"
 * when `r < R(θ)` and on the outline when `|r - R(θ)|` is small. The per-angle radius `R(θ)` is read
 * from a tiny SEGMENTSx1 data texture (16-bit radius encoded in the R/G channels) and interpolated with a
 * periodic Catmull-Rom to reproduce the smoothness of the Catmull-Rom spline of the Graphics renderer.
 *
 * The CPU only writes SEGMENTS texels per moving bubble; the GPU draws the shape, so there is no path to
 * triangulate and stroke every frame. It is also resolution-independent, so the outline stays crisp at
 * any camera zoom.
 *
 * Note: GLSL ES 1.00 (Phaser 4 runs a WebGL1 context) forbids indexing a uniform array with a
 * non-constant index in a fragment shader, hence the data-texture lookup rather than a
 * `uniform float[SEG]`.
 */
const FRAG_SHADER = `
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

// 0,1 is the top-left of the quad, 1,0 is the bottom-right (note: y is flipped vs world space).
varying vec2 outTexCoord;

uniform sampler2D uRadii; // SEGx1, 16-bit radius per angle: R = high byte, G = low byte
uniform float uQuadSize;  // world size of the (square) quad
uniform float uMaxR;      // radius encoding range, in world units (radius = n * uMaxR)
uniform float uAA;        // edge feather in world units (~1 screen pixel)
uniform float uLineW;     // outline width, in world units
uniform vec3 uColor;
uniform float uFillAlpha;
uniform float uLineAlpha;

const float SEG = 64.0; // MUST match SEGMENTS
const float TAU = 6.28318530718;

// Decode the 16-bit radius stored at texture coordinate uv.
float decode(vec2 uv) {
    vec4 t = texture2D(uRadii, uv);
    float n = (t.r * 255.0 * 256.0 + t.g * 255.0) / 65535.0;
    return n * uMaxR;
}

// Radius sample at angular index (wrapped), read at the texel center (NEAREST filtering).
float radiusAt(float idx) {
    float i = mod(idx, SEG);
    return decode(vec2((i + 0.5) / SEG, 0.5));
}

float catmull(float p0, float p1, float p2, float p3, float t) {
    float t2 = t * t;
    float t3 = t2 * t;
    return 0.5 * (
        (2.0 * p1) +
        (-p0 + p2) * t +
        (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 +
        (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3
    );
}

void main() {
    // World-space offset from the bubble center. outTexCoord.y is flipped (top = 1), so undo it
    // to keep the angle consistent with the CPU-side angles used to compute the radii.
    vec2 local = vec2(outTexCoord.x - 0.5, 0.5 - outTexCoord.y) * uQuadSize;
    float r = length(local);

    // Cheap reject for the quad corners that can never be inside the blob.
    if (r > uMaxR + uLineW + uAA) {
        discard;
    }

    float f = fract(atan(local.y, local.x) / TAU) * SEG;
    float i1 = floor(f);
    float frac = f - i1;

    float R = catmull(
        radiusAt(i1 - 1.0),
        radiusAt(i1),
        radiusAt(i1 + 1.0),
        radiusAt(i1 + 2.0),
        frac
    );

    float d = r - R;

    // Fill: solid inside, feathered across the boundary.
    float inside = 1.0 - smoothstep(0.0, uAA, d);
    // Outline: a band of total width uLineW centered on the boundary.
    float lineHalf = uLineW * 0.5;
    float line = 1.0 - smoothstep(lineHalf - uAA, lineHalf + uAA, abs(d));

    float a = inside * uFillAlpha;
    a = mix(a, uLineAlpha, line); // outline drawn over the fill

    if (a <= 0.001) {
        discard;
    }

    // Phaser's shader pipeline blends with premultiplied alpha, so premultiply the colour here
    // (otherwise a translucent fill renders far too opaque).
    gl_FragColor = vec4(uColor * a, a);
}
`;

/** A very small interface for whatever "player" object you use.
 *  Adapt or extend as needed. */
export interface Avatar {
    x: number; // world X
    y: number; // world Y
    inside: boolean; // true ⇢ avatar is already in the conversation
}

// ---------------------------------------------------------------------------
// Rendering strategies
//
// The geometry (radii + center) is computed once in ConversationBubble; only the *drawing* differs
// per renderer. The WebGL strategy draws the blob with a fragment shader (fast, crisp at any zoom).
// The Graphics strategy draws a spline, since shaders require WebGL.
// ---------------------------------------------------------------------------

interface BubbleRenderer {
    /** (Re)draw the bubble for the given center, radii and locked state. */
    render(centerX: number, centerY: number, radii: readonly number[], locked: boolean): void;
    setVisible(visible: boolean): void;
    /** Release any GPU / texture resources. */
    destroy(): void;
}

/** Draws the bubble on the GPU using a fragment shader fed by a small radius data-texture. */
class WebGLBubbleRenderer implements BubbleRenderer {
    private readonly scene: GameScene;
    private readonly renderer: Phaser.Renderer.WebGL.WebGLRenderer;
    private readonly shader: Phaser.GameObjects.Shader;
    private readonly radiusTextureKey: string;
    private readonly radiusTexture: Phaser.Textures.Texture | null;
    /** RGBA texels of the data texture: radius high byte in R, low byte in G, B = 0, A = 255. */
    private readonly radiusBytes = new Uint8Array(SEGMENTS * 4);
    /** Radius encoding range in world units; radii are normalised to [0, 1] against this. */
    private readonly maxR: number;
    private readonly quadSize: number;
    private radii: readonly number[] = [];
    private locked = false;
    private static nextId = 0;

    constructor(scene: GameScene, renderer: Phaser.Renderer.WebGL.WebGLRenderer, x: number, y: number) {
        this.scene = scene;
        this.renderer = renderer;

        // Sized so the blob (radius <= R0 + amp*2) plus its outline always fits inside the quad.
        const quadHalf = MINIMUM_DISTANCE + BUBBLE_AMP * 2 + 2;
        this.quadSize = quadHalf * 2;
        this.maxR = quadHalf;

        // One texture per bubble lifetime, updated in place each frame (no per-frame texture churn).
        // It is made from a byte array, not a canvas: uploading a canvas costs a canvas copy plus a full
        // texImage2D and the texture parameters on each refresh(), for 256 bytes.
        for (let s = 0; s < SEGMENTS; s++) {
            this.radiusBytes[s * 4 + 3] = 255;
        }
        this.radiusTextureKey = `bubble_radii_${WebGLBubbleRenderer.nextId++}`;
        this.radiusTexture = scene.textures.addUint8Array(this.radiusTextureKey, this.radiusBytes, SEGMENTS, 1);
        this.radiusTexture?.setFilter(Phaser.Textures.FilterMode.NEAREST);

        this.shader = scene.add.shader(
            {
                name: "ConversationBubble",
                shaderName: "ConversationBubble",
                fragmentSource: FRAG_SHADER,
                setupUniforms: (setUniform: (name: string, value: unknown) => void) => this.applyUniforms(setUniform),
            },
            x,
            y,
            this.quadSize,
            this.quadSize,
            [this.radiusTextureKey],
        );
        this.shader.setOrigin(0.5); // quad centered on the bubble center
        this.shader.setDepth(DEPTH_CONVERSATION_BUBBLE_INDEX);
    }

    public render(centerX: number, centerY: number, radii: readonly number[], locked: boolean): void {
        this.radii = radii;
        this.locked = locked;
        this.shader.setPosition(centerX, centerY);
        this.uploadRadii();
    }

    public setVisible(visible: boolean): void {
        this.shader.setVisible(visible);
    }

    /** Encode the current radii into the SEGMENTSx1 data texture and re-upload it to the GPU. */
    private uploadRadii(): void {
        const glTexture = this.radiusTexture?.source[0]?.glTexture;
        if (!glTexture) {
            return;
        }

        const bytes = this.radiusBytes;
        const maxR = this.maxR;

        for (let s = 0; s < SEGMENTS; s++) {
            let n = this.radii[s] / maxR;
            n = n < 0 ? 0 : n > 1 ? 1 : n;
            const encoded = Math.round(n * 65535);
            bytes[s * 4] = encoded >> 8; // high byte
            bytes[s * 4 + 1] = encoded & 0xff; // low byte
        }

        // Bound through Phaser's texture-unit tracker so that its cached bindings stay right. Phaser's
        // flipY / premultiply unpack flags change nothing here: one row, and alpha is always 255.
        const gl = this.renderer.gl;
        this.renderer.glTextureUnits.bind(glTexture, 0);
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, SEGMENTS, 1, gl.RGBA, gl.UNSIGNED_BYTE, bytes);
    }

    /** Push per-frame uniforms to the shader. Invoked by Phaser each render. */
    private applyUniforms(setUniform: (name: string, value: unknown) => void): void {
        const zoom = this.scene.cameras.main.zoom || 1;

        setUniform("uRadii", 0); // sampler bound to texture unit 0
        setUniform("uQuadSize", this.quadSize);
        setUniform("uMaxR", this.maxR);
        setUniform("uAA", 1 / zoom); // ~1 screen pixel of feathering, zoom-independent
        setUniform("uLineW", 1); // outline width in world units (matches the Graphics renderer's lineStyle(1))
        setUniform("uColor", this.locked ? [1, 0, 0] : [1, 1, 1]);
        setUniform("uFillAlpha", 0.25);
        setUniform("uLineAlpha", this.locked ? 1 : 0.9);
    }

    public destroy(): void {
        if (this.scene.textures.exists(this.radiusTextureKey)) {
            this.scene.textures.remove(this.radiusTextureKey);
        }
        this.shader.destroy();
    }
}

/**
 * Used when Phaser falls back to the Canvas renderer (shaders need WebGL): draws a Catmull-Rom spline in a
 * Graphics, redrawn in place. It is not baked into a texture once still: the Canvas renderer fills a path natively,
 * so there is no triangulation to save, and a baked DynamicTexture does not show with the Canvas renderer.
 */
class GraphicsBubbleRenderer implements BubbleRenderer {
    private readonly graphics: Graphics;

    constructor(scene: GameScene, x: number, y: number) {
        this.graphics = scene.add.graphics({ x, y }).setDepth(DEPTH_CONVERSATION_BUBBLE_INDEX);
    }

    /**
     * Build Catmull-Rom spline and redraw it in place (local coordinates, relative to the center).
     * Redrawing a Graphics is cheap; generating a texture every frame meant a canvas + a GPU upload per bubble.
     */
    public render(centerX: number, centerY: number, radii: readonly number[], locked: boolean): void {
        // Convert polar samples to Cartesian points
        const pts: Vector2[] = [];
        for (let s = 0; s < SEGMENTS; s++) {
            const r = radii[s];
            pts.push(new Vector2(r * SEGMENT_COS[s], r * SEGMENT_SIN[s]));
        }

        // Create a spline and oversample for smoothness
        const smooth = new Spline(pts).getSpacedPoints(SEGMENTS * 2);

        const graphics = this.graphics.setPosition(centerX, centerY).clear();

        // Apply style based on locked status
        if (locked) {
            graphics.fillStyle(0xff0000, 0.25); // solid fill
            graphics.lineStyle(1, 0xff0000, 1); // crisp outline
        } else {
            graphics.fillStyle(0xffffff, 0.25); // semi-transparent fill
            graphics.lineStyle(1, 0xffffff, 0.9); // crisp outline
        }

        graphics.beginPath();
        graphics.moveTo(smooth[0].x, smooth[0].y);
        for (let i = 1; i < smooth.length; i++) {
            graphics.lineTo(smooth[i].x, smooth[i].y);
        }
        graphics.closePath();
        graphics.fillPath();
        graphics.strokePath();
    }

    public setVisible(visible: boolean): void {
        this.graphics.setVisible(visible);
    }

    public destroy(): void {
        this.graphics.destroy();
    }
}

/** No-op renderer for headless / bot scenes that have no renderer at all. */
class NoopBubbleRenderer implements BubbleRenderer {
    public render(): void {
        // nothing to draw
    }
    public setVisible(): void {
        // nothing to show
    }
    public destroy(): void {
        // nothing to release
    }
}

/** Jelly-like circle that bulges / dimples toward or away from avatars. */
export class ConversationBubble implements Movable {
    // ==== Tunables =========================================================
    private readonly R0 = MINIMUM_DISTANCE; // resting radius (px)
    private readonly lambda = INFLUENCE_FALLOFF; // fall-off distance for influence (px)
    private readonly amp = BUBBLE_AMP; // max deformation per avatar (px)
    // The gap between a radius and its target shrinks by a factor e every easingTimeConstantMs, whatever the frame rate
    // (160 ms is the former 10% of the gap per frame at 60 fps). Easing per frame instead made a bubble animate for the
    // same number of frames at any frame rate: about 3 s at 9 fps, which kept the busiest frames busy.
    private readonly easingTimeConstantMs = 160;
    private readonly stopAnimationThreshold = 1; // As long as one of the radii is further than this from its target (px), the bubble is considered animating.
    private readonly influenceRadius = CONVERSATION_BUBBLE_INFLUENCE_RADIUS;
    private readonly influenceRadiusSquared = this.influenceRadius * this.influenceRadius;

    // ==== Internal state ===================================================
    private center = new Vector2();
    private radii = new Array<number>(SEGMENTS).fill(this.R0);
    private readonly targets = new Float64Array(SEGMENTS); // scratch for step()
    private gameScene: GameScene;
    private locked: boolean;
    private userIds: number[];
    private renderer: BubbleRenderer;
    private readonly movedSubject = new Subject<PositionInterface>();
    /** Emits the new center when the bubble moves. */
    public readonly moved$ = this.movedSubject.asObservable();

    // Whether the bubble is currently wobbling
    private _isAnimating = true;
    private _needsStep = true;

    constructor(scene: GameScene, x: number, y: number, locked: boolean, userIds: number[]) {
        this.gameScene = scene;
        this.center.set(x, y);
        this.locked = locked;
        this.userIds = userIds;

        this.renderer = ConversationBubble.createRenderer(scene, x, y);
        this.renderer.render(x, y, this.radii, locked);
    }

    /** Pick a renderer based on the active Phaser renderer (WebGL shader vs. Canvas Graphics). */
    private static createRenderer(scene: GameScene, x: number, y: number): BubbleRenderer {
        const renderer = scene.renderer;
        if (renderer instanceof Phaser.Renderer.WebGL.WebGLRenderer) {
            return new WebGLBubbleRenderer(scene, renderer, x, y);
        }
        if (renderer instanceof Phaser.Renderer.Canvas.CanvasRenderer) {
            return new GraphicsBubbleRenderer(scene, x, y);
        }
        // No renderer (bots / headless): nothing to draw.
        return new NoopBubbleRenderer();
    }

    /** World X of the bubble center (kept for GameScene which reads `group.x`). */
    public get x(): number {
        return this.center.x;
    }

    /** World Y of the bubble center (kept for GameScene which reads `group.y`). */
    public get y(): number {
        return this.center.y;
    }

    public getPosition(): PositionInterface {
        return { x: this.center.x, y: this.center.y };
    }

    public updateUsers(userIds: number[]): void {
        this.userIds = userIds;
        this._needsStep = true;
    }

    public getInfluenceRadius(): number {
        return this.influenceRadius;
    }

    public containsUserId(userId: number): boolean {
        return this.userIds.includes(userId);
    }

    public getUserIds(): readonly number[] {
        return this.userIds;
    }

    public turnInAvatar(character: Character): Avatar | undefined {
        let userId: number;
        if (character instanceof RemotePlayer) {
            userId = character.userId;
        } else {
            // This is the current player
            const currentUserId = this.gameScene.connection?.getUserId();
            if (currentUserId === undefined) {
                console.warn("ConversationBubble: No user ID found for the current player.");
                return undefined; // No user ID available
            }
            userId = currentUserId;
        }

        if (this.userIds.includes(userId)) {
            return {
                x: character.x,
                y: character.y,
                inside: true, // assume all listed players are inside the bubble
            };
        } else {
            // Is the player close enough to be considered?
            const dx = character.x - this.center.x;
            const dy = character.y - this.center.y;
            const dist = dx * dx + dy * dy;
            if (dist < this.influenceRadiusSquared) {
                return {
                    x: character.x,
                    y: character.y,
                    inside: false, // outside the bubble
                };
            }
        }
        return undefined; // not an avatar to be considered
    }

    /**
     * Call once per frame with the avatars that might affect this bubble.
     * @param delta The time elapsed since the previous frame, in ms.
     */
    public step(avatars: Avatar[], delta: number): void {
        this._needsStep = false;
        this._isAnimating = false; // reset animation state
        this.updateCenterFromInsideAvatars(avatars);
        const ease = 1 - Math.exp(-delta / this.easingTimeConstantMs);

        /* --- 1.  Target radius of each sample ---------------------------- */
        // Avatar by avatar, so the per-avatar terms are computed once, not once per sample.
        const targets = this.targets.fill(this.R0);
        for (const av of avatars) {
            const dx = av.x - this.center.x;
            const dy = av.y - this.center.y;
            const distance = Math.hypot(dx, dy);
            // Unit vector toward the avatar, so that cos(θ - φ) = cos θ · ux + sin θ · uy needs no atan2 or cos.
            // An avatar right on the center points at angle 0, as atan2(0, 0) does.
            const ux = distance > 0 ? dx / distance : 1;
            const uy = distance > 0 ? dy / distance : 0;
            // ±amp depending on whether the avatar is inside or out, fading with its distance to the resting boundary
            const A = av.inside ? +this.amp : -this.amp;
            const weight = ((A * Math.exp(-Math.abs(distance - this.R0) / this.lambda)) / avatars.length) * 2;
            for (let s = 0; s < SEGMENTS; s++) {
                targets[s] += weight * this.angularFalloff(SEGMENT_COS[s] * ux + SEGMENT_SIN[s] * uy, av.inside);
            }
        }

        /* --- 2.  Dampen changes with simple lerp for a jelly feel -------- */
        for (let s = 0; s < SEGMENTS; s++) {
            this.radii[s] = Linear(this.radii[s], targets[s], ease);
            if (Math.abs(targets[s] - this.radii[s]) > this.stopAnimationThreshold) {
                this._isAnimating = true; // still visibly away from its target
            }
        }

        /* --- 3.  Redraw -------------------------------------------------- */
        this.renderer.render(this.center.x, this.center.y, this.radii, this.locked);
        this.gameScene.markDirty();
    }

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    /**
     * Cosine lobe clamped to zero and sharpened: c² for an avatar inside the bubble (a wide bump), c²⁰ for an avatar
     * outside (a narrow dent). Multiplications, not Math.pow: this runs for every sample of every avatar.
     * @param c cos(θ - φ), θ being the sample's angle and φ the avatar's.
     */
    private angularFalloff(c: number, isInside: boolean): number {
        if (c <= 0) {
            return 0;
        }
        const c2 = c * c;
        if (isInside) {
            return c2;
        }
        const c4 = c2 * c2;
        return c4 * c4 * c4 * c4 * c4; // c^20
    }

    private updateCenterFromInsideAvatars(avatars: Avatar[]): void {
        let x = 0;
        let y = 0;
        let count = 0;

        for (const avatar of avatars) {
            if (!avatar.inside) {
                continue;
            }

            x += avatar.x;
            y += avatar.y;
            count++;
        }

        if (count === 0) {
            return;
        }

        const centerX = x / count;
        const centerY = y / count;
        if (centerX === this.center.x && centerY === this.center.y) {
            return;
        }
        this.center.set(centerX, centerY);
        this.movedSubject.next({ x: centerX, y: centerY });
    }

    // -----------------------------------------------------------------------
    // Optional utilities
    // -----------------------------------------------------------------------

    public setLocked(locked: boolean): void {
        // Called on every group update from the server (several times per second): only redraw on a real change.
        if (this.locked === locked) {
            return;
        }
        this.locked = locked;
        // Redraw with the new colour and make sure a render happens.
        this.renderer.render(this.center.x, this.center.y, this.radii, this.locked);
        this.gameScene.markDirty();
    }

    public setVisible(visible: boolean): void {
        this.renderer.setVisible(visible);
    }

    /** Clean up resources when destroying the object */
    public destroy(): void {
        this.renderer.destroy();
        this.movedSubject.complete();
    }

    public get isAnimating(): boolean {
        return this._isAnimating;
    }

    public get needsStep(): boolean {
        return this._needsStep;
    }
}
