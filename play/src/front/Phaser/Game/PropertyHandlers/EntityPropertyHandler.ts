import type { EntityDataProperty } from "@workadventure/map-editor";

/** The entity holding the property. */
export interface EntityContext {
    readonly entityId: string;
}

/** What a property does when the player picks its button in the actions menu of an entity holding it. */
export interface EntityPropertyHandler<Property extends EntityDataProperty> {
    activate(property: Property, context: EntityContext): void | Promise<void>;
    /** Whether the property has a button in the actions menu. */
    canActivate(property: Property): boolean;
}

export type EntityPropertyHandlers = {
    [Type in EntityDataProperty["type"]]?: EntityPropertyHandler<Extract<EntityDataProperty, { type: Type }>>;
};
