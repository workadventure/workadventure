import { Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import type { PositionInterface } from "../src/Movable";
import { SpatialMap } from "../src/SpatialMap";

class TestMovable {
    private readonly movedSubject = new Subject<PositionInterface>();
    public readonly moved$ = this.movedSubject.asObservable();

    public constructor(
        private x: number,
        private y: number,
    ) {}

    public getPosition(): PositionInterface {
        return { x: this.x, y: this.y };
    }

    public moveTo(x: number, y: number): void {
        this.x = x;
        this.y = y;
        this.movedSubject.next({ x, y });
    }
}

describe("SpatialMap", () => {
    it("should update query results when a value moves", () => {
        const spatialMap = new SpatialMap<string, TestMovable>(10);
        const movable = new TestMovable(0, 0);

        spatialMap.set("movable", movable);

        expect(spatialMap.queryCircle(0, 0, 5)).toEqual([movable]);

        movable.moveTo(100, 100);

        expect(spatialMap.queryCircle(0, 0, 5)).toEqual([]);
        expect(spatialMap.queryCircle(100, 100, 5)).toEqual([movable]);
    });

    it("should return each value in the circle once, across negative and positive cells", () => {
        const spatialMap = new SpatialMap<string, TestMovable>(10);
        const inside = [
            new TestMovable(-12, -12),
            new TestMovable(0, -19.9),
            new TestMovable(-5, 5),
            new TestMovable(12, -3),
        ];
        // (19, 19) sits in a visited cell but outside the circle, (-25, 0) in a cell the query does not visit.
        const outside = [new TestMovable(19, 19), new TestMovable(-25, 0), new TestMovable(30, 30)];
        [...inside, ...outside].forEach((movable, index) => spatialMap.set(`movable${index}`, movable));

        const result = spatialMap.queryCircle(0, 0, 20);

        expect(result).toHaveLength(inside.length);
        expect(new Set(result)).toEqual(new Set(inside));

        inside[0].moveTo(-1000, -1000);
        expect(spatialMap.queryCircle(-1000, -1000, 1)).toEqual([inside[0]]);
        expect(spatialMap.queryCircle(0, 0, 20)).toHaveLength(inside.length - 1);
    });

    it("should stop tracking a value after delete", () => {
        const spatialMap = new SpatialMap<string, TestMovable>(10);
        const movable = new TestMovable(0, 0);

        spatialMap.set("movable", movable);
        spatialMap.delete("movable");
        movable.moveTo(100, 100);

        expect(spatialMap.queryCircle(100, 100, 5)).toEqual([]);
    });
});
