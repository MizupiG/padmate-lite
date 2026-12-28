import { useMemo, useRef } from "react";
import { useStore } from "zustand";
import type { DeviceInfo } from "../../shared/api";
import type { ProfileBinding } from "../../shared/generated/schema";
import { ControlIcon, controlIcon } from "../controller/control-icon";
import { listControlName } from "../controller/control-names";
import {
  controllerLabels,
  familyName,
  padHasFunctionKey,
} from "../controller/controller-model";
import {
  actionText,
  canonicalControl,
  gestureName,
  isIgnoredControl,
  savedForm,
  swapView,
  usedGestures,
} from "../editor/editor-model";
import type { EditorStore } from "../editor/editor-store";
import { withInherited } from "../editor/inheritance";
import { effectiveView, functionKeyName, viewName } from "../editor/key-view";
import {
  wheelControlName,
  wheelDirs,
  wheelShortcut,
  wheelSticks,
} from "../editor/wheel";
import { defaultProfileName, isDefaultProfile } from "../state/library-model";
import { missingMacros } from "../state/macro-context";
import type { Language } from "../state/store";
import { Dialog } from "../ui/controls";
import { calloutFor } from "./ControllerWorkspace";

const tx = (language: Language, zh: string, en: string) =>
  language === "en" ? en : zh;

// The key list's names are shared with the scripts page.
export { listControlName };

/**
 * Every binding of the edited layer in one list, or of the function
 * set when the page shows it; the function key is listed as such, and
 * there is nothing to open on it.
 */
export function BindingsListDialog({
  open,
  editor,
  info,
  language,
  onClose,
  onSelect,
}: {
  open: boolean;
  editor: EditorStore;
  info?: DeviceInfo;
  language: Language;
  onClose: () => void;
  onSelect: (control: string) => void;
}) {
  const draft = useStore(editor, (value) => value.draft);
  const pad = info ?? { type: "" };
  const functionKey = useStore(editor, (value) => value.functionKey);
  const view = effectiveView(
    useStore(editor, (value) => value.view),
    pad,
    functionKey,
  );
  // The profile a hand-written file extends (ADR-0013): what it takes
  // from it is in the list too, as the profile's own.
  const parent = useStore(editor, (value) => value.parent);
  // The list shows what is saved: a shortcut cleared in the drawer is not in
  // it, though the draft keeps its empty card.
  const profile = useMemo(
    () => (draft ? savedForm(draft, parent) : null),
    [draft, parent],
  );
  const effective = useMemo(
    () => (profile ? withInherited(profile, parent) : null),
    [profile, parent],
  );
  // The set shown stands where the base layer does.
  const shown = useMemo(
    () => (effective ? swapView(effective, view) : null),
    [effective, view],
  );
  const id = useStore(editor, (value) => value.id);
  const actions = useStore(
    editor,
    (value) => value.description?.metadata.actions,
  );
  const profiles = useStore(editor, (value) => value.profiles);
  const macros = useStore(editor, (value) => value.macros);
  // The chip a row opened. Closing then focuses the drawer it opened (or the
  // chip) instead of the menu button that opened the list.
  const chosen = useRef("");
  if (!profile || !effective || !shown) return null;
  const missing = missingMacros(macros);
  const labels = info
    ? controllerLabels(info.type, info.buttonLabels, info.buttonMask, language)
    : {};
  const family = familyName(pad.type);
  const fixedName = functionKeyName(functionKey, pad);
  const functionKeyHint = tx(
    language,
    "按住时呼出轮盘",
    "Hold to open the radial wheels",
  );
  const subtitle = [
    isDefaultProfile(id) ? defaultProfileName(language) : profile.name,
    ...(view === "normal" ? [] : [viewName(view, language)]),
  ].join(" · ");
  // The radial shortcuts live in their own layers; in the wheel view the list
  // shows them instead of the usual keys (they open no drawer, so the rows
  // are not buttons).
  if (view === "wheel") {
    const wheelRows = wheelSticks.flatMap((stick) =>
      wheelDirs.flatMap((dir) => {
        const chord = wheelShortcut(effective, stick, dir);
        if (!chord) return [];
        const control = wheelControlName(stick, dir);
        return [{ control, chord }];
      }),
    );
    return (
      <Dialog
        open={open}
        title={tx(language, "所有按键", "All keys")}
        subtitle={subtitle}
        closeLabel={tx(language, "关闭按键列表", "Close key list")}
        onClose={onClose}
        className="bindings-dialog"
      >
        {wheelRows.length ? null : (
          <p className="dialog-text">
            {tx(
              language,
              "尚未设置任何轮盘快捷键。",
              "No radial shortcuts are set yet.",
            )}
          </p>
        )}
        <ul className="bindings-list">
          {wheelRows.map(({ control, chord }) => (
            <li key={control}>
              <div className="bindings-fixed">
                <span className="bindings-control">
                  <ControlIcon icon={controlIcon(control, family, labels)} />
                  {listControlName(control, labels, language)}
                </span>
                <span className="bindings-label">
                  {tx(
                    language,
                    `按住 ${fixedName} 呼出`,
                    `Hold ${fixedName} to open`,
                  )}
                </span>
                <span className="bindings-actions">
                  {actionText(
                    {
                      type: "keys",
                      keys: chord,
                      mode: "tap",
                    } as ProfileBinding["press"],
                    language,
                    actions,
                    profiles,
                    missing,
                  )}
                </span>
              </div>
            </li>
          ))}
        </ul>
      </Dialog>
    );
  }
  // What a set binds on the function key or the Xbox button is ignored
  // (ADR-0012): not listed.
  const rows = Object.entries(shown.layers.base).filter(
    ([key, binding]) =>
      key !== "color" &&
      !isIgnoredControl(key, functionKey) &&
      typeof binding === "object" &&
      binding,
  ) as [string, ProfileBinding][];
  return (
    <Dialog
      open={open}
      title={tx(language, "所有按键", "All keys")}
      subtitle={subtitle}
      closeLabel={tx(language, "关闭按键列表", "Close key list")}
      onClose={onClose}
      className="bindings-dialog"
      returnFocus={() => {
        const callout = chosen.current;
        chosen.current = "";
        if (!callout) return null;
        return (
          // The drawer's heading, where the drawer puts focus when it opens.
          document.querySelector<HTMLElement>(
            '[data-testid="mapping-editor"] .drawer-title[tabindex]',
          ) ??
          document.querySelector<HTMLElement>(
            `button[data-callout="${CSS.escape(callout)}"]`,
          )
        );
      }}
    >
      {rows.length ? null : (
        <p className="dialog-text">
          {tx(language, "尚未设置任何按键。", "No keys are set yet.")}
        </p>
      )}
      <ul className="bindings-list">
        {rows.map(([control, binding]) => {
          const key = canonicalControl(control);
          return (
            <li key={control}>
              <button
                type="button"
                onClick={() => {
                  chosen.current = calloutFor(key);
                  onSelect(chosen.current);
                }}
              >
                <span className="bindings-control">
                  <ControlIcon icon={controlIcon(key, family, labels)} />
                  {listControlName(key, labels, language)}
                </span>
                <span className="bindings-label">{binding.label ?? ""}</span>
                <span className="bindings-actions">
                  {binding.block
                    ? tx(
                        language,
                        "已屏蔽（在配置文件中设置）",
                        "Blocked (set in file)",
                      )
                    : usedGestures(binding)
                        .map((gesture) =>
                          [
                            gestureName(gesture, language),
                            // A script (macro) is marked like on a chip.
                            binding[gesture]?.type === "macro"
                              ? tx(language, "脚本", "Script")
                              : "",
                            actionText(
                              binding[gesture],
                              language,
                              actions,
                              profiles,
                              missing,
                            ),
                          ]
                            .filter(Boolean)
                            .join(" "),
                        )
                        .join(" · ")}
                </span>
              </button>
            </li>
          );
        })}
        {padHasFunctionKey(functionKey, pad.type) && (
          <li>
            <div
              className="bindings-fixed"
              data-testid="function-key-row"
              title={functionKeyHint}
            >
              <span className="bindings-control">
                <ControlIcon
                  icon={controlIcon(functionKey, family, {
                    ...labels,
                    [functionKey]: fixedName,
                  })}
                />
                {fixedName}
              </span>
              <span className="bindings-label">
                {tx(language, "功能键", "Function key")}
              </span>
              <span className="bindings-actions">{functionKeyHint}</span>
            </div>
          </li>
        )}
      </ul>
    </Dialog>
  );
}
