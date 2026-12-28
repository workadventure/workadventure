import { describe, expect, it, vi } from "vitest";
import type { SpaceInterface } from "../../Space/SpaceInterface";
import { ScriptingOutputAudioStreamManager } from "./ScriptingOutputAudioStreamManager";

const init = vi.fn<() => Promise<void>>();
vi.mock("./OutputPCMStreamer", () => ({
    OutputPCMStreamer: class {
        private readonly stream = {};
        initWorklet = init;
        getMediaStream = () => this.stream;
        close = vi.fn();
    },
}));

function setup() {
    const peer = { dispatchStream: vi.fn(), stopStream: vi.fn() };
    const manager = new ScriptingOutputAudioStreamManager({ spacePeerManager: peer } as unknown as SpaceInterface);
    return { manager, peer };
}

describe("ScriptingOutputAudioStreamManager", () => {
    it("releases the published stream on stop and allows retry after a worklet failure", async () => {
        const { manager, peer } = setup();
        init.mockRejectedValueOnce(new Error("unavailable")).mockResolvedValueOnce(undefined);
        await expect(manager.startStream(24000)).rejects.toThrow("unavailable");
        expect(peer.dispatchStream).not.toHaveBeenCalled();
        await manager.startStream(24000);
        manager.stopStream();
        manager.close();
        expect(peer.dispatchStream).toHaveBeenCalledOnce();
        expect(peer.stopStream).toHaveBeenCalledOnce();
        expect(peer.stopStream.mock.calls[0][0]).toBe(peer.dispatchStream.mock.calls[0][0]);
    });

    it("does not publish a stopped stream when its worklet loads after a restart", async () => {
        const { manager, peer } = setup();
        let finish!: () => void;
        const loading = new Promise<void>((resolve) => {
            finish = resolve;
        });
        init.mockReturnValueOnce(loading).mockResolvedValueOnce(undefined);
        const first = manager.startStream(24000);
        manager.stopStream();
        await manager.startStream(24000);
        finish();
        await expect(first).rejects.toThrow("closed during initialization");
        expect(peer.dispatchStream).toHaveBeenCalledOnce();
        await expect(manager.startStream(24000)).rejects.toThrow("already running");
    });
});
