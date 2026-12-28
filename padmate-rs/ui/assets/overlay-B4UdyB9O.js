import { aO as maxHintsShown, v as controllerLabels, E as listControlName, c as canonicalControl, aP as defaultToastHoldMs, r as reactExports, q as defaultOverlayPrefs, aQ as hintsFadeMs, aR as hintsLayout, aS as scriptPanelLines, j as jsxRuntimeExports, aN as clientExports } from "./control-names-BaTGt2im.js";
const order = [
  "south",
  "east",
  "west",
  "north",
  "leftshoulder",
  "rightshoulder",
  "lt",
  "lt.full",
  "rt",
  "rt.full",
  "dpad.up",
  "dpad.down",
  "dpad.left",
  "dpad.right",
  "dpad.upleft",
  "dpad.upright",
  "dpad.downleft",
  "dpad.downright",
  "back",
  "start",
  "guide",
  "leftstick",
  "rightstick",
  ...["ls", "rs"].flatMap((stick) => [
    ...["up", "down", "left", "right", "upleft", "upright"].map(
      (direction) => `${stick}.${direction}`
    ),
    `${stick}.downleft`,
    `${stick}.downright`,
    `${stick}.active`,
    `${stick}.inner`,
    `${stick}.outer`,
    `${stick}.cw`,
    `${stick}.ccw`
  ]),
  "leftx+",
  "leftx-",
  "lefty+",
  "lefty-",
  "rightx+",
  "rightx-",
  "righty+",
  "righty-",
  "lefttrigger+",
  "lefttrigger-",
  "righttrigger+",
  "righttrigger-",
  "paddle1",
  "paddle2",
  "paddle3",
  "paddle4",
  "misc1",
  "misc2",
  "misc3",
  "misc4",
  "misc5",
  "misc6",
  "touchpad"
];
const rank = new Map(order.map((control, index) => [control, index]));
function position(control) {
  return rank.get(canonicalControl(control)) ?? order.length;
}
function arrangeHints(entries) {
  const sorted = [...entries].sort(
    (a, b) => position(a.control) - position(b.control) || (a.control < b.control ? -1 : a.control > b.control ? 1 : 0)
  );
  return {
    shown: sorted.slice(0, maxHintsShown),
    more: sorted.length > maxHintsShown
  };
}
function hintControlName(control, pad, language) {
  const labels = controllerLabels(
    pad?.type ?? "",
    pad?.buttonLabels,
    pad?.buttonMask,
    language
  );
  return listControlName(control, labels, language);
}
const toastFadeInMs = 120;
const toastHoldMs = defaultToastHoldMs;
const toastFadeOutMs = 300;
function toastSchedule(reducedMotion, holdMs = toastHoldMs) {
  if (reducedMotion) return { fadeOutAt: holdMs, endAt: holdMs };
  const fadeOutAt = toastFadeInMs + holdMs;
  return { fadeOutAt, endAt: fadeOutAt + toastFadeOutMs };
}
function prefersReducedMotion() {
  try {
    return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}
function Overlay({ api = window.padmateOverlay }) {
  const [toast, setToast] = reactExports.useState(
    null
  );
  const [opacity, setOpacity] = reactExports.useState(defaultOverlayPrefs.opacity);
  const [hints, setHints] = reactExports.useState(null);
  const [scriptPanels, setScriptPanels] = reactExports.useState(null);
  const [position2, setPosition] = reactExports.useState(
    defaultOverlayPrefs.position
  );
  reactExports.useEffect(() => {
    if (!api) return;
    return api.onPrefs((settings) => setOpacity(settings.opacity));
  }, [api]);
  reactExports.useEffect(() => {
    if (!api) return;
    let timers = [];
    const clear = () => {
      for (const timer of timers) clearTimeout(timer);
      timers = [];
    };
    const stop = api.onToast((text, ms) => {
      clear();
      const { fadeOutAt, endAt } = toastSchedule(prefersReducedMotion(), ms);
      setToast({ text, phase: "in" });
      timers = [
        setTimeout(
          () => setToast((now) => now ? { ...now, phase: "out" } : now),
          fadeOutAt
        ),
        setTimeout(() => setToast(null), endAt)
      ];
    });
    return () => {
      stop();
      clear();
    };
  }, [api]);
  reactExports.useEffect(() => {
    if (!api) return;
    let gone;
    const stop = api.onHints((message) => {
      if (gone) clearTimeout(gone);
      gone = void 0;
      setPosition(message.position);
      if (message.entries.length > 0) {
        setHints({ message, visible: true });
        return;
      }
      setHints((now) => now ? { ...now, visible: false } : now);
      gone = setTimeout(
        () => {
          gone = void 0;
          setHints(null);
        },
        prefersReducedMotion() ? 0 : hintsFadeMs
      );
    });
    return () => {
      stop();
      if (gone) clearTimeout(gone);
    };
  }, [api]);
  reactExports.useEffect(() => {
    if (!api) return;
    let gone;
    const stop = api.onPanels((message) => {
      if (gone) clearTimeout(gone);
      gone = void 0;
      setPosition(message.position);
      if (message.panels.length > 0) {
        setScriptPanels({ message, visible: true });
        return;
      }
      setScriptPanels((now) => now ? { ...now, visible: false } : now);
      gone = setTimeout(
        () => {
          gone = void 0;
          setScriptPanels(null);
        },
        prefersReducedMotion() ? 0 : hintsFadeMs
      );
    });
    return () => {
      stop();
      if (gone) clearTimeout(gone);
    };
  }, [api]);
  const style = {
    "--overlay-opacity": String(opacity / 100)
  };
  const arranged = hints ? arrangeHints(hints.message.entries) : void 0;
  const rows = arranged ? hintsLayout(arranged.shown.length).rows : 0;
  const layout = scriptPanels ? scriptPanelLines(scriptPanels.message.panels) : void 0;
  return /* @__PURE__ */ jsxRuntimeExports.jsxs("div", { className: "overlay-page", "data-position": position2, children: [
    /* @__PURE__ */ jsxRuntimeExports.jsx(
      "div",
      {
        className: "overlay-root",
        "data-testid": "overlay-root",
        "data-visible": toast ? "true" : "false",
        style,
        children: /* @__PURE__ */ jsxRuntimeExports.jsx(
          "div",
          {
            className: "overlay-toast",
            "data-testid": "overlay-toast",
            "data-phase": toast?.phase ?? "idle",
            role: "status",
            children: toast?.text
          }
        )
      }
    ),
    /* @__PURE__ */ jsxRuntimeExports.jsx(
      "div",
      {
        className: "overlay-hints",
        "data-testid": "overlay-hints",
        "data-visible": hints?.visible ? "true" : "false",
        "aria-hidden": hints?.visible ? void 0 : true,
        style,
        children: hints && arranged ? /* @__PURE__ */ jsxRuntimeExports.jsxs(jsxRuntimeExports.Fragment, { children: [
          /* @__PURE__ */ jsxRuntimeExports.jsx(
            "ul",
            {
              className: "overlay-hints-list",
              style: { "--hint-rows": rows },
              children: arranged.shown.map((entry) => /* @__PURE__ */ jsxRuntimeExports.jsxs("li", { className: "overlay-hint", children: [
                /* @__PURE__ */ jsxRuntimeExports.jsx("span", { className: "overlay-hint-control", children: hintControlName(
                  entry.control,
                  hints.message.pad,
                  hints.message.language
                ) }),
                /* @__PURE__ */ jsxRuntimeExports.jsx("span", { className: "overlay-hint-label", children: entry.label })
              ] }, entry.control))
            }
          ),
          arranged.more ? /* @__PURE__ */ jsxRuntimeExports.jsx("div", { className: "overlay-hints-more", children: "…" }) : null
        ] }) : null
      }
    ),
    /* @__PURE__ */ jsxRuntimeExports.jsx(
      "div",
      {
        className: "overlay-hints overlay-panels",
        "data-testid": "overlay-panels",
        "data-visible": scriptPanels?.visible && !hints ? "true" : "false",
        "aria-hidden": scriptPanels?.visible && !hints ? void 0 : true,
        style,
        children: layout ? /* @__PURE__ */ jsxRuntimeExports.jsxs(jsxRuntimeExports.Fragment, { children: [
          /* @__PURE__ */ jsxRuntimeExports.jsx("ul", { className: "overlay-panels-list", children: layout.lines.map((line, index) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: Rows may repeat; a message replaces them all.
            /* @__PURE__ */ jsxRuntimeExports.jsx("li", { className: `overlay-panel-${line.kind}`, children: line.kind === "title" ? line.text : /* @__PURE__ */ jsxRuntimeExports.jsxs(jsxRuntimeExports.Fragment, { children: [
              /* @__PURE__ */ jsxRuntimeExports.jsx("span", { className: "overlay-panel-left", children: line.left }),
              /* @__PURE__ */ jsxRuntimeExports.jsx("span", { className: "overlay-panel-right", children: line.right })
            ] }) }, index)
          )) }),
          layout.more ? /* @__PURE__ */ jsxRuntimeExports.jsx("div", { className: "overlay-hints-more", children: "…" }) : null
        ] }) : null
      }
    )
  ] });
}
const root = document.getElementById("root");
if (!root) throw new Error("Missing overlay root");
clientExports.createRoot(root).render(
  /* @__PURE__ */ jsxRuntimeExports.jsx(reactExports.StrictMode, { children: /* @__PURE__ */ jsxRuntimeExports.jsx(Overlay, {}) })
);
