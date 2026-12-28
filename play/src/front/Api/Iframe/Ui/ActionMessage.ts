import { v4 as uuid } from "uuid";
import type { ActionMessageType } from "../../Events/Ui/TriggerActionMessageEvent";
import { removeActionMessage, triggerActionMessage } from "../../Events/Ui/TriggerActionMessageEvent";
import { queryWorkadventure } from "../IframeApiContribution";
import type { ActionMessageOptions } from "../ui";

export class ActionMessage {
    public readonly uuid: string;
    private readonly type: ActionMessageType;
    private readonly message: string;
    private readonly callback: () => void;

    constructor(
        actionMessageOptions: ActionMessageOptions,
        private onRemove: () => void,
    ) {
        this.uuid = uuid();
        this.message = actionMessageOptions.message;
        this.type = actionMessageOptions.type ?? "message";
        this.callback = actionMessageOptions.callback ?? (() => {});
        this.create().catch((e) => console.error(e));
    }

    private async create() {
        await queryWorkadventure({
            type: triggerActionMessage,
            data: {
                message: this.message,
                type: this.type,
                uuid: this.uuid,
            },
        });
    }

    async remove() {
        await queryWorkadventure({
            type: removeActionMessage,
            data: {
                uuid: this.uuid,
            },
        });
        this.onRemove();
    }

    triggerCallback() {
        this.callback();
    }
}
