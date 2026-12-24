import { describe, expect, it } from "vitest";
import {
  codeDigits,
  deviceSubtitle,
  formatCode,
  joinError,
  recentMeta,
  relativeTime,
  syncLine,
  thisMachine,
  type RecentItem,
} from "./ui";

const now = 1_800_000_000_000;

describe("relativeTime", () => {
  it("uses the local clock", () => {
    expect(relativeTime(now, now)).toBe("Just now");
    expect(relativeTime(now - 59_000, now)).toBe("Just now");
    expect(relativeTime(now - 60_000, now)).toBe("1 min");
    expect(relativeTime(now - 4 * 60_000, now)).toBe("4 min");
    expect(relativeTime(now - 2 * 3600_000, now)).toBe("2 h");
    // A time slightly in the future (clock adjusted) is still "Just now".
    expect(relativeTime(now + 5_000, now)).toBe("Just now");
  });
});

describe("6-digit code input", () => {
  it("keeps digits only, at most 6", () => {
    expect(codeDigits("427315")).toBe("427315");
    expect(codeDigits("427 315")).toBe("427315");
    expect(codeDigits(" 427-315\n")).toBe("427315");
    expect(codeDigits("4273159")).toBe("427315");
    expect(codeDigits("abc")).toBe("");
    expect(codeDigits("12")).toBe("12");
  });
  it("formats for display", () => {
    expect(formatCode("427315")).toBe("427 315");
    expect(formatCode("42")).toBe("42");
  });
  it("explains failures", () => {
    expect(joinError("already_in_group")).toBe("You're already in this group.");
    expect(joinError("whatever")).toBe("Couldn't join. Try again.");
  });
});

describe("group card", () => {
  it("counts devices syncing (this device included)", () => {
    expect(syncLine("syncing", 2)).toBe("2 devices syncing");
    expect(syncLine("syncing", 1)).toBe("1 device syncing");
    expect(syncLine("waiting_for_devices", 1)).toBe("Waiting for devices in this group");
    expect(syncLine("no_network", 1)).toBe("Waiting for Wi‑Fi");
  });
  it("names the machine", () => {
    expect(thisMachine("windows")).toBe("This PC");
    expect(thisMachine("macos")).toBe("This Mac");
  });
});

describe("rows", () => {
  it("marks devices that need an update", () => {
    const d = { id: "x", name: "Studio PC", platform: "windows", is_self: false, needs_update: true };
    expect(deviceSubtitle(d)).toBe("Windows · Needs update");
    expect(deviceSubtitle({ ...d, platform: "", needs_update: true })).toBe("Unknown · Needs update");
    expect(deviceSubtitle({ ...d, needs_update: false })).toBe("Windows");
  });
  it("describes recent items", () => {
    const img: RecentItem = {
      id: "h",
      kind: "image",
      width: 1920,
      height: 1080,
      source: { name: "Studio PC", platform: "windows", is_self: false },
      at_ms: now - 4 * 60_000,
      recopy_available: true,
    };
    expect(recentMeta(img, now)).toBe("Studio PC · 1,920 × 1,080 · 4 min");
    expect(recentMeta({ ...img, recopy_available: false }, now)).toBe("Too large to copy again");
    const txt: RecentItem = { ...img, kind: "text", source: { name: "Mac", platform: "macos", is_self: true }, at_ms: now };
    expect(recentMeta(txt, now)).toBe("Mac · Just now");
  });
});
