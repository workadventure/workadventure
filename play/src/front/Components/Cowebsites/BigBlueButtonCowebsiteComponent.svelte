<script lang="ts">
    import { onMount } from "svelte";
    import type { BBBCoWebsite } from "../../WebRtc/CoWebsite/BBBCoWebsite";
    import { screenWakeLock } from "../../Utils/ScreenWakeLock";
    import { inExternalServiceStore } from "../../Stores/MyMediaStore";

    interface Props {
        actualCowebsite: BBBCoWebsite;
        visible: boolean;
    }

    let { actualCowebsite, visible }: Props = $props();

    onMount(() => {
        inExternalServiceStore.set(true);
        const wakeLock = screenWakeLock.requestWakeLock().catch((error) => {
            console.error(error);
            return undefined;
        });
        return () => {
            inExternalServiceStore.set(false);
            wakeLock.then((release) => release?.()).catch((error) => console.error(error));
        };
    });
</script>

<div class="relative w-full h-full" class:hidden={!visible}>
    <div class="absolute w-full h-full z-0">
        <iframe
            src={actualCowebsite.getUrl().toString()}
            frameborder="0"
            allow={actualCowebsite.getAllowPolicy()}
            title="Big Blue Button Meeting"
            class="bg-white w-full h-full"
            id="iframe"
        ></iframe>
    </div>
</div>
