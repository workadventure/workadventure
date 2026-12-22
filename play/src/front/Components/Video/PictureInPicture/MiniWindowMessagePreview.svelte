<script lang="ts">
    import { Color } from "@workadventure/shared-utils";
    import { LL } from "../../../../i18n/i18n-svelte";
    import type { MiniWindowPreview } from "./miniWindowMessagePreview";

    /**
     * A message that just arrived, over the mini window: the app's toast over the map, which the mini window does
     * not show. One line over the meeting video; the sender, the message and two actions otherwise.
     */
    interface Props {
        preview: MiniWindowPreview & { more: number };
        compact: boolean;
        onopen: () => void;
        /** "+N more" while others came after it, else "Open in WorkAdventure". */
        onsecondary: () => void;
        ondismiss: () => void;
    }

    let { preview, compact, onopen, onsecondary, ondismiss }: Props = $props();

    const AUTO_DISMISS_DELAY = 6000;

    let hovered = $state(false);

    // Restarted by every new message, held while the pointer or the focus is on it.
    $effect(() => {
        if (hovered || !preview) return;
        const timeout = setTimeout(ondismiss, AUTO_DISMISS_DELAY);
        return () => clearTimeout(timeout);
    });

    let color = $derived(Color.getColorByString(preview.senderName));
    let title = $derived(
        preview.mentionsMe ? $LL.desktop.miniWindow.previewMention({ name: preview.senderName }) : preview.senderName,
    );
    let initials = $derived(
        preview.senderName
            .trim()
            .split(/\s+/)
            .filter(Boolean)
            .map((part) => part[0])
            .slice(0, 2)
            .join("")
            .toUpperCase() || "?",
    );
</script>

{#snippet avatar()}
    <span
        class="grid size-7 shrink-0 place-items-center rounded-full text-xxs font-bold"
        style="background: {color}; color: {Color.getTextColorByBackgroundColor(color)}">{initials}</span
    >
{/snippet}

{#snippet dismissButton()}
    <button
        class="inline-flex size-5 shrink-0 items-center justify-center rounded p-0 text-white/60 hover:bg-white/10 hover:text-white"
        type="button"
        title={$LL.desktop.miniWindow.dismissPreview()}
        aria-label={$LL.desktop.miniWindow.dismissPreview()}
        onclick={ondismiss}
        ><svg
            class="size-3.5"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            aria-hidden="true"><path d="M18 6l-12 12M6 6l12 12" /></svg
        ></button
    >
{/snippet}

<div
    class="absolute inset-x-2 z-30 flex gap-2.5 rounded-lg border border-solid bg-contrast p-2.5 text-white shadow-xl {compact
        ? 'bottom-2 items-center p-2'
        : 'top-2 items-start'} {preview.mentionsMe ? 'border-danger/70' : 'border-white/20'}"
    role="status"
    data-testid="mini-window-message-preview"
    onmouseenter={() => (hovered = true)}
    onmouseleave={() => (hovered = false)}
    onfocusin={() => (hovered = true)}
    onfocusout={() => (hovered = false)}
>
    {@render avatar()}
    {#if compact}
        <button class="min-w-0 flex-1 truncate p-0 text-start text-white" type="button" onclick={onopen}>
            <span class="font-bold">{title}</span>
            <span class="text-white/80">{preview.body}</span>
        </button>
    {:else}
        <div class="flex min-w-0 flex-1 flex-col gap-1">
            <div class="flex min-w-0 items-center gap-1.5">
                <span class="truncate font-bold">{title}</span>
                {#if preview.kind === "room"}
                    <span class="shrink-0 truncate rounded-full bg-white/10 px-1.5 text-xxs text-white/80"
                        >{preview.conversationName}</span
                    >
                {/if}
            </div>
            <div class="line-clamp-2 break-words text-white/80">{preview.body}</div>
            <div class="mt-0.5 flex gap-1.5">
                <button
                    class="shrink-0 rounded-md bg-secondary px-2.5 py-1 text-xxs font-bold text-white hover:bg-secondary-600"
                    type="button"
                    onclick={onopen}>{$LL.desktop.miniWindow.reply()}</button
                >
                <button
                    class="truncate rounded-md bg-white/10 px-2.5 py-1 text-xxs font-bold text-white hover:bg-white/20"
                    type="button"
                    onclick={onsecondary}
                    >{preview.more > 0
                        ? $LL.desktop.miniWindow.moreMessages({ count: preview.more })
                        : $LL.desktop.miniWindow.openInApp()}</button
                >
            </div>
        </div>
    {/if}
    {@render dismissButton()}
</div>
