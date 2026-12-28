<script lang="ts">
    import { onMount } from "svelte";
    import { SvelteMap } from "svelte/reactivity";
    import type { ExitPropertyData } from "@workadventure/map-editor";
    import { WAMFileFormat } from "@workadventure/map-editor";
    import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
    import axios from "axios";
    import { onboarding } from "../../../Onboarding/OnboardingAnchors";
    import { LL } from "../../../../i18n/i18n-svelte";
    import { gameManager } from "../../../Phaser/Game/GameManager";
    import Select from "../../Input/Select.svelte";
    import { IconDoorOut } from "../../Icons";
    import PropertyEditorBase from "./PropertyEditorBase.svelte";

    interface Props {
        property: ExitPropertyData;
        onchange?: () => void;
        onclose?: () => void;
    }

    let { property = $bindable(), onchange, onclose }: Props = $props();

    const mapsUrl = new SvelteMap<string, { name: string; wamUrl?: string }>();
    let startAreas: string[] = $state([]);

    function selectedMapUrl(): string {
        const url = property.url;
        if (!url?.startsWith("/~/") || mapsUrl.has(url)) {
            return url;
        }
        // Older local exits stored raw file names. Match the storage path without rewriting the saved URL.
        const encoded = encodeURIComponent(url)
            .replaceAll("%2F", "/")
            .replace(/[!'()*]/g, (char) => "%" + char.charCodeAt(0).toString(16).toUpperCase());
        return mapsUrl.has(encoded) ? encoded : url;
    }

    function selectMap(url: unknown) {
        if (typeof url !== "string" || url === selectedMapUrl()) {
            return;
        }
        property.url = url;
        property.areaName = "";
        onchange?.();
    }

    function selectStartArea(name: unknown) {
        if (typeof name === "string" && name !== property.areaName) {
            property.areaName = name;
            onchange?.();
        }
    }

    onMount(() => {
        let disposed = false;
        const connection = gameManager.getCurrentGameScene().connection;
        connection
            ?.queryRoomsFromSameWorld()
            .then((rooms) => {
                if (disposed) {
                    return;
                }
                for (const room of rooms) {
                    mapsUrl.set(room.roomUrl, room);
                }
                if (!property.url && rooms.length) {
                    property.url = rooms[0].roomUrl;
                    onchange?.();
                }
            })
            .catch((error) => console.error(error));
        return () => {
            disposed = true;
        };
    });

    $effect(() => {
        const wamUrl = mapsUrl.get(selectedMapUrl())?.wamUrl;
        startAreas = [];
        if (!wamUrl) {
            return;
        }
        const controller = new AbortController();
        const { signal } = controller;
        axios
            .get(wamUrl, { signal })
            .then((response) => {
                if (signal.aborted) {
                    return;
                }
                const result = WAMFileFormat.safeParse(wamFileMigration.migrate(response.data));
                if (result.success) {
                    startAreas = result.data.areas
                        .filter((area) => area.properties.some((property) => property.type === "start"))
                        .map((area) => area.name);
                }
            })
            .catch((error) => {
                if (!signal.aborted) {
                    console.error(error);
                }
            });
        return () => controller.abort();
    });
</script>

<PropertyEditorBase
    onclose={() => {
        onclose?.();
    }}
>
    {#snippet header()}
        <span class="flex justify-center items-center">
            <IconDoorOut font-size="18" class="mr-2" />
            {$LL.mapEditor.properties.exit.label()}
        </span>
    {/snippet}
    {#snippet content()}
        <span>
            <div>
                <Select
                    id="exitMapSelector"
                    {@attach onboarding("mapEditor.exit.map")}
                    label={$LL.mapEditor.properties.exit.exitMap()}
                    bind:value={selectedMapUrl, selectMap}
                >
                    {#each [...mapsUrl.entries()] as map (map[0])}
                        <option value={map[0]}>{map[1].name}</option>
                    {/each}
                </Select>
            </div>
            {#if property.url}
                <div>
                    <Select
                        id="startAreaNameSelector"
                        {@attach onboarding("mapEditor.exit.startArea")}
                        label={$LL.mapEditor.properties.exit.defaultStartArea()}
                        bind:value={() => property.areaName, selectStartArea}
                    >
                        <option value="" selected={!property.areaName}
                            >{$LL.mapEditor.properties.exit.defaultStartArea()}</option
                        >
                        {#each startAreas as areaName (areaName)}
                            <option value={areaName} selected={areaName === property.areaName}>{areaName}</option>
                        {/each}
                    </Select>
                </div>
            {/if}
        </span>
    {/snippet}
</PropertyEditorBase>
