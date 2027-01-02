import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { searchDropdownPosition } from "./search-dropdown.ts";

describe("instrument search dropdown position", () => {
  it("opens below the compact search panel with room for several results", () => {
    const p = searchDropdownPosition({ left: 0, top: 70, bottom: 116, width: 278, height: 46 }, 1440, 900);
    assert.deepEqual(p, { left: 8, top: 116, width: 280, maxHeight: 320 });
  });

  it("opens above the form when the search panel is near the bottom", () => {
    const p = searchDropdownPosition({ left: 1300, top: 820, bottom: 866, width: 278, height: 46 }, 1440, 900);
    assert.ok(p);
    assert.equal(p.top, undefined);
    assert.equal(p.bottom, 80);
    assert.equal(p.maxHeight, 320);
    assert.equal(p.left + p.width, 1432);
  });

  it("fits a narrow viewport and hides when the search panel is hidden", () => {
    const p = searchDropdownPosition({ left: 0, top: 20, bottom: 60, width: 220, height: 40 }, 240, 400);
    assert.equal(p?.width, 224);
    assert.equal(p?.left, 8);
    assert.equal(searchDropdownPosition({ left: 0, top: 0, bottom: 0, width: 0, height: 0 }, 1440, 900), null);
  });
});
