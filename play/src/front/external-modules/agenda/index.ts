import { z } from "zod";
import type { ExtensionModule, ExtensionModuleOptions } from "../../ExternalModule/ExtensionModule";
import AgendaButton from "./AgendaButton.svelte";
import { AgendaController } from "./controller";

/** Google Calendar in the agenda. Loaded when the pusher is given AGENDA_URL, the address of the agenda service. */
let controller: AgendaController | undefined;
let options: ExtensionModuleOptions | undefined;

const agendaModule: ExtensionModule = {
    id: "agenda",
    calendarSynchronised: true,
    todoListSynchronized: false,
    init(roomMetadata: unknown, moduleOptions: ExtensionModuleOptions) {
        const metadata = z.object({ agendaUrl: z.string() }).safeParse(roomMetadata);
        if (!metadata.success) {
            console.warn("The agenda module needs metadata.agendaUrl");
            return;
        }
        options = moduleOptions;
        controller = new AgendaController(metadata.data.agendaUrl, moduleOptions);
        moduleOptions.externalSvelteComponent.addComponentToZone("calendarButton", "agenda", AgendaButton, {
            controller,
        });
        controller.start();
    },
    destroy() {
        options?.externalSvelteComponent.removeComponentFromZone("calendarButton", "agenda");
        controller?.destroy();
        controller = undefined;
    },
};

export default agendaModule;
