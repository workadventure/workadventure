import type { AreaData, AreaDataProperty } from "@workadventure/map-editor";
import type { Area } from "../../Entity/Area";

/** The area holding the property. */
export interface AreaContext {
    readonly areaData: AreaData;
    /** The game object of the area. Missing when the area's properties are edited while the player is in it. */
    readonly area?: Area;
}

/** What a property does while the player is in an area holding it. */
export interface AreaPropertyHandler<Property extends AreaDataProperty> {
    /** `abortSignal` is aborted when the player leaves the area, or when the property is edited. */
    onEnter(property: Property, context: AreaContext, abortSignal: AbortSignal): void;
    onLeave?(property: Property, context: AreaContext): void;
    /** The property was edited while the player is in the area. Without this hook, they leave it and enter it again. */
    onUpdate?(oldProperty: Property, newProperty: Property, context: AreaContext, abortSignal: AbortSignal): void;
    /** The areas listener goes away (the scene ends, or a tileset was added to the map) without leaving the areas. */
    leaveAll?(): void;
}

export type AreaPropertyHandlers = {
    [Type in AreaDataProperty["type"]]?: AreaPropertyHandler<Extract<AreaDataProperty, { type: Type }>>;
};
