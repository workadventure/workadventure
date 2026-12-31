import { expect, it } from "vitest";
import { CreateAreaCommand, CreateEntityCommand, WamFile } from "../src";

function emptyMap() {
    return new WamFile({
        version: "1.0.0",
        mapUrl: "http://play.test/map.tmj",
        entityCollections: [],
        entities: {},
        areas: [],
    });
}

const file = {
    type: "openFile" as const,
    id: "doc",
    name: "report.pdf",
    link: "source",
    newTab: false,
    hideUrl: false,
};
const copy = { ...file, link: "copy" };

it("creates an area from its original properties after deleting the server copy", async () => {
    const wam = emptyMap();
    const areas = wam.getGameMapAreas();
    const create = new CreateAreaCommand(wam, {
        id: "a",
        name: "Lobby",
        x: 0,
        y: 0,
        width: 32,
        height: 32,
        visible: true,
        properties: [file],
    });
    await create.execute();
    areas.updateArea({ id: "a", properties: [copy] });
    expect(areas.getArea("a")?.properties).toMatchObject([{ link: "copy" }]);
    areas.deleteArea("a");
    await create.execute();
    expect(areas.getArea("a")?.properties).toEqual([file]);
});

it("creates an entity from its original properties after deleting the server copy", async () => {
    const wam = emptyMap();
    const entities = wam.getGameMapEntities();
    const create = new CreateEntityCommand(wam, "desk", {
        x: 0,
        y: 0,
        prefabRef: { id: "desk", collectionName: "basic" },
        properties: [file],
    });
    await create.execute();
    entities.updateEntity("desk", { properties: [copy] });
    expect(entities.getEntity("desk")?.properties).toEqual([copy]);
    entities.deleteEntity("desk");
    await create.execute();
    expect(entities.getEntity("desk")?.properties).toEqual([file]);
});
