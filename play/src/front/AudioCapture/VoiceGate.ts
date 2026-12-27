/**
 * Voice activity detection for the audio capture: the batches nobody speaks in go to the gateway as silence batches
 * (a sample count, no Opus packet), which the recorder writes as Opus silence, so the files keep their length.
 *
 * Energy-based, not Silero: Silero on onnxruntime-web costs about 14 ms of CPU per second of audio on an M4 in
 * Chromium, 53 ms with the CPU throttled 4×, and some 6 MB to download (runtime and model), for every member of a
 * recorded meeting. The energy of a 20 ms frame costs a few hundredths of a millisecond. The thresholds are LiveKit's
 * Silero ones (activation 0.5, deactivation 0.35, smoothing α 0.35, 500 ms of pre-roll), applied to a probability made
 * from the frame's level above the noise floor.
 */

/**
 * Frames quieter than this are never speech (a muted or absent microphone is -Infinity). Low, because a microphone with
 * little gain gives speech around -70 dBFS.
 */
const ABSOLUTE_FLOOR_DB = -80;
/**
 * A room this loud (a floor near the level of speech, about -25 dBFS) hides speech from an energy detector: everything
 * is then speech, rather than cutting someone the noise covers.
 */
const NOISY_FLOOR_DB = -35;
/**
 * Above the noise floor, the probability goes from 0 at 1 dB to 1 at 7 dB: 0.5 at 4 dB, 0.35 at 3.1 dB. When in doubt
 * it is speech: a word cut from a recording is lost, noise sent as audio only costs bandwidth. So a noise that swells
 * by more than that (a fan) goes partly as audio.
 */
const SNR_ZERO_DB = 1;
const SNR_RANGE_DB = 6;
const ACTIVATION = 0.5;
const DEACTIVATION = 0.35;
const SMOOTHING = 0.35;
/** The noise floor is the quietest frame of the last 5 seconds, kept as one minimum per second. */
const FLOOR_SECONDS = 5;
const FRAMES_PER_SECOND = 50;

/**
 * Says whether a 100 ms batch holds speech, from the level (dBFS) of each of its 20 ms frames. Hysteresis on the
 * smoothed probability: speech starts at 0.5 and lasts until it falls under 0.35.
 */
export class EnergyDetector {
    /** Until 5 seconds are known, the floor stays at the absolute one: everything audible counts as speech. */
    private readonly secondMinima = new Array<number>(FLOOR_SECONDS).fill(ABSOLUTE_FLOOR_DB);
    private currentMinimum = Infinity;
    private frames = 0;
    private smoothed = 0;
    private active = false;

    public voiced(levels: readonly number[]): boolean {
        let voiced = false;
        for (const level of levels) {
            const floor = Math.min(this.currentMinimum, ...this.secondMinima);
            const probability =
                floor > NOISY_FLOOR_DB
                    ? 1
                    : level < ABSOLUTE_FLOOR_DB
                      ? 0
                      : Math.min(1, Math.max(0, (level - floor - SNR_ZERO_DB) / SNR_RANGE_DB));
            this.smoothed = SMOOTHING * probability + (1 - SMOOTHING) * this.smoothed;
            this.active = this.smoothed >= (this.active ? DEACTIVATION : ACTIVATION);
            voiced ||= this.active;
            this.learnFloor(level);
        }
        return voiced;
    }

    private learnFloor(level: number): void {
        this.currentMinimum = Math.min(this.currentMinimum, Math.max(level, ABSOLUTE_FLOOR_DB));
        if (++this.frames % FRAMES_PER_SECOND === 0) {
            this.secondMinima.shift();
            this.secondMinima.push(this.currentMinimum);
            this.currentMinimum = Infinity;
        }
    }
}

/** 500 ms of audio before speech is sent with it: five batches. */
export const PRE_ROLL_BATCHES = 5;
/** 200 ms after speech is sent with it, which live transcription needs to give its final text: two batches. */
export const TRAILING_BATCHES = 2;

/**
 * Decides, batch by batch and in order, which batches go as audio and which as silence. A batch already sent as
 * silence can never become audio (the gateway takes batches in order, without overlap), so the pre-roll is made by
 * holding back the last five silent batches: when speech starts, they go as audio before it; otherwise the oldest
 * goes as silence as each new one comes. After speech, two batches go as audio right away, then the gate holds again:
 * a pause shorter than 700 ms (the 0.55 s LiveKit waits before cutting, rounded up to whole batches) is never cut.
 * ponytail: decisions on 100 ms batches, not 32 ms windows, so cuts stay on the 960-sample packet grid.
 */
export class VoiceGate<T> {
    private readonly held: T[] = [];
    /**
     * As if speech had just ended: the first batches go at once, so the gateway's `startMs` (the track's start in the
     * manifest until the clock has two sync points) and the encoder's pre-skip come without the pre-roll's delay.
     */
    private silentBatches = 0;

    public push(batch: T, voiced: boolean): { batch: T; speech: boolean }[] {
        if (voiced) {
            this.silentBatches = 0;
            return [...this.held.splice(0).map((held) => ({ batch: held, speech: true })), { batch, speech: true }];
        }
        if (++this.silentBatches <= TRAILING_BATCHES) {
            return [{ batch, speech: true }];
        }
        this.held.push(batch);
        return this.held.length > PRE_ROLL_BATCHES ? [{ batch: this.held.shift() as T, speech: false }] : [];
    }

    /** The capture ends: what is held back goes as silence, so the file lasts until the end. */
    public flush(): { batch: T; speech: boolean }[] {
        return this.held.splice(0).map((batch) => ({ batch, speech: false }));
    }
}
