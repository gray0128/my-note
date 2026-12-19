import { describe, expect, it } from "vitest";
import { getOfficialPluginMeta } from "../src/plugins/catalog";

const ALL_OFFICIAL_PLUGINS = [
  "calc",
  "json-inspect",
  "dev-toolkit",
  "agent-board",
  "bi-translate",
  "clip-inbox",
  "dead-drop",
  "html-capsule",
  "micro-handoff",
  "oplog-timeline",
  "piclist",
  "query-runner",
  "quick-excerpt",
] as const;

describe("official plugin catalog (v0.7.10 Tier-1 enhancements)", () => {
  it("contains localized metadata, scenarios, and 3-stage storyboards for all 13 official plugins", () => {
    for (const id of ALL_OFFICIAL_PLUGINS) {
      const meta = getOfficialPluginMeta(id);
      expect(meta, `missing catalog entry for ${id}`).not.toBeNull();
      expect(meta!.description["zh-CN"].length).toBeGreaterThan(20);
      expect(meta!.scenarios.length).toBeGreaterThanOrEqual(1);
      expect(meta!.storyboard.stages.length).toBe(3);
    }
  });
});
