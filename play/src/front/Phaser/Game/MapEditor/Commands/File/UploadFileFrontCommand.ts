import type { Command } from "@workadventure/map-editor";
import { UploadFileCommand } from "@workadventure/map-editor";
import type { UploadFileMessage } from "@workadventure/messages";
import type { RoomConnection } from "../../../../../Connection/RoomConnection";
import type { FrontCommand } from "../FrontCommand";
import type { FrontCommandInterface } from "../FrontCommandInterface";
import { VoidFrontCommand } from "../VoidFrontCommand";

export class UploadFileFrontCommand extends UploadFileCommand implements FrontCommand {
    constructor(uploadFileMessage: UploadFileMessage) {
        super(uploadFileMessage);
    }

    emitEvent(roomConnection: RoomConnection, commandId = this.commandId): void {
        roomConnection.emitMapEditorUploadFile(commandId, this.uploadFileMessage);
    }

    execute(): Promise<void> {
        return super.execute();
    }

    getUndoCommand(): Command & FrontCommandInterface {
        return new VoidFrontCommand();
    }
}
