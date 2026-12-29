<script lang="ts">
    import Button from "../../Components/UI/Button.svelte";
    import type { AgendaController } from "./controller";

    interface Props {
        controller: AgendaController;
    }

    let { controller }: Props = $props();
    let agenda = $derived(controller.state);

    function report(action: Promise<void>) {
        action.catch((error: unknown) => console.warn("Agenda action failed", error));
    }
</script>

<div class="flex w-full flex-col items-center gap-2 text-sm">
    {#if $agenda.failed}
        <p class="m-0 text-contrast-200" role="alert">Não foi possível falar com a agenda. Recarregue a página.</p>
    {/if}
    {#if $agenda.loading}
        <p class="m-0 text-contrast-200">Carregando a agenda…</p>
    {:else if !$agenda.connected}
        <Button variant="secondary" onclick={() => report(controller.connect())}>Conectar Google Agenda</Button>
    {:else}
        <p class="m-0 text-contrast-200">Conectada: {$agenda.account}</p>
        <label class="m-0 flex items-center gap-2">
            <input
                type="checkbox"
                class="m-0"
                checked={$agenda.autoBusy}
                onchange={(event) => controller.setAutoBusy(event.currentTarget.checked)}
            />
            Ficar “ocupado” durante reuniões
        </label>
        <div class="flex gap-2">
            <Button size="xs" variant="light" appearance="border" onclick={() => report(controller.refresh())}>
                Atualizar
            </Button>
            <Button size="xs" variant="light" appearance="border" onclick={() => report(controller.disconnect())}>
                Desconectar
            </Button>
        </div>
    {/if}
</div>
