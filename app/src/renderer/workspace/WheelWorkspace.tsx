import {
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useStore } from "zustand";
import type { KeyboardCaptureEvent } from "../../shared/api";
import type { Profile } from "../../shared/generated/schema";
import { type CaptureStep, ShortcutRecorder } from "../drawer/capture-recorder";
import type { EditorStore } from "../editor/editor-store";
import { functionKeyName } from "../editor/key-view";
import {
  detachWheelTrigger,
  setWheelLabel,
  setWheelShortcut,
  type WheelDir,
  type WheelStick,
  wheelDiagonalDirs,
  wheelLabel,
  wheelPrimaryDirs,
  wheelShortcut,
  wheelSticks,
} from "../editor/wheel";
import type { Language } from "../state/store";
import { Switch } from "../ui/controls";

const tx = (language: Language, zh: string, en: string) =>
  language === "en" ? en : zh;

const stickName = (stick: WheelStick, language: Language) =>
  stick === "ls"
    ? tx(language, "左摇杆", "Left stick")
    : tx(language, "右摇杆", "Right stick");

const dirName = (dir: WheelDir, language: Language) => {
  if (dir === "up") return tx(language, "上", "Up");
  if (dir === "down") return tx(language, "下", "Down");
  if (dir === "left") return tx(language, "左", "Left");
  if (dir === "right") return tx(language, "右", "Right");
  if (dir === "upleft") return tx(language, "左上", "Up-left");
  if (dir === "upright") return tx(language, "右上", "Up-right");
  if (dir === "downleft") return tx(language, "左下", "Down-left");
  return tx(language, "右下", "Down-right");
};

const WHEEL_ANGLES: Record<WheelDir, number> = {
  up: 0,
  upright: 45,
  right: 90,
  downright: 135,
  down: 180,
  downleft: 225,
  left: 270,
  upleft: 315,
};

const wheelDirsInOrder = (showDiagonals: boolean): WheelDir[] => {
  const dirs = showDiagonals
    ? [...wheelPrimaryDirs, ...wheelDiagonalDirs]
    : [...wheelPrimaryDirs];
  return dirs.sort((a, b) => WHEEL_ANGLES[a] - WHEEL_ANGLES[b]);
};

/** A clipped annular sector, expressed as percentages of the wheel box. */
const sectorClipPath = (angle: number, halfSpan: number): string => {
  const gap = 1.2;
  const inner = 18.5;
  const outer = 50;
  const steps = 10;
  const start = angle - halfSpan + gap;
  const end = angle + halfSpan - gap;
  const point = (radius: number, degrees: number) => {
    const radians = ((degrees - 90) * Math.PI) / 180;
    return `${(50 + Math.cos(radians) * radius).toFixed(2)}% ${(50 + Math.sin(radians) * radius).toFixed(2)}%`;
  };
  const points: string[] = [];
  for (let step = 0; step <= steps; step += 1) {
    points.push(point(outer, start + ((end - start) * step) / steps));
  }
  for (let step = 0; step <= steps; step += 1) {
    points.push(point(inner, end - ((end - start) * step) / steps));
  }
  return `polygon(${points.join(", ")})`;
};

type RadialConfig = {
  /** Master switch for every radial wheel. */
  enabled: boolean;
  /** Frosted-glass material: light inky glass or a smoky dark glass. */
  material: "light" | "dark";
  /** Left edge of the menu as a fraction of the work area's free travel. */
  x: number;
  /** Top edge of the menu as a fraction of the work area's free travel. */
  y: number;
  rotation: number;
  /** Scale of the menu relative to its design size (0.6 to 1.5). */
  size: number;
  /** Acrylic tint transparency in percent; higher shows more of the window behind. */
  transparency: number;
  /** How each stick opens its own wheel. */
  leftMode: WheelSideMode;
  rightMode: WheelSideMode;
  /** Normalised stick travel at which a Direct push opens the wheel. */
  leftDirectThreshold: number;
  rightDirectThreshold: number;
};

type WheelSideMode = "function" | "direct" | "off";

const RADIAL_SIZE_MIN = 0.6;
const RADIAL_SIZE_MAX = 1.5;
const RADIAL_SIZE_DEFAULT = 0.7;
const RADIAL_TRANSPARENCY_MIN = 0;
const RADIAL_TRANSPARENCY_MAX = 92;
const RADIAL_TRANSPARENCY_DEFAULT = 69;
const RADIAL_DIRECT_MIN = 0.3;
const RADIAL_DIRECT_MAX = 1;
const RADIAL_DIRECT_DEFAULT = 0.8;

const DEFAULT_RADIAL: RadialConfig = {
  enabled: true,
  material: "light",
  x: 0.5,
  y: 0.5,
  rotation: 0,
  size: RADIAL_SIZE_DEFAULT,
  transparency: RADIAL_TRANSPARENCY_DEFAULT,
  leftMode: "function",
  rightMode: "function",
  leftDirectThreshold: RADIAL_DIRECT_DEFAULT,
  rightDirectThreshold: RADIAL_DIRECT_DEFAULT,
};

type RadialApi = {
  getRadial?: () => Promise<Partial<RadialConfig> | null>;
  putRadial?: (config: RadialConfig) => Promise<unknown>;
};

const radialApi = (): RadialApi | undefined =>
  (window as Window & { padmate?: RadialApi }).padmate;

const normaliseRadial = (value: Partial<RadialConfig>): RadialConfig => {
  const rotation = Number.isFinite(value.rotation)
    ? ((Math.round(value.rotation ?? 0) % 360) + 360) % 360
    : 0;
  const clamp = (number: unknown) =>
    typeof number === "number" && Number.isFinite(number)
      ? Math.min(1, Math.max(0, number))
      : 0.5;
  const clampSize = (number: unknown) =>
    typeof number === "number" && Number.isFinite(number)
      ? Math.min(RADIAL_SIZE_MAX, Math.max(RADIAL_SIZE_MIN, number))
      : RADIAL_SIZE_DEFAULT;
  const clampTransparency = (number: unknown) =>
    typeof number === "number" && Number.isFinite(number)
      ? Math.round(
          Math.min(
            RADIAL_TRANSPARENCY_MAX,
            Math.max(RADIAL_TRANSPARENCY_MIN, number),
          ),
        )
      : RADIAL_TRANSPARENCY_DEFAULT;
  const clampDirect = (number: unknown) =>
    typeof number === "number" && Number.isFinite(number)
      ? Math.min(RADIAL_DIRECT_MAX, Math.max(RADIAL_DIRECT_MIN, number))
      : RADIAL_DIRECT_DEFAULT;
  const normaliseMode = (mode: unknown): WheelSideMode =>
    mode === "direct" || mode === "off" ? mode : "function";
  return {
    enabled: value.enabled !== false,
    material: value.material === "dark" ? "dark" : "light",
    x: clamp(value.x),
    y: clamp(value.y),
    rotation: [0, 90, 180, 270].includes(rotation) ? rotation : 0,
    size: clampSize(value.size),
    transparency: clampTransparency(value.transparency),
    leftMode: normaliseMode(value.leftMode),
    rightMode: normaliseMode(value.rightMode),
    leftDirectThreshold: clampDirect(value.leftDirectThreshold),
    rightDirectThreshold: clampDirect(value.rightDirectThreshold),
  };
};

const clampPosition = (value: number) => Math.min(1, Math.max(0, value));

const POSITION_HANDLE_W = 62;
const POSITION_HANDLE_H = 68;

function RadialPositionSettings({
  radial,
  language,
  onChange,
}: {
  radial: RadialConfig;
  language: Language;
  onChange: (patch: Partial<RadialConfig>) => void;
}) {
  const board = useRef<HTMLDivElement>(null);
  const dragging = useRef<number | null>(null);
  const positionAt = (event: ReactPointerEvent<HTMLDivElement>) => {
    const element = board.current;
    if (!element) return null;
    const rect = element.getBoundingClientRect();
    return {
      x: clampPosition(
        (event.clientX - rect.left - POSITION_HANDLE_W / 2) /
          Math.max(1, rect.width - POSITION_HANDLE_W),
      ),
      y: clampPosition(
        (event.clientY - rect.top - POSITION_HANDLE_H / 2) /
          Math.max(1, rect.height - POSITION_HANDLE_H),
      ),
    };
  };
  const percent = (value: number) => Math.round(value * 100);
  const horizontal = percent(radial.x);
  const vertical = percent(radial.y);
  return (
    <div className="wheel-position">
      <div
        ref={board}
        className="wheel-position-board"
        onPointerDown={(event) => {
          if (event.pointerType === "mouse" && event.button !== 0) return;
          const next = positionAt(event);
          if (!next) return;
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
          dragging.current = event.pointerId;
          onChange(next);
        }}
        onPointerMove={(event) => {
          if (dragging.current !== event.pointerId) return;
          const next = positionAt(event);
          if (next) onChange(next);
        }}
        onPointerUp={(event) => {
          if (dragging.current !== event.pointerId) return;
          dragging.current = null;
          event.currentTarget.releasePointerCapture(event.pointerId);
        }}
        onPointerCancel={() => {
          dragging.current = null;
        }}
        onLostPointerCapture={() => {
          dragging.current = null;
        }}
      >
        <span className="wheel-position-board-label">
          {tx(language, "主显示器工作区", "Primary work area")}
        </span>
        <span className="wheel-position-board-dots" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
        <button
          type="button"
          className="wheel-position-handle"
          style={{
            left: `${radial.x * 100}%`,
            top: `${radial.y * 100}%`,
            transform: `translate(${-radial.x * 100}%, ${-radial.y * 100}%)`,
          }}
          aria-label={tx(
            language,
            `径向菜单位置：水平 ${horizontal}%，垂直 ${vertical}%。拖动或用方向键调整`,
            `Radial menu position: ${horizontal}% horizontally, ${vertical}% vertically. Drag or use the arrow keys`,
          )}
          onKeyDown={(event) => {
            const step = event.shiftKey ? 0.05 : 0.02;
            if (event.key === "ArrowLeft") {
              event.preventDefault();
              onChange({ x: clampPosition(radial.x - step) });
            } else if (event.key === "ArrowRight") {
              event.preventDefault();
              onChange({ x: clampPosition(radial.x + step) });
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              onChange({ y: clampPosition(radial.y - step) });
            } else if (event.key === "ArrowDown") {
              event.preventDefault();
              onChange({ y: clampPosition(radial.y + step) });
            } else if (event.key === "Home") {
              event.preventDefault();
              onChange({ x: 0.5, y: 0.5 });
            }
          }}
        >
          <span className="wheel-position-handle-ring" aria-hidden="true" />
          <span className="wheel-position-handle-word">
            {tx(language, "轮盘", "Wheel")}
          </span>
        </button>
      </div>
      <div className="wheel-position-sliders">
        <label className="wheel-position-slider">
          <span>{tx(language, "水平", "Horizontal")}</span>
          <input
            type="range"
            min={0}
            max={1}
            step={0.01}
            value={radial.x}
            onChange={(event) =>
              onChange({ x: clampPosition(Number(event.target.value)) })
            }
          />
          <output>{horizontal}%</output>
        </label>
        <label className="wheel-position-slider">
          <span>{tx(language, "垂直", "Vertical")}</span>
          <input
            type="range"
            min={0}
            max={1}
            step={0.01}
            value={radial.y}
            onChange={(event) =>
              onChange({ y: clampPosition(Number(event.target.value)) })
            }
          />
          <output>{vertical}%</output>
        </label>
        <label className="wheel-position-slider">
          <span>{tx(language, "大小", "Size")}</span>
          <input
            type="range"
            aria-label={tx(language, "轮盘大小", "Radial menu size")}
            min={RADIAL_SIZE_MIN}
            max={RADIAL_SIZE_MAX}
            step={0.01}
            value={radial.size}
            onChange={(event) => onChange({ size: Number(event.target.value) })}
          />
          <output>{Math.round(radial.size * 100)}%</output>
        </label>
        <button
          type="button"
          className="wheel-position-reset"
          onClick={() => onChange({ x: 0.5, y: 0.5 })}
        >
          {tx(language, "恢复居中", "Reset to centre")}
        </button>
      </div>
    </div>
  );
}

export function WheelShortcutField({
  id,
  value,
  disabled,
  language,
  onCommit,
}: {
  id: string;
  value: string;
  disabled: boolean;
  language: Language;
  onCommit: (chord: string) => void;
}) {
  const [active, setActive] = useState(false);
  const [captured, setCaptured] = useState<string | null>(null);
  const [sequenceDraft, setSequenceDraft] = useState<string[] | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const sequenceRef = useRef<string[] | null>(null);
  const recorder = useRef(new ShortcutRecorder());
  const ended = useRef(true);
  const hold = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const latest = useRef({ value, onCommit });
  latest.current = { value, onCommit };
  const clearHold = useCallback(() => {
    if (hold.current === undefined) return;
    clearTimeout(hold.current);
    hold.current = undefined;
  }, []);
  const apply = useCallback(
    (step: CaptureStep) => {
      if (ended.current) return;
      if (!step.done) {
        setCaptured(step.shown);
        return;
      }
      const draft = sequenceRef.current;
      if (draft !== null) {
        clearHold();
        setCaptured(null);
        if (step.chord === null) {
          sequenceRef.current = null;
          setSequenceDraft(null);
          ended.current = true;
          setActive(false);
          return;
        }
        const next = [...draft, step.chord];
        sequenceRef.current = next;
        setSequenceDraft(next);
        recorder.current = new ShortcutRecorder();
        return;
      }
      ended.current = true;
      clearHold();
      setCaptured(null);
      setActive(false);
      const { value: current, onCommit: commit } = latest.current;
      if (step.chord !== null && step.chord !== current) commit(step.chord);
    },
    [clearHold],
  );
  useEffect(() => {
    if (!active) return;
    const api = window.padmate;
    let cancelled = false;
    let session: number | undefined;
    const early: KeyboardCaptureEvent[] = [];
    const receive = (event: KeyboardCaptureEvent) => {
      if (cancelled) return;
      if (session === undefined) {
        early.push(event);
        return;
      }
      if (event.session !== session) return;
      if (event.chord) {
        apply(
          recorder.current.heard(
            event.chord,
            event.physicalChord ?? event.chord,
          ),
        );
      }
      if (!event.active) {
        apply(
          sequenceRef.current !== null || event.reason === "escapeHeld"
            ? recorder.current.cancel()
            : recorder.current.end(),
        );
        setActive(false);
      }
    };
    const stop = api.onCapture(receive);
    void api
      .captureStart()
      .then((id) => {
        session = id;
        if (cancelled) {
          void api.captureStop(id).catch(() => {});
          return;
        }
        for (const event of early) receive(event);
      })
      .catch(() => {
        if (cancelled) return;
        ended.current = true;
        setActive(false);
      });
    return () => {
      cancelled = true;
      stop();
      if (session !== undefined) void api.captureStop(session).catch(() => {});
    };
  }, [active, apply]);
  // The keyboard helper reports key-down chords only. Finish modifier-only
  // shortcuts and a tap of Esc from the key-up, as the original shortcut
  // field does for the daemon protocol.
  useEffect(() => {
    if (!active) return;
    const up = (event: KeyboardEvent) => {
      if (ended.current) return;
      if (event.key === "Escape") {
        clearHold();
        apply(recorder.current.escReleased());
      } else if (
        !(event.ctrlKey || event.altKey || event.shiftKey || event.metaKey)
      ) {
        apply(recorder.current.modifiersReleased());
      }
    };
    window.addEventListener("keyup", up, true);
    return () => window.removeEventListener("keyup", up, true);
  }, [active, apply, clearHold]);
  useEffect(() => clearHold, [clearHold]);
  useEffect(() => {
    if (active && sequenceRef.current !== null) inputRef.current?.focus();
  }, [active]);
  const start = () => {
    if (active || disabled) return;
    recorder.current = new ShortcutRecorder();
    ended.current = false;
    sequenceRef.current = null;
    setSequenceDraft(null);
    setCaptured(null);
    setActive(true);
  };
  const endByHold = () => {
    hold.current = undefined;
    apply(recorder.current.cancel());
  };
  const end = () => {
    if (!active || ended.current) return;
    clearHold();
    apply(recorder.current.end());
    setActive(false);
  };
  const finishSequence = () => {
    const draft = sequenceRef.current;
    if (draft === null) return;
    sequenceRef.current = null;
    setSequenceDraft(null);
    ended.current = true;
    clearHold();
    setCaptured(null);
    setActive(false);
    const next = draft.join(", ");
    if (next !== value) onCommit(next);
  };
  const cancelSequence = () => {
    if (sequenceRef.current === null) return;
    sequenceRef.current = null;
    setSequenceDraft(null);
    ended.current = true;
    clearHold();
    setCaptured(null);
    setActive(false);
  };
  const undoSequenceStep = () => {
    const draft = sequenceRef.current;
    if (!draft || draft.length === 0) return;
    const next = draft.slice(0, -1);
    sequenceRef.current = next;
    setSequenceDraft(next);
    setCaptured(null);
    recorder.current = new ShortcutRecorder();
  };
  const clearSequence = () => {
    if (sequenceRef.current === null) return;
    sequenceRef.current = [];
    setSequenceDraft([]);
    setCaptured(null);
    recorder.current = new ShortcutRecorder();
  };
  const startSequence = () => {
    if (active || disabled) return;
    recorder.current = new ShortcutRecorder();
    ended.current = false;
    const stored = value
      .split(/[,，]/)
      .map((chord) => chord.trim())
      .filter(Boolean);
    sequenceRef.current = stored;
    setSequenceDraft(stored);
    setCaptured(null);
    setActive(true);
  };
  const sequenceActive = sequenceDraft !== null;
  const draftShown =
    sequenceDraft !== null
      ? [...sequenceDraft, ...(captured ? [captured] : [])]
      : null;
  const shown =
    draftShown !== null
      ? draftShown.join(", ")
      : active
        ? (captured ?? "")
        : value;
  return (
    <div className="wheel-capture-field">
      <input
        ref={inputRef}
        id={id}
        className="input wheel-shortcut-input"
        type="text"
        readOnly
        value={shown}
        disabled={disabled}
        data-capturing={active || undefined}
        spellCheck={false}
        autoComplete="off"
        title={tx(
          language,
          sequenceActive
            ? "依次按下快捷键，Enter 也会记录为一步；点“完成”保存，点“取消”放弃"
            : "点击后按下快捷键，例如 Ctrl+Z、Space、F13；留空表示这个方向不触发。要顺序按多个键，请使用右侧的“多键”按钮",
          sequenceActive
            ? "Press shortcuts one after another; Enter is recorded as a step too. Click Finish to save or Cancel to discard."
            : "Click, then press a shortcut such as Ctrl+Z, Space or F13; empty means nothing. For a sequence, use the “Sequence” button",
        )}
        placeholder={
          sequenceActive
            ? tx(language, "请依次按下快捷键…", "Press shortcuts in order…")
            : active
              ? tx(language, "请按下快捷键…", "Press a shortcut…")
              : tx(language, "点击后按下快捷键", "Click to record a shortcut")
        }
        onClick={() => {
          if (!active) start();
        }}
        onBlur={() => {
          if (active && sequenceRef.current !== null) cancelSequence();
          else end();
        }}
        onKeyDown={(event) => {
          if (!active) {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              start();
            }
            return;
          }
          event.preventDefault();
          event.stopPropagation();
          if (event.key !== "Escape") {
            if (!event.repeat) clearHold();
            return;
          }
          if (
            event.repeat ||
            event.nativeEvent.isComposing ||
            event.ctrlKey ||
            event.altKey ||
            event.shiftKey ||
            event.metaKey ||
            hold.current !== undefined
          )
            return;
          hold.current = setTimeout(endByHold, 1000);
        }}
        onKeyUp={(event) => {
          if (!active) return;
          event.preventDefault();
          event.stopPropagation();
        }}
      />
      {!active && !disabled && (
        <button
          type="button"
          className="wheel-capture-sequence"
          aria-label={tx(
            language,
            "按顺序录制多个快捷键",
            "Record a shortcut sequence",
          )}
          title={tx(
            language,
            "按顺序录制多个快捷键；Enter 也会作为一步记录",
            "Record several shortcuts in order; Enter is recorded as a step too",
          )}
          onClick={startSequence}
        >
          {tx(language, "多键", "Seq")}
        </button>
      )}
      {!!value && !active && !disabled && (
        <button
          type="button"
          className="wheel-capture-clear"
          aria-label={tx(language, "清除快捷键", "Clear shortcut")}
          title={tx(language, "清除快捷键", "Clear shortcut")}
          onClick={() => onCommit("")}
        >
          ×
        </button>
      )}
      {sequenceActive && (
        <div className="wheel-sequence-actions">
          <button
            type="button"
            className="wheel-sequence-action"
            onMouseDown={(event) => event.preventDefault()}
            onClick={undoSequenceStep}
            disabled={(sequenceDraft?.length ?? 0) === 0}
          >
            {tx(language, "撤销", "Undo")}
          </button>
          <button
            type="button"
            className="wheel-sequence-action"
            onMouseDown={(event) => event.preventDefault()}
            onClick={clearSequence}
            disabled={(sequenceDraft?.length ?? 0) === 0}
          >
            {tx(language, "清空", "Clear")}
          </button>
          <button
            type="button"
            className="wheel-sequence-action"
            onMouseDown={(event) => event.preventDefault()}
            onClick={finishSequence}
          >
            {tx(language, "完成", "Finish")}
          </button>
          <button
            type="button"
            className="wheel-sequence-action"
            onMouseDown={(event) => event.preventDefault()}
            onClick={cancelSequence}
          >
            {tx(language, "取消", "Cancel")}
          </button>
        </div>
      )}
    </div>
  );
}

function NameField({
  id,
  value,
  disabled,
  language,
  ariaLabel,
  onCommit,
}: {
  id: string;
  value: string;
  disabled: boolean;
  language: Language;
  ariaLabel: string;
  onCommit: (name: string) => void;
}) {
  const [text, setText] = useState(value);
  const focused = useRef(false);
  useEffect(() => {
    if (!focused.current) setText(value);
  }, [value]);
  const finish = () => {
    const next = text.trim();
    if (next !== value) onCommit(next);
    setText(next);
  };
  return (
    <input
      id={id}
      className="input wheel-name-input"
      type="text"
      value={text}
      disabled={disabled}
      maxLength={24}
      spellCheck={false}
      autoComplete="off"
      aria-label={ariaLabel}
      title={tx(
        language,
        "这个方向在轮盘上显示的名称（选填）。留空时显示快捷键文本。",
        "Optional name shown for this direction on the radial menu. Empty shows the shortcut instead.",
      )}
      placeholder={
        disabled
          ? tx(language, "先设置快捷键", "Set a shortcut first")
          : tx(language, "名称（选填）", "Name (optional)")
      }
      onFocus={() => {
        focused.current = true;
      }}
      onChange={(event) => setText(event.currentTarget.value)}
      onBlur={() => {
        focused.current = false;
        finish();
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          event.currentTarget.blur();
        }
      }}
    />
  );
}

/**
 * The wheel area of the mapping page: 呼出轮盘. Two wheels, one per
 * stick, each opened independently by holding the pad's function key,
 * pushing that stick directly, or not at all. Each direction shortcut is
 * stored in the stick's wheel layer (see ../editor/wheel.ts).
 */
export function WheelWorkspace({
  editor,
  info,
  language,
}: {
  editor: EditorStore;
  info: {
    type: string;
    buttonLabels?: Record<string, string>;
    buttonMask?: number;
    axisMask?: number;
  };
  language: Language;
}) {
  const draft = useStore(editor, (state) => state.draft);
  const functionKey = useStore(editor, (state) => state.functionKey);
  const busy = useStore(editor, (state) => state.busy);
  const readOnly = useStore(editor, (state) => state.readOnly);
  const functionName = functionKeyName(functionKey, info);
  const [radial, setRadial] = useState<RadialConfig>(DEFAULT_RADIAL);
  const radialRef = useRef(radial);
  radialRef.current = radial;
  const [diagonalsOpen, setDiagonalsOpen] = useState<
    Record<WheelStick, boolean>
  >({
    ls: false,
    rs: false,
  });
  const [selectedDir, setSelectedDir] = useState<Record<WheelStick, WheelDir>>({
    ls: "up",
    rs: "up",
  });

  useEffect(() => {
    const api = radialApi();
    if (typeof api?.getRadial !== "function") return;
    let alive = true;
    api
      .getRadial()
      .then((value) => {
        if (alive && value) {
          const next = normaliseRadial(value);
          radialRef.current = next;
          setRadial(next);
        }
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const updateRadial = (patch: Partial<RadialConfig>) => {
    const next = normaliseRadial({ ...radialRef.current, ...patch });
    radialRef.current = next;
    setRadial(next);
    const put = radialApi()?.putRadial;
    if (typeof put === "function") void put(next).catch(() => {});
  };

  const editable = !!draft && !busy && !readOnly;
  const commit = (change: (profile: Profile) => Profile) => {
    const state = editor.getState();
    if (!state.draft || state.busy || state.readOnly) return;
    const next = change(state.draft);
    if (next !== state.draft) state.edit(next);
  };

  if (!draft) {
    return (
      <div className="wheel-workspace">
        <p className="wheel-empty">
          {tx(language, "正在载入配置…", "Loading the profile…")}
        </p>
      </div>
    );
  }

  return (
    <section
      className="wheel-workspace"
      aria-label={tx(language, "呼出轮盘", "Radial shortcuts")}
    >
      <div className="wheel-intro">
        <h2>{tx(language, "呼出轮盘", "Radial shortcuts")}</h2>
        <div className="wheel-feature-toggle">
          <div className="wheel-feature-toggle-copy">
            <span className="wheel-feature-toggle-title">
              {tx(language, "启用呼出轮盘", "Enable radial shortcuts")}
            </span>
            <span className="wheel-feature-toggle-note">
              {tx(
                language,
                "关闭后，所有轮盘都不再弹出；功能键和摇杆都按普通按键映射处理。",
                "When off, neither wheel opens; the function key and both sticks keep their ordinary mappings.",
              )}
            </span>
          </div>
          <Switch
            id="wheel-enabled"
            checked={radial.enabled}
            label={tx(language, "启用呼出轮盘", "Enable radial shortcuts")}
            onChange={(enabled) => updateRadial({ enabled })}
          />
        </div>
        <p>
          {tx(
            language,
            `每只摇杆可以单独选择呼出方式：功能键呼出（按住 ${functionName} 再推这只摇杆）、直接推呼出（不用按功能键，直接推这只摇杆）或不呼出（这只摇杆始终走普通映射）。功能键呼出时，推动摇杆选择方向，回到中间时触发并关闭；直接推呼出时，先推到方向触发幅度打开轮盘，继续推到“触发快捷键幅度”才算选中并锁定方向，之后往回松手也保持选中，回到中间时触发；没到触发幅度就松手会取消。直接推打开的轮盘可按功能键取消，不触发方向；取消后要松开功能键并让摇杆回中，才能再次呼出。每只摇杆默认四个方向，还可以再加四个斜向方向，最多八个；设置快捷键后可以再填一个显示名称，轮盘优先显示名称；留空的方向不触发。`,
            `Choose how each stick opens its own wheel: Function key (hold ${functionName}, then push the stick), Direct push (just push the stick), or Off (the stick keeps its ordinary mapping). In Function key mode, push toward a shortcut and centre the stick to fire it and close. In Direct push mode, pushing past the stick's direction trigger opens the wheel; pushing past the “Fire at” travel selects and latches a shortcut, which stays selected while the stick eases back and fires when it centres; releasing before the trigger travel cancels. Press the function key while a Direct wheel is open to cancel it without firing; release the key and centre the stick before opening a wheel again. Each stick starts with four directions and can add four diagonals, up to eight; a configured shortcut can also have a display name, which the menu prefers; empty slots do nothing.`,
          )}
        </p>
        <p className="wheel-hint">
          {tx(
            language,
            "轮盘打开时，这只摇杆临时用来选方向（四向或八向），旋钮模式暂停，关闭后恢复原样。直接推轮盘打开时按功能键会取消它，这次按下不会打开功能键侧轮盘。较早版本里每只摇杆单独设置的长按呼出键已停用。",
            "While a wheel is open, its stick selects a direction (four- or eight-way); knob mode pauses and resumes when it closes. The function key cancels an open Direct wheel, and that press does not open a Function-mode wheel. The per-stick hold triggers from older versions no longer take part.",
          )}
        </p>
        <p className="wheel-hint">
          {tx(
            language,
            "通常功能键只在至少一侧选择“功能键呼出”时用于打开轮盘，否则按普通映射处理；直接推轮盘已经打开时，功能键改为取消它（这次按下不打开功能键侧轮盘，也不触发普通绑定）。功能键可在“设置 → 手柄”中更换。",
            "Normally the function key opens wheels only when at least one side is set to Function key; otherwise it stays ordinary. While a Direct wheel is open it instead cancels that wheel — that press neither opens a Function-mode wheel nor fires its ordinary binding. It can still be changed in Settings → Controllers.",
          )}
        </p>
      </div>
      <section
        className="wheel-settings"
        aria-label={tx(language, "轮盘显示设置", "Radial menu settings")}
      >
        <h3>{tx(language, "轮盘显示", "Radial menu display")}</h3>
        <div className="wheel-setting-row">
          <span className="wheel-setting-label">
            {tx(language, "呼出位置", "Position")}
          </span>
          <span className="wheel-position-value">
            {tx(
              language,
              `水平 ${Math.round(radial.x * 100)}% · 垂直 ${Math.round(radial.y * 100)}%`,
              `Horizontal ${Math.round(radial.x * 100)}% · Vertical ${Math.round(radial.y * 100)}%`,
            )}
          </span>
        </div>
        <RadialPositionSettings
          radial={radial}
          language={language}
          onChange={updateRadial}
        />
        <p className="wheel-setting-note">
          {tx(
            language,
            "拖动小轮盘，或用滑块设置它在主显示器工作区内的位置：0% 贴左/上，100% 贴右/下。位置会按屏幕工作区与缩放自动调整，始终留在可见范围内。旁边的“大小”滑块可在 60%～150% 之间调整轮盘：默认 70%，调小后占用的屏幕更少。",
            "Drag the mini wheel, or use the sliders, to choose its position in the primary work area: 0% is flush left/top and 100% flush right/bottom. It adapts to the work area and scaling so it always stays on screen. The Size slider next to them scales the menu from 60% to 150%; the default is 85% and a smaller menu covers less of the screen.",
          )}
        </p>
        <div className="wheel-setting-row">
          <span className="wheel-setting-label">
            {tx(language, "轮盘材质", "Menu material")}
          </span>
          <div className="wheel-segment wheel-material-segment">
            <button
              type="button"
              aria-pressed={radial.material === "light"}
              className={radial.material === "light" ? "is-on" : undefined}
              onClick={() => updateRadial({ material: "light" })}
            >
              {tx(language, "浅色磨砂", "Light frosted")}
            </button>
            <button
              type="button"
              aria-pressed={radial.material === "dark"}
              className={radial.material === "dark" ? "is-on" : undefined}
              onClick={() => updateRadial({ material: "dark" })}
            >
              {tx(language, "烟熏磨砂", "Smoky frosted")}
            </button>
          </div>
          <p className="wheel-setting-note">
            {tx(
              language,
              "浅色磨砂是乳白玻璃配深色文字，烟熏磨砂延续深色界面配白色文字；两种材质都没有外圈阴影，切换后立即生效。",
              "Light frosted is milky glass with dark text; smoky frosted keeps the dark interface with white text. Both are shadowless and switch immediately.",
            )}
          </p>
        </div>
        <p className="wheel-setting-note">
          {tx(
            language,
            "磨砂背景由 Windows 原生亚克力实时提供，会跟随后面的窗口更新；模糊由系统决定，应用内不提供强度调节。",
            "The frosted backdrop uses Windows' native acrylic in real time and follows the window behind it. The blur is controlled by Windows and has no in-app strength setting.",
          )}
        </p>
        <div className="wheel-setting-row">
          <span className="wheel-setting-label">
            {tx(language, "面板透明度", "Panel transparency")}
          </span>
          <label className="wheel-position-slider wheel-transparency-slider">
            <input
              type="range"
              min={RADIAL_TRANSPARENCY_MIN}
              max={RADIAL_TRANSPARENCY_MAX}
              step={1}
              value={radial.transparency}
              aria-label={tx(language, "面板透明度", "Panel transparency")}
              onChange={(event) =>
                updateRadial({
                  transparency: Number(event.currentTarget.value),
                })
              }
            />
            <output>{Math.round(radial.transparency)}%</output>
          </label>
          <p className="wheel-setting-note">
            {tx(
              language,
              "数值越高，面板越透明，越能透出后面的窗口；默认 69%，最高 92%（避免完全看不见）。",
              "Higher lets more of the window behind show through; default 69%, capped at 92% so the panel stays visible.",
            )}
          </p>
        </div>
        <div className="wheel-setting-row">
          <span className="wheel-setting-label">
            {tx(language, "手柄旋转", "Controller rotation")}
          </span>
          <div className="wheel-segment">
            {[0, 90, 180, 270].map((degrees) => (
              <button
                key={degrees}
                type="button"
                aria-pressed={radial.rotation === degrees}
                className={radial.rotation === degrees ? "is-on" : undefined}
                onClick={() => updateRadial({ rotation: degrees })}
              >
                {degrees}°
              </button>
            ))}
          </div>
          <p className="wheel-setting-note">
            {tx(
              language,
              "顺时针旋转手柄使用时，用这里补偿方向：例如转 90° 后向上推摇杆，仍然对应轮盘的上方。",
              "Compensate for holding the controller turned clockwise: at 90°, pushing up still picks the top slot.",
            )}
          </p>
        </div>
        <p className="wheel-setting-note">
          {tx(
            language,
            "左右摇杆的呼出方式相互独立。例如只让左侧“直接推呼出”、右侧“不呼出”。想让哪只摇杆保留普通功能，就把那一侧设为“不呼出”。",
            "The two sticks are independent. For example, set the left stick to Direct push and the right stick to Off. To keep a stick's ordinary mapping, set that side to Off.",
          )}
        </p>
      </section>
      <div className="wheel-cards">
        {wheelSticks.map((stick) => {
          const hasDiagonals = wheelDiagonalDirs.some(
            (dir) => wheelShortcut(draft, stick, dir) !== "",
          );
          const showDiagonals = diagonalsOpen[stick] || hasDiagonals;
          const selected = selectedDir[stick];
          const activeDir: WheelDir =
            !showDiagonals && wheelDiagonalDirs.some((dir) => dir === selected)
              ? "up"
              : selected;
          const wheelDirsNow = wheelDirsInOrder(showDiagonals);
          const sectorHalfSpan = showDiagonals ? 22.5 : 45;
          const chooseDir = (dir: WheelDir) =>
            setSelectedDir((current) => ({ ...current, [stick]: dir }));
          const count = [...wheelPrimaryDirs, ...wheelDiagonalDirs].filter(
            (dir) => wheelShortcut(draft, stick, dir) !== "",
          ).length;
          const mode = stick === "ls" ? radial.leftMode : radial.rightMode;
          const setMode = (next: WheelSideMode) =>
            updateRadial(
              stick === "ls" ? { leftMode: next } : { rightMode: next },
            );
          const directThreshold =
            stick === "ls"
              ? radial.leftDirectThreshold
              : radial.rightDirectThreshold;
          const setDirectThreshold = (next: number) =>
            updateRadial(
              stick === "ls"
                ? { leftDirectThreshold: next }
                : { rightDirectThreshold: next },
            );
          return (
            <section
              key={stick}
              className="wheel-card"
              aria-label={stickName(stick, language)}
            >
              <div className="wheel-card-head">
                <h3>{stickName(stick, language)}</h3>
                <span className="wheel-card-count">
                  {tx(language, `已设置 ${count} 个`, `${count} set`)}
                </span>
              </div>
              <div className="wheel-card-mode">
                <span className="wheel-card-mode-label">
                  {tx(language, "呼出方式", "Open with")}
                </span>
                <fieldset
                  className="wheel-segment wheel-side-mode-segment"
                  aria-label={tx(
                    language,
                    `${stickName(stick, language)}呼出方式`,
                    `${stickName(stick, language)} open mode`,
                  )}
                >
                  {(
                    [
                      ["function", tx(language, "功能键呼出", "Function key")],
                      ["direct", tx(language, "直接推呼出", "Direct push")],
                      ["off", tx(language, "不呼出", "Off")],
                    ] as const
                  ).map(([value, label]) => (
                    <button
                      key={value}
                      type="button"
                      aria-pressed={mode === value}
                      className={mode === value ? "is-on" : undefined}
                      onClick={() => setMode(value)}
                    >
                      {label}
                    </button>
                  ))}
                </fieldset>
              </div>
              <p className="wheel-card-lead">
                {mode === "function"
                  ? tx(
                      language,
                      `按住 ${functionName} 时用这个摇杆选择方向，回中触发`,
                      `Hold ${functionName} and push this stick; centre it to fire`,
                    )
                  : mode === "direct"
                    ? tx(
                        language,
                        "推过方向触发幅度就打开轮盘；继续推到触发幅度才选中并锁定方向，之后松手回中一定触发；没到触发幅度就松手会取消；打开后按功能键可取消轮盘，不触发方向；未设置快捷键时仍走普通映射",
                        "Push past the direction trigger to open the wheel; push farther to the fire travel to select and latch a shortcut, then centre to fire — releasing earlier cancels. Press the function key while open to cancel without firing. With no shortcuts set, it keeps the ordinary mapping",
                      )
                    : tx(
                        language,
                        "不呼出轮盘；这个摇杆始终按普通映射",
                        "No wheel; this stick always keeps its ordinary mapping",
                      )}
              </p>
              {mode === "direct" && (
                <>
                  <div className="wheel-card-mode wheel-card-threshold">
                    <span className="wheel-card-mode-label">
                      {tx(language, "触发快捷键幅度", "Fire at")}
                    </span>
                    <label className="wheel-position-slider wheel-direct-threshold-slider">
                      <input
                        type="range"
                        min={Math.round(RADIAL_DIRECT_MIN * 100)}
                        max={Math.round(RADIAL_DIRECT_MAX * 100)}
                        step={5}
                        value={Math.round(directThreshold * 100)}
                        aria-label={tx(
                          language,
                          `${stickName(stick, language)}触发快捷键幅度`,
                          `${stickName(stick, language)} shortcut trigger travel`,
                        )}
                        onChange={(event) =>
                          setDirectThreshold(
                            Number(event.currentTarget.value) / 100,
                          )
                        }
                      />
                      <output>{Math.round(directThreshold * 100)}%</output>
                    </label>
                  </div>
                  <p className="wheel-setting-note">
                    {tx(
                      language,
                      "推过这个摇杆的“方向触发幅度”就会打开轮盘；继续推到这一幅度才算选中并锁定方向。锁定后往回松手仍会保持选中，回到中间时触发；没到这一幅度就松手会取消且不触发。默认 80%。",
                      "The wheel opens once this stick passes its direction trigger; push farther to this travel to select and latch a shortcut. Once latched, easing back toward centre keeps the selection and it fires when the stick centres; releasing before reaching this travel cancels without firing. Default 80%.",
                    )}
                  </p>
                </>
              )}
              <div className="wheel-picker">
                <fieldset
                  className="wheel-picker-wheel"
                  aria-label={tx(
                    language,
                    `${stickName(stick, language)}轮盘方向`,
                    `${stickName(stick, language)} wheel directions`,
                  )}
                >
                  {wheelDirsNow.map((dir) => {
                    const angle = WHEEL_ANGLES[dir];
                    const active = dir === activeDir;
                    const shortcut = wheelShortcut(draft, stick, dir);
                    const label = wheelLabel(draft, stick, dir);
                    const summary =
                      shortcut === ""
                        ? tx(language, "未设置", "not set")
                        : label
                          ? `${label}，${shortcut}`
                          : shortcut;
                    const direction = dirName(dir, language);
                    return (
                      <button
                        key={dir}
                        type="button"
                        className="wheel-sector"
                        style={{
                          clipPath: sectorClipPath(angle, sectorHalfSpan),
                        }}
                        aria-pressed={active}
                        aria-label={tx(
                          language,
                          `${direction}方向：${summary}${active ? "，正在编辑" : ""}`,
                          `${direction} direction: ${summary}${active ? ", editing" : ""}`,
                        )}
                        title={
                          shortcut === ""
                            ? tx(
                                language,
                                `${direction}：未设置`,
                                `${direction}: not set`,
                              )
                            : label
                              ? `${direction}：${label}（${shortcut}）`
                              : `${direction}：${shortcut}`
                        }
                        onClick={() => chooseDir(dir)}
                      />
                    );
                  })}
                  <div className="wheel-sector-labels" aria-hidden="true">
                    {wheelDirsNow.map((dir) => {
                      const angle = WHEEL_ANGLES[dir];
                      const active = dir === activeDir;
                      const shortcut = wheelShortcut(draft, stick, dir);
                      const label = wheelLabel(draft, stick, dir);
                      const labelStyle: CSSProperties = {
                        transform: `translate(-50%, -50%) rotate(${angle}deg) translateY(-76px) rotate(${-angle}deg)`,
                      };
                      return (
                        <span
                          key={dir}
                          className="wheel-sector-label"
                          style={labelStyle}
                          data-selected={active || undefined}
                          data-empty={shortcut === "" || undefined}
                        >
                          <span className="wheel-sector-dir">
                            {dirName(dir, language)}
                          </span>
                          <span className="wheel-sector-key">
                            {shortcut === ""
                              ? tx(language, "未设置", "—")
                              : label || shortcut}
                          </span>
                        </span>
                      );
                    })}
                  </div>
                  <div className="wheel-picker-hub" aria-hidden="true">
                    <span className="wheel-picker-hub-title">
                      {stick === "ls"
                        ? tx(language, "左", "L")
                        : tx(language, "右", "R")}
                    </span>
                    <span className="wheel-picker-hub-sub">
                      {tx(language, "摇杆", "stick")}
                    </span>
                  </div>
                </fieldset>
                <p className="wheel-picker-hint">
                  {tx(
                    language,
                    "点轮盘上的方向来选择，在下方设置它的快捷键和显示名称。",
                    "Click a direction on the wheel, then set its shortcut and display name below.",
                  )}
                </p>
              </div>
              <div className="wheel-dir-editor" aria-live="polite">
                <div className="wheel-dir-editor-head">
                  <span className="wheel-dir-editor-kicker">
                    {tx(language, "正在设置", "Editing")}
                  </span>
                  <strong>{dirName(activeDir, language)}</strong>
                </div>
                <div className="wheel-dir-editor-fields">
                  <div className="wheel-dir-field">
                    <label htmlFor={`wheel-${stick}-${activeDir}`}>
                      {tx(language, "快捷键", "Shortcut")}
                    </label>
                    <WheelShortcutField
                      key={`shortcut-${stick}-${activeDir}`}
                      id={`wheel-${stick}-${activeDir}`}
                      value={wheelShortcut(draft, stick, activeDir)}
                      disabled={!editable}
                      language={language}
                      onCommit={(chord) =>
                        commit((profile) =>
                          setWheelShortcut(
                            detachWheelTrigger(profile, stick),
                            stick,
                            activeDir,
                            chord,
                          ),
                        )
                      }
                    />
                  </div>
                  <div className="wheel-dir-field">
                    <label htmlFor={`wheel-${stick}-${activeDir}-name`}>
                      {tx(
                        language,
                        "显示名称（选填）",
                        "Display name (optional)",
                      )}
                    </label>
                    <NameField
                      key={`name-${stick}-${activeDir}`}
                      id={`wheel-${stick}-${activeDir}-name`}
                      value={wheelLabel(draft, stick, activeDir)}
                      disabled={
                        !editable ||
                        wheelShortcut(draft, stick, activeDir) === ""
                      }
                      language={language}
                      ariaLabel={tx(
                        language,
                        `${stickName(stick, language)} ${dirName(activeDir, language)}方向名称（选填）`,
                        `${stickName(stick, language)} ${dirName(activeDir, language)} direction name (optional)`,
                      )}
                      onCommit={(name) =>
                        commit((profile) =>
                          setWheelLabel(profile, stick, activeDir, name),
                        )
                      }
                    />
                  </div>
                </div>
                <p className="wheel-dir-editor-note">
                  {tx(
                    language,
                    "点击快捷键框后直接按组合键；按 Esc 或点别处取消。设置快捷键后，可以再填一个显示名称。",
                    "Click the shortcut box, then press the keys; Esc or clicking elsewhere cancels. A display name can be set once a shortcut exists.",
                  )}
                </p>
              </div>
              <div className="wheel-diagonal-toggle">
                {!showDiagonals ? (
                  <button
                    type="button"
                    onClick={() => {
                      setDiagonalsOpen((open) => ({ ...open, [stick]: true }));
                      chooseDir("upleft");
                    }}
                  >
                    {tx(
                      language,
                      "＋ 添加斜向快捷键",
                      "+ Add diagonal shortcuts",
                    )}
                  </button>
                ) : !hasDiagonals ? (
                  <button
                    type="button"
                    onClick={() => {
                      setDiagonalsOpen((open) => ({ ...open, [stick]: false }));
                      chooseDir("up");
                    }}
                  >
                    {tx(language, "收起斜向快捷键", "Hide diagonal shortcuts")}
                  </button>
                ) : (
                  <span>
                    {tx(
                      language,
                      "已启用八向轮盘；清空全部斜向快捷键后恢复四向",
                      "Eight-way wheel enabled; clear every diagonal shortcut to return to four-way",
                    )}
                  </span>
                )}
              </div>
            </section>
          );
        })}
      </div>
    </section>
  );
}
