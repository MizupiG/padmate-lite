import { describe, expect, it } from "vitest";
import type { ScriptRegistration } from "../../shared/api";
import { padHasFunctionKey } from "../controller/controller-model";
import type { FunctionKey } from "./editor-model";
import {
  effectiveView,
  functionKeyName,
  viewName,
  viewOptions,
  viewRegistrations,
} from "./key-view";

const pad = (type: string) => ({ type });

describe("the key set the page shows", () => {
  it("is the usual keys or the wheel shortcuts, whichever was asked for", () => {
    expect(effectiveView("normal", pad("ps5"), "start")).toBe("normal");
    expect(effectiveView("wheel", pad("ps5"), "start")).toBe("wheel");
    expect(effectiveView("wheel", pad("xboxone"), "back")).toBe("wheel");
  });

  it("keeps the old hold-function-key view when a pad has that key", () => {
    for (const type of ["xboxone", "ps5", "joyconleft", "joyconright"])
      for (const key of ["start", "back", "lt", "rt"] as const)
        expect(effectiveView("function", pad(type), key)).toBe(
          padHasFunctionKey(key, type) ? "function" : "normal",
        );
  });
});

describe("naming the key sets", () => {
  const names = (
    type: string,
    language: "zh-CN" | "en",
    functionKey: FunctionKey,
  ) =>
    viewOptions(pad(type), language, functionKey).map((option) => option.label);

  it("offers the usual keys and the wheel shortcuts on every pad", () => {
    for (const functionKey of ["start", "back"] as const)
      for (const type of ["xboxone", "ps5", "ps4", "switchpro", "xbox360"]) {
        expect(names(type, "zh-CN", functionKey)).toEqual(["平时", "呼出轮盘"]);
        expect(names(type, "en", functionKey)).toEqual([
          "Normal",
          "Radial shortcuts",
        ]);
      }
  });

  it("has the usual view and the wheel shortcuts, in that order", () => {
    expect(
      viewOptions(pad("xboxone"), "zh-CN", "start").map(
        (option) => option.value,
      ),
    ).toEqual(["normal", "wheel"]);
    expect(
      viewOptions(pad("joyconright"), "zh-CN", "back").map(
        (option) => option.value,
      ),
    ).toEqual(["normal", "wheel"]);
  });

  it("names the function key of a Joy-Con as it prints it: ZR, R, ZL, L", () => {
    const right = pad("joyconright");
    const left = pad("joyconleft");
    expect(functionKeyName("rt", right)).toBe("ZR");
    expect(functionKeyName("rightshoulder", right)).toBe("R");
    expect(functionKeyName("lt", left)).toBe("ZL");
    expect(functionKeyName("leftshoulder", left)).toBe("L");
  });

  it("names one view for a sentence", () => {
    expect(viewName("function", "zh-CN")).toBe("按住功能键");
    expect(viewName("function", "en")).toBe("Hold function key");
    expect(viewName("wheel", "zh-CN")).toBe("呼出轮盘");
    expect(viewName("wheel", "en")).toBe("Radial shortcuts");
    expect(viewName("normal", "en")).toBe("Normal");
  });

  it("still takes the name the pad reports for the function key itself", () => {
    expect(
      functionKeyName("back", {
        type: "xboxone",
        buttonLabels: { back: "Select" },
      }),
    ).toBe("Select");
  });
});

describe("script registrations in the function set", () => {
  const registration = (scope: string): ScriptRegistration => ({
    id: 1,
    control: "south",
    gesture: "press",
    scope,
    observe: false,
    claim: false,
    priority: 0,
    timing: {},
  });
  const all = ["global", "base", "layer:base", "layer:alt"].map(registration);

  it("are all there in the usual view", () => {
    expect(viewRegistrations(all, "normal")).toBe(all);
  });

  it("are only the global ones in the set, which a script cannot register into", () => {
    expect(
      viewRegistrations(all, "function").map((entry) => entry.scope),
    ).toEqual(["global"]);
  });
});
