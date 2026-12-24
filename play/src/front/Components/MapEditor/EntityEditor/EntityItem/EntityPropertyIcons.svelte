<script lang="ts">
    import type { EntityPropertyTemplate } from "@workadventure/map-editor";
    import LL from "../../../../../i18n/i18n-svelte";
    import { IconFileMusic, IconLink, IconUsersGroup } from "@wa-icons";

    interface Props {
        /** What the item comes with. */
        properties: EntityPropertyTemplate[] | undefined;
        showLabels?: boolean;
    }

    let { properties = [], showLabels = false }: Props = $props();

    let kinds = $derived(
        [
            { types: ["playAudio"], Icon: IconFileMusic, label: $LL.mapEditor.properties.playAudio.label() },
            { types: ["openWebsite"], Icon: IconLink, label: $LL.mapEditor.properties.openWebsite.label() },
            {
                types: ["jitsiRoomProperty", "livekitRoomProperty"],
                Icon: IconUsersGroup,
                label: $LL.mapEditor.properties.livekitRoomProperty.label(),
            },
        ].filter(({ types }) => properties.some(({ type }) => types.includes(type))),
    );
</script>

{#each kinds as { Icon, label } (label)}
    <span class="flex flex-row items-center gap-1 text-sm" title={label} data-testid="entity-property">
        <Icon font-size={14} />
        {#if showLabels}{label}{/if}
    </span>
{/each}
