export interface DocumentPictureInPictureEvent extends Event {
    readonly window: Window;
}

// Global, so that it merges with the declaration of DOM libs that have one (TypeScript 7.1+)
declare global {
    interface DocumentPictureInPicture extends EventTarget {
        requestWindow(options: {
            preferInitialWindowPlacement: boolean;
            height: number;
            width: number;
        }): Promise<Window>;
        addEventListener(
            type: string,
            callback: EventListenerOrEventListenerObject | null,
            options?: boolean | AddEventListenerOptions,
        ): void;
        addEventListener(
            type: "enter",
            listener: (event: DocumentPictureInPictureEvent) => void,
            options?: boolean | AddEventListenerOptions,
        ): void;
        removeEventListener(
            type: string,
            callback: EventListenerOrEventListenerObject | null,
            options?: boolean | EventListenerOptions,
        ): void;
        removeEventListener(
            type: "enter",
            listener: (event: DocumentPictureInPictureEvent) => void,
            options?: boolean | EventListenerOptions,
        ): void;
    }

    interface Window {
        readonly documentPictureInPicture: DocumentPictureInPicture;
    }
}

export {};
