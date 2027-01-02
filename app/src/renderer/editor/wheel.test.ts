import { describe, expect, it } from "vitest";
import type { Profile } from "../../shared/generated/schema";
import { layerUsage, swapView, usesOnlyBase } from "./editor-model";
import {
  detachWheelTrigger,
  foreignHoldAction,
  setWheelLabel,
  setWheelShortcut,
  setWheelStickFourWay,
  setWheelTrigger,
  wheelControlName,
  wheelLabel,
  wheelLayerName,
  wheelShortcut,
  wheelStickMode,
  wheelTrigger,
} from "./wheel";

const base = (): Profile => ({
  schemaVersion: 1,
  name: "Wheel test",
  layers: {
    base: {
      rightshoulder: {
        label: "Jump",
        press: { type: "keys", keys: "Space", mode: "tap" },
      },
      south: { press: { type: "keys", keys: "A", mode: "tap" } },
    },
  },
});

describe("radial wheel shortcuts", () => {
  it("writes a long-press layer action and keeps the other gestures", () => {
    const next = setWheelTrigger(base(), "ls", "rightshoulder");
    expect(wheelTrigger(next, "ls")).toBe("rightshoulder");
    expect(wheelTrigger(next, "rs")).toBeNull();
    const binding = next.layers.base.rightshoulder;
    expect(binding).toBeDefined();
    if (!binding) throw new Error("missing trigger binding");
    expect(binding.press).toEqual({ type: "keys", keys: "Space", mode: "tap" });
    expect(binding.label).toBe("Jump");
    expect(binding.hold).toEqual({
      type: "layer",
      layer: "__wheel_ls",
      op: "hold",
    });
    // The hold action may only name a layer that exists in the document.
    // Every direction of this stick is blocked, so an empty direction can
    // never fall through to the normal layer while the wheel is open.
    expect(next.layers.__wheel_ls).toEqual({
      "ls.up": { block: true },
      "ls.down": { block: true },
      "ls.left": { block: true },
      "ls.right": { block: true },
      "ls.upleft": { block: true },
      "ls.upright": { block: true },
      "ls.downleft": { block: true },
      "ls.downright": { block: true },
    });
    // The other stick is not shadowed.
    expect(next.layers.__wheel_rs).toBeUndefined();
  });

  it("drops an empty wheel layer when its trigger is cleared", () => {
    const next = setWheelTrigger(base(), "ls", "rightshoulder");
    const cleared = setWheelTrigger(next, "ls", null);
    expect(wheelTrigger(cleared, "ls")).toBeNull();
    expect(cleared.layers.__wheel_ls).toBeUndefined();
  });

  it("keeps the directions when only the trigger is cleared", () => {
    let next = setWheelTrigger(base(), "ls", "rightshoulder");
    next = setWheelShortcut(next, "ls", "up", "Ctrl+Z");
    const cleared = setWheelTrigger(next, "ls", null);
    expect(wheelTrigger(cleared, "ls")).toBeNull();
    expect(wheelShortcut(cleared, "ls", "up")).toBe("Ctrl+Z");
    expect(cleared.layers.__wheel_ls).toBeDefined();
  });

  it("moves a trigger to the other stick and clears it back to the plain binding", () => {
    let next = setWheelTrigger(base(), "ls", "rightshoulder");
    next = setWheelTrigger(next, "rs", "rightshoulder");
    expect(wheelTrigger(next, "ls")).toBeNull();
    expect(wheelTrigger(next, "rs")).toBe("rightshoulder");
    expect(next.layers.__wheel_ls).toBeUndefined();
    expect(next.layers.__wheel_rs?.["rs.up"]).toEqual({ block: true });
    expect(next.layers.__wheel_rs?.["rs.upleft"]).toEqual({ block: true });
    expect(next.layers.__wheel_rs?.["ls.up"]).toBeUndefined();
    expect(next.layers.base.rightshoulder?.hold).toEqual({
      type: "layer",
      layer: "__wheel_rs",
      op: "hold",
    });
    const cleared = setWheelTrigger(next, "rs", null);
    expect(wheelTrigger(cleared, "rs")).toBeNull();
    expect(cleared.layers.__wheel_rs).toBeUndefined();
    expect(cleared.layers.base.rightshoulder).toEqual({
      label: "Jump",
      press: { type: "keys", keys: "Space", mode: "tap" },
    });
  });

  it("refuses the Xbox button and leaves the profile untouched", () => {
    const before = base();
    expect(setWheelTrigger(before, "ls", "guide")).toBe(before);
  });

  it("writes four shortcuts with tap key actions and cleans up the empty layer", () => {
    let next = setWheelTrigger(base(), "ls", "rightshoulder");
    next = setWheelShortcut(next, "ls", "up", "Ctrl+Z");
    next = setWheelShortcut(next, "ls", "down", "Space");
    expect(wheelShortcut(next, "ls", "up")).toBe("Ctrl+Z");
    expect(wheelShortcut(next, "ls", "down")).toBe("Space");
    expect(wheelShortcut(next, "ls", "left")).toBe("");
    expect(wheelShortcut(next, "rs", "up")).toBe("");
    expect(wheelControlName("ls", "up")).toBe("ls.up");
    expect(next.layers.__wheel_ls?.["ls.up"]).toEqual({
      press: { type: "keys", keys: "Ctrl+Z", mode: "tap" },
    });
    expect(next.layers.__wheel_ls?.["ls.left"]).toEqual({ block: true });
    expect(next.layers.__wheel_ls?.["ls.upleft"]).toEqual({ block: true });
    expect(next.layers.__wheel_ls?.["rs.up"]).toBeUndefined();

    next = setWheelShortcut(next, "ls", "up", "");
    expect(wheelShortcut(next, "ls", "up")).toBe("");
    expect(wheelShortcut(next, "ls", "down")).toBe("Space");
    expect(next.layers.__wheel_ls).toBeDefined();
    expect(next.layers.__wheel_ls?.["ls.up"]).toEqual({ block: true });

    next = setWheelShortcut(next, "ls", "down", "");
    expect(next.layers.__wheel_ls).toBeUndefined();
    expect(wheelTrigger(next, "ls")).toBeNull();
    // The trigger's short press stays: only its hold action was the wheel's.
    expect(next.layers.base.rightshoulder?.press).toEqual({
      type: "keys",
      keys: "Space",
      mode: "tap",
    });
    expect(next.layers.base.rightshoulder?.hold).toBeUndefined();
  });

  it("keeps a cleared direction as a block while another shortcut remains", () => {
    const before = base();
    // No wheel exists yet: clearing a direction changes nothing.
    expect(setWheelShortcut(before, "ls", "left", "")).toBe(before);
    let next = setWheelTrigger(before, "ls", "rightshoulder");
    next = setWheelShortcut(next, "ls", "up", "Ctrl+Z");
    next = setWheelShortcut(next, "ls", "down", "Space");
    // Clearing has nothing to clear on a direction that is only blocked.
    expect(setWheelShortcut(next, "ls", "left", "")).toBe(next);
    const cleared = setWheelShortcut(next, "ls", "up", "");
    expect(wheelShortcut(cleared, "ls", "up")).toBe("");
    expect(cleared.layers.__wheel_ls?.["ls.up"]).toEqual({ block: true });
    expect(wheelTrigger(cleared, "ls")).toBe("rightshoulder");
    const clearedAll = setWheelShortcut(cleared, "ls", "down", "");
    expect(clearedAll.layers.__wheel_ls).toBeUndefined();
    expect(wheelTrigger(clearedAll, "ls")).toBeNull();
  });

  it("stores a comma-separated sequence as an ordered key list", () => {
    let next = setWheelTrigger(base(), "ls", "rightshoulder");
    next = setWheelShortcut(next, "ls", "up", "6,  Enter");
    expect(next.layers.__wheel_ls?.["ls.up"]).toEqual({
      press: { type: "keys", keys: ["6", "Enter"], mode: "tap" },
    });
    expect(wheelShortcut(next, "ls", "up")).toBe("6, Enter");
    // Editing the name of a sequence still works: it is a real shortcut.
    next = setWheelLabel(next, "ls", "up", "发送");
    expect(wheelLabel(next, "ls", "up")).toBe("发送");
    // A single chord keeps the compact string form used by older profiles.
    next = setWheelShortcut(next, "ls", "up", "LCtrl+Z");
    expect(next.layers.__wheel_ls?.["ls.up"]).toEqual({
      press: { type: "keys", keys: "LCtrl+Z", mode: "tap" },
      label: "发送",
    });
    expect(wheelShortcut(next, "ls", "up")).toBe("LCtrl+Z");
  });

  it("stores a display name on a configured direction and follows the shortcut", () => {
    let next = setWheelShortcut(base(), "ls", "up", "LCtrl+Z");
    expect(wheelLabel(next, "ls", "up")).toBe("");
    // A direction without a shortcut cannot carry a name.
    expect(setWheelLabel(next, "ls", "down", "撤销")).toBe(next);
    next = setWheelLabel(next, "ls", "up", " 撤销 ");
    expect(wheelLabel(next, "ls", "up")).toBe("撤销");
    expect(next.layers.__wheel_ls?.["ls.up"]).toEqual({
      press: { type: "keys", keys: "LCtrl+Z", mode: "tap" },
      label: "撤销",
    });
    // Changing the chord keeps the name.
    next = setWheelShortcut(next, "ls", "up", "Space");
    expect(wheelShortcut(next, "ls", "up")).toBe("Space");
    expect(wheelLabel(next, "ls", "up")).toBe("撤销");
    // Clearing the name leaves the shortcut alone.
    next = setWheelLabel(next, "ls", "up", "   ");
    expect(wheelLabel(next, "ls", "up")).toBe("");
    expect(wheelShortcut(next, "ls", "up")).toBe("Space");
    expect(next.layers.__wheel_ls?.["ls.up"]).toEqual({
      press: { type: "keys", keys: "Space", mode: "tap" },
    });
    // Clearing the shortcut removes both the name and the direction.
    next = setWheelLabel(next, "ls", "up", "撤销");
    next = setWheelShortcut(next, "ls", "up", "");
    expect(wheelLabel(next, "ls", "up")).toBe("");
    expect(next.layers.__wheel_ls).toBeUndefined();
  });

  it("drops an old per-stick trigger while keeping its shortcuts", () => {
    let next = setWheelTrigger(base(), "ls", "rightshoulder");
    next = setWheelShortcut(next, "ls", "up", "Ctrl+Z");
    const detached = detachWheelTrigger(next, "ls");
    expect(wheelTrigger(detached, "ls")).toBeNull();
    expect(wheelShortcut(detached, "ls", "up")).toBe("Ctrl+Z");
    expect(detached.layers.__wheel_ls).toBeDefined();
    // Only the hold action goes; the trigger's own press stays.
    expect(detached.layers.base.rightshoulder?.press).toEqual({
      type: "keys",
      keys: "Space",
      mode: "tap",
    });
    expect(detachWheelTrigger(detached, "ls")).toBe(detached);
  });

  it("keeps a wheel layer alive when only a diagonal shortcut is set", () => {
    let next = setWheelShortcut(base(), "ls", "upleft", "Q");
    expect(wheelShortcut(next, "ls", "upleft")).toBe("Q");
    expect(next.layers.__wheel_ls?.["ls.upleft"]).toEqual({
      press: { type: "keys", keys: "Q", mode: "tap" },
    });
    expect(next.layers.__wheel_ls?.["ls.up"]).toEqual({ block: true });
    next = setWheelShortcut(next, "ls", "upleft", "");
    expect(next.layers.__wheel_ls).toBeUndefined();
  });

  it("reports a foreign hold action and replaces it when the wheel takes the key", () => {
    const before = base();
    before.layers.base.east = { hold: { type: "keys", keys: "E" } };
    expect(foreignHoldAction(before, "east")).toEqual({
      type: "keys",
      keys: "E",
    });
    const next = setWheelTrigger(before, "ls", "east");
    expect(foreignHoldAction(next, "east")).toBeUndefined();
    expect(wheelTrigger(next, "ls")).toBe("east");
    expect(next.layers.base.east?.hold).toEqual({
      type: "layer",
      layer: "__wheel_ls",
      op: "hold",
    });
  });

  it("does not make the profile look multi-layer to the usual editor", () => {
    let next = setWheelTrigger(base(), "rs", "north");
    next = setWheelShortcut(next, "rs", "left", "Ctrl+C");
    expect(wheelLayerName("rs")).toBe("__wheel_rs");
    const usage = layerUsage(next, "start");
    expect(usage.extraLayers).toEqual([]);
    expect(usage.layerActions).toBe(0);
    expect(usesOnlyBase(usage)).toBe(true);
    expect(swapView(next, "wheel")).toBe(next);
    // A hand-written layer is still extra.
    const manual = structuredClone(next) as Profile;
    manual.layers.alt = { west: { press: { type: "keys", keys: "B" } } };
    expect(layerUsage(manual, "start").extraLayers).toEqual(["alt"]);
  });

  it("reads the stick's direction mode and switches it to four-way only", () => {
    const before = base();
    expect(wheelStickMode(before, "ls")).toBe("standard");
    before.analog = {
      ls: { deadzone: 0.2, mode: "knob" },
      rs: { mode: "mouse", mouseSpeed: 2 },
      lt: { press: 0.4 },
    };
    expect(wheelStickMode(before, "ls")).toBe("knob");
    const next = setWheelStickFourWay(before, "ls");
    expect(next.analog?.ls).toEqual({ deadzone: 0.2, mode: "fourWay" });
    expect(next.analog?.rs).toEqual({ mode: "mouse", mouseSpeed: 2 });
    expect(next.analog?.lt).toEqual({ press: 0.4 });
    expect(before.analog?.ls?.mode).toBe("knob");
    const right = setWheelStickFourWay(before, "rs");
    expect(right.analog?.rs).toEqual({ mode: "fourWay", mouseSpeed: 2 });
    expect(right.analog?.ls?.mode).toBe("knob");
  });
});
