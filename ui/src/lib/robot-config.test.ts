import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  formatRobotTickers,
  parseRobotMaxQty,
  parseRobotTickers,
} from "./robot-config.ts";

describe("robot config form", () => {
  it("parses ticker and venue lines and rejects an empty size", () => {
    assert.deepEqual(parseRobotTickers("sber moex\nGAZP MISX"), [
      { ticker: "SBER", venue: "MOEX" },
      { ticker: "GAZP", venue: "MISX" },
    ]);
    assert.equal(formatRobotTickers([{ ticker: "SBER", venue: "MOEX" }]), "SBER MOEX");
    assert.equal(parseRobotMaxQty("2"), 2);
    assert.equal(parseRobotMaxQty(""), null);
    assert.equal(parseRobotMaxQty("0"), null);
  });
});
