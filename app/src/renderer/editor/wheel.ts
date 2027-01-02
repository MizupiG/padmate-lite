// The "呼出轮盘快捷键" (radial shortcut) feature.
//
// padmate's profile format has no wheel entity of its own. A wheel is written
// with ordinary layers and bindings:
//
//   * a layer named __wheel_ls or __wheel_rs whose ls.up/ls.down/ls.left/
//     ls.right and four diagonal (rs.* for the right stick) bindings hold up
//     to eight shortcuts;
//     every other direction control of that stick is {block:true}, so an
//     empty direction (and a diagonal in the eight-way modes) does not fall
//     through to the stick's normal bindings while the wheel is open;
//   * no trigger binding is needed: holding the pad's function key opens both
//     wheel layers. While it is held, both sticks are read as four-way
//     direction selectors and their normal knob mode pauses.
//
// The wheel stays in the profile's own data, so it survives restarts and
// updates. `setWheelTrigger` is kept for older profiles edited by the
// standalone native UI; the Electron renderer no longer sets a per-stick
// trigger and drops one when the wheel page saves a shortcut.
import type { Profile, ProfileBinding } from "../../shared/generated/schema";
import { bindingAt, setBinding } from "./editor-model";

export const wheelSticks = ["ls", "rs"] as const;
export type WheelStick = (typeof wheelSticks)[number];

export const wheelDirs = [
  "up",
  "down",
  "left",
  "right",
  "upleft",
  "upright",
  "downleft",
  "downright",
] as const;
export type WheelDir = (typeof wheelDirs)[number];

/** The first four shortcuts every wheel shows; diagonals are optional. */
export const wheelPrimaryDirs = [
  "up",
  "down",
  "left",
  "right",
] as const satisfies readonly WheelDir[];
/** The optional diagonal shortcuts, shown once a wheel uses eight-way mode. */
export const wheelDiagonalDirs = [
  "upleft",
  "upright",
  "downleft",
  "downright",
] as const satisfies readonly WheelDir[];

/** How a stick turns its position into the directional controls. */
export type WheelStickMode =
  | "standard"
  | "eightWay"
  | "fourWay"
  | "fourWayDiagonal"
  | "knob"
  | "mouse";

/** The profile layer that holds a stick's wheel shortcuts. */
export function wheelLayerName(stick: WheelStick): string {
  return `__wheel_${stick}`;
}

/** The virtual control of one wheel direction (ls.up, rs.left, ...). */
export function wheelControlName(stick: WheelStick, dir: WheelDir): string {
  return `${stick}.${dir}`;
}

/**
 * The stick's direction mode. The wheel reads the stick's ordinary virtual
 * direction controls, so only modes that emit them can open it.
 */
export function wheelStickMode(
  profile: Profile,
  stick: WheelStick,
): WheelStickMode {
  return (profile.analog?.[stick]?.mode ?? "standard") as WheelStickMode;
}

/** The profile with a stick set to four-way directions (the wheel's fit). */
export function setWheelStickFourWay(
  profile: Profile,
  stick: WheelStick,
): Profile {
  const next = structuredClone(profile) as Profile;
  const analog = next.analog ?? {};
  const settings = { ...(analog[stick] ?? {}), mode: "fourWay" as const };
  next.analog =
    stick === "ls" ? { ...analog, ls: settings } : { ...analog, rs: settings };
  return next;
}

type LooseAction = {
  type?: string;
  keys?: string | string[];
  layer?: string;
  op?: string;
};

function actionOf(value: unknown): LooseAction | undefined {
  return value && typeof value === "object"
    ? (value as LooseAction)
    : undefined;
}

/** Whether a binding's hold gesture opens the given wheel layer. */
function opensWheel(binding: unknown, layer: string): boolean {
  const hold = actionOf((binding as ProfileBinding | undefined)?.hold);
  return hold?.type === "layer" && hold.layer === layer && hold.op === "hold";
}

/** The shortcut written on one direction of a stick's wheel (empty if none). */
export function wheelShortcut(
  profile: Profile,
  stick: WheelStick,
  dir: WheelDir,
): string {
  const binding = bindingAt(
    profile,
    wheelLayerName(stick),
    wheelControlName(stick, dir),
  ) as ProfileBinding;
  const action = actionOf(binding?.press);
  if (action?.type !== "keys") return "";
  if (typeof action.keys === "string") return action.keys;
  if (Array.isArray(action.keys)) return action.keys.join(", ");
  return "";
}

/** The name shown on the radial menu for a configured direction (empty if none). */
export function wheelLabel(
  profile: Profile,
  stick: WheelStick,
  dir: WheelDir,
): string {
  const binding = bindingAt(
    profile,
    wheelLayerName(stick),
    wheelControlName(stick, dir),
  ) as ProfileBinding;
  return typeof binding?.label === "string" ? binding.label.trim() : "";
}

/** The control whose long press opens a stick's wheel, if any. */
export function wheelTrigger(
  profile: Profile,
  stick: WheelStick,
): string | null {
  const layer = wheelLayerName(stick);
  for (const [control, binding] of Object.entries(
    (profile.layers.base ?? {}) as Record<string, unknown>,
  )) {
    if (control === "color") continue;
    if (opensWheel(binding, layer)) return control;
  }
  return null;
}

/** The profile without the wheel's hold action on a control. */
function removeTrigger(profile: Profile, control: string): Profile {
  const binding = bindingAt(profile, "base", control) as ProfileBinding;
  if (!actionOf(binding?.hold)) return profile;
  const { hold: _hold, ...rest } = binding;
  return setBinding(profile, "base", control, rest as ProfileBinding);
}

/** Removes a wheel layer that holds no chord (it then holds only blocks). */
function dropEmptyLayer(profile: Profile, stick: WheelStick): Profile {
  const layer = wheelLayerName(stick);
  const layers = profile.layers as Record<string, Record<string, unknown>>;
  if (
    layers[layer] &&
    !wheelDirs.some((dir) => wheelShortcut(profile, stick, dir) !== "")
  ) {
    delete layers[layer];
  }
  return profile;
}

/**
 * Makes the wheel own a stick's directions: without this, a direction the
 * wheel leaves empty would be looked up in the base layer as usual. Only this
 * stick's controls are blocked, so the other stick's wheel keeps working.
 */
function ensureWheelLayer(profile: Profile, stick: WheelStick): void {
  const layer = wheelLayerName(stick);
  const layers = profile.layers as Record<string, Record<string, unknown>>;
  let entries = layers[layer];
  if (!entries) {
    entries = {};
    layers[layer] = entries;
  }
  for (const dir of wheelDirs) {
    const control = `${stick}.${dir}`;
    if (entries[control] === undefined) entries[control] = { block: true };
  }
}

/**
 * Points a stick's wheel at a control (null removes it). The control's hold
 * gesture becomes the wheel's layer action; its other gestures stay. A wrong
 * control — one the editor ignores — is refused. Setting the control another
 * stick used moves it to this stick.
 */
export function setWheelTrigger(
  profile: Profile,
  stick: WheelStick,
  control: string | null,
): Profile {
  let next = structuredClone(profile) as Profile;
  const layer = wheelLayerName(stick);
  const existing = wheelTrigger(next, stick);
  if (existing !== null) {
    next = removeTrigger(next, existing);
    next = dropEmptyLayer(next, stick);
  }
  if (control === null || control === "") return next;
  // The Xbox/Home button is never mapped by padmate. The function key is
  // filtered by the view that knows which key it is (the profile format
  // cannot know).
  if (control === "guide") return profile;
  const other: WheelStick = stick === "ls" ? "rs" : "ls";
  if (wheelTrigger(next, other) === control) {
    next = removeTrigger(next, control);
    next = dropEmptyLayer(next, other);
  }
  const before = bindingAt(next, "base", control) as ProfileBinding;
  const binding = {
    ...before,
    hold: { type: "layer", layer, op: "hold" },
  } as ProfileBinding;
  next = setBinding(next, "base", control, binding) as Profile;
  // The layer action must name a layer that exists, even before its first
  // direction has a shortcut: the daemon refuses a profile that refers to a
  // missing layer. The layer also blocks the stick's directions until they
  // get a shortcut, so the base bindings cannot leak through the wheel.
  ensureWheelLayer(next, stick);
  return next;
}

/**
 * Removes a wheel's legacy per-stick trigger (a hold layer action on the base
 * layer) without touching its shortcuts. Wheels are opened by the function
 * key now; editing a direction clears whatever trigger the old UI wrote.
 */
export function detachWheelTrigger(
  profile: Profile,
  stick: WheelStick,
): Profile {
  const trigger = wheelTrigger(profile, stick);
  if (trigger === null) return profile;
  let next = structuredClone(profile) as Profile;
  next = removeTrigger(next, trigger);
  return next;
}

/**
 * Writes one direction of a stick's wheel. `chord` is a KeySpec chord (the
 * caller normalises it with normaliseChord); "" clears the direction. When a
 * stick has no shortcut left, its layer is removed and its trigger's hold
 * action with it. A cleared direction becomes {block:true}: empty means
 * nothing happens, not that the normal stick binding comes back.
 */
export function setWheelShortcut(
  profile: Profile,
  stick: WheelStick,
  dir: WheelDir,
  chord: string,
): Profile {
  let next = structuredClone(profile) as Profile;
  const layer = wheelLayerName(stick);
  const control = wheelControlName(stick, dir);
  // The editor shows a quick sequence as "6, Enter". Commas separate the
  // key taps; a single chord such as "LCtrl+Z" still stays a plain string.
  const steps = chord
    .split(",")
    .map((step) => step.trim())
    .filter(Boolean);
  if (steps.length === 0) {
    // Nothing to clear (no shortcut, no layer): leave the object untouched.
    if (wheelShortcut(next, stick, dir) === "") return profile;
    next = setBinding(next, layer, control, {
      block: true,
    } as ProfileBinding) as Profile;
  } else {
    // Keep the common single-chord shape identical to older profiles.
    const keys = steps.length === 1 ? steps[0] : steps;
    const binding: ProfileBinding = {
      press: { type: "keys", keys, mode: "tap" },
    };
    // Replacing a chord keeps the user's custom name, as in profile.rs.
    const label = wheelLabel(next, stick, dir);
    if (label) binding.label = label;
    next = setBinding(next, layer, control, binding) as Profile;
    ensureWheelLayer(next, stick);
  }
  const hasShortcut = wheelDirs.some(
    (each) => wheelShortcut(next, stick, each) !== "",
  );
  if (!hasShortcut) {
    const trigger = wheelTrigger(next, stick);
    if (trigger !== null) next = removeTrigger(next, trigger);
    delete (next.layers as Record<string, unknown>)[layer];
  }
  return next;
}

/**
 * Gives a configured wheel direction a display name. Empty text removes the
 * name and lets the radial menu fall back to the shortcut. A direction without
 * a shortcut cannot carry a name; names must never make an empty blocked slot
 * look configured.
 */
export function setWheelLabel(
  profile: Profile,
  stick: WheelStick,
  dir: WheelDir,
  label: string,
): Profile {
  const trimmed = label.trim();
  const layer = wheelLayerName(stick);
  const control = wheelControlName(stick, dir);
  const existing = bindingAt(profile, layer, control) as ProfileBinding;
  if (!trimmed) {
    if (existing.label === undefined) return profile;
    const next = structuredClone(profile) as Profile;
    const { label: _label, ...rest } = existing;
    return setBinding(next, layer, control, rest as ProfileBinding) as Profile;
  }
  if (wheelShortcut(profile, stick, dir) === "") return profile;
  if (existing.label === trimmed) return profile;
  const next = structuredClone(profile) as Profile;
  return setBinding(next, layer, control, {
    ...existing,
    label: trimmed,
  } as ProfileBinding) as Profile;
}

/**
 * The hold action a control already has, if it is not a wheel's: the editor
 * shows a note that the wheel replaces it. Undefined when the control has no
 * hold action or the hold is this wheel's own.
 */
export function foreignHoldAction(
  profile: Profile,
  control: string,
): ProfileBinding["hold"] | undefined {
  const binding = bindingAt(profile, "base", control) as ProfileBinding;
  const hold = binding?.hold;
  if (!hold) return undefined;
  const action = actionOf(hold);
  if (
    action?.type === "layer" &&
    action.op === "hold" &&
    typeof action.layer === "string" &&
    action.layer.startsWith("__wheel_")
  )
    return undefined;
  return hold;
}
