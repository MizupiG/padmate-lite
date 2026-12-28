import { useStore } from "zustand";
import type { EditorStore } from "../editor/editor-store";
import { effectiveView, type PadNames, viewOptions } from "../editor/key-view";
import type { Language } from "../state/store";
import { Segmented } from "../ui/controls";

/**
 * The switch at the top of the mapping page: the usual bindings, or the
 * wheel shortcuts opened by holding a trigger. The page edits the one
 * chosen; the choice is not saved in the profile.
 */
export function KeyViewSwitch({
  editor,
  pad,
  language,
}: {
  editor: EditorStore;
  pad: PadNames;
  language: Language;
}) {
  const stored = useStore(editor, (state) => state.view);
  const loaded = useStore(editor, (state) => !!state.draft);
  const functionKey = useStore(editor, (state) => state.functionKey);
  const options = viewOptions(pad, language, functionKey);
  if (options.length < 2) return null;
  return (
    <div className="key-view-bar">
      <Segmented
        label={language === "en" ? "Keys being edited" : "编辑的按键"}
        testId="key-view"
        small
        disabled={!loaded}
        options={options}
        value={effectiveView(stored, pad, functionKey)}
        onChange={(view) => editor.getState().setView(view)}
      />
    </div>
  );
}
