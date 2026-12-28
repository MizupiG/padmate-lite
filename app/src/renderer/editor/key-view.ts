// Which set of bindings the mapping page shows: the usual one, or the wheel
// shortcuts opened by holding the pad's function key. The choice itself is
// the editor store's `view`; these are the rules around it that do not need
// the store.
import type { ScriptRegistration } from "../../shared/api";
import {
  functionKeyLabel,
  padHasFunctionKey,
} from "../controller/controller-model";
import type { Language } from "../state/store";
import type { FunctionKey, KeyView } from "./editor-model";

const tx = (language: Language, zh: string, en: string) =>
  language === "en" ? en : zh;

/** The parts of a pad's description that decide its function key and its name. */
export interface PadNames {
  type: string;
  buttonLabels?: Record<string, string>;
  buttonMask?: number;
}

/**
 * The view to show: the usual keys, the wheel shortcuts, or the old function
 * set when something opens it directly (the page no longer offers that view).
 * A pad that cannot use the function key falls back to its usual keys.
 */
export function effectiveView(
  view: KeyView,
  pad: PadNames,
  functionKey: FunctionKey,
): KeyView {
  if (view === "function" && !padHasFunctionKey(functionKey, pad.type))
    return "normal";
  return view;
}

/**
 * What the pad prints on the function key, which the list of all keys names
 * it by: Menu, Options, +; View, Create, −; Xbox, PS, Home.
 */
export function functionKeyName(
  functionKey: FunctionKey,
  pad: PadNames,
): string {
  return functionKeyLabel(functionKey, pad.type, pad.buttonLabels);
}

/** A view as a sentence names it: 平时, 呼出轮盘. */
export function viewName(view: KeyView, language: Language): string {
  if (view === "normal") return tx(language, "平时", "Normal");
  if (view === "wheel") return tx(language, "呼出轮盘", "Radial shortcuts");
  return tx(language, "按住功能键", "Hold function key");
}

/**
 * The views of the switch, in order: usual first, then the wheel shortcuts.
 * The hold-function-key set is not offered in the mapping page any more.
 */
export function viewOptions(
  _pad: PadNames,
  language: Language,
  _functionKey: FunctionKey,
): { value: KeyView; label: string }[] {
  return (["normal", "wheel"] as const).map((value) => ({
    value,
    label: viewName(value, language),
  }));
}

/**
 * The script registrations that apply in a view. A script cannot register
 * into the function set, so a control the set binds is the set's alone, and
 * only a global handler (which comes before every set) reaches it.
 */
export function viewRegistrations(
  registrations: ScriptRegistration[],
  view: KeyView,
): ScriptRegistration[] {
  return view === "normal"
    ? registrations
    : registrations.filter((entry) => entry.scope === "global");
}
