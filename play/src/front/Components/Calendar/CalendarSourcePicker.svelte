<script lang="ts">
    import { isCalendarShown } from "@workadventure/shared-utils";
    import LL from "../../../i18n/i18n-svelte";
    import { calendarSelectionStore, calendarSourcesStore, setCalendarChoice } from "../../Stores/CalendarStore";
</script>

<section
    aria-label={$LL.externalModule.calendar.chooseCalendars()}
    class="flex flex-col gap-1 rounded-lg border border-solid border-white/15 bg-white/5 p-3"
>
    {#each [...$calendarSourcesStore.values()] as source (source.id)}
        <label class="flex min-h-9 items-center gap-2.5 {source.primary ? '' : 'cursor-pointer'}">
            <input
                type="checkbox"
                class="m-0 h-4 w-4 shrink-0 accent-secondary"
                checked={isCalendarShown(source, $calendarSelectionStore)}
                disabled={source.primary}
                onchange={(event) => setCalendarChoice(source, event.currentTarget.checked)}
            />
            <span class="min-w-0 flex-1 truncate">{source.name}</span>
            {#if source.primary}
                <span class="shrink-0 text-xs text-contrast-200">{$LL.externalModule.calendar.primaryCalendar()}</span>
            {/if}
        </label>
    {/each}
    <p class="m-0 mt-1 text-xs leading-snug text-contrast-200">
        {$LL.externalModule.calendar.defaultSelectionHelp()}
    </p>
</section>
