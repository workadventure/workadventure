import type { WamFile } from "@workadventure/map-editor";
import { DeleteCustomEntityCommand } from "@workadventure/map-editor";
import type { DeleteCustomEntityMessage } from "@workadventure/messages";
import { CustomEntityCollectionService } from "../../Services/CustomEntityCollectionService";

export class DeleteCustomEntityMapStorageCommand extends DeleteCustomEntityCommand {
    private customEntityCollectionService: CustomEntityCollectionService;

    constructor(deleteCustomEntityMessage: DeleteCustomEntityMessage, wamFile: WamFile, hostName: string) {
        super(deleteCustomEntityMessage, wamFile, hostName);
        this.customEntityCollectionService = new CustomEntityCollectionService(hostName);
    }
    async execute(): Promise<void> {
        // The collection file first: if it cannot be written, the WAM in memory must keep the placed entities, because
        // the command is refused and no client removes them.
        await this.customEntityCollectionService.deleteEntity(this.deleteCustomEntityMessage);
        await super.execute();
    }
}
