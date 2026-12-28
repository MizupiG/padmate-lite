import type { PadInput } from "../state/store";
import {
  type Callout,
  calloutBox,
  calloutEdge,
  controllerCallouts,
  type ModelInfo,
} from "./controller-callouts";
import { leaderPath, type Point, type Rect } from "./controller-layout";
import { controlStrength } from "./controller-model";

/**
 * The controller stage as a picture instead of a WebGL scene. Loading the
 * original three.js scene and its GLB shells costs a large WebGL chunk and
 * hundreds of megabytes in WebView2; the picture keeps the labels, the
 * clickable chips, the leader lines and the live highlights, but draws the
 * controller from one captured image.
 */

/** Pixel size of the clean controller picture (captured with no label layer). */
const pictureWidth = 1216;
const pictureHeight = 750;

/** Where each chip's leader lands on the picture, in picture pixels. */
const anchors: Record<string, readonly [number, number]> = {
  lefttrigger: [443.2, 189.6],
  leftshoulder: [429.7, 185.6],
  back: [557.2, 265.4],
  start: [657.6, 265.4],
  righttrigger: [772.8, 189.6],
  rightshoulder: [786.2, 185.6],
  leftstick: [432.9, 237.2],
  "dpad.up": [518.5, 327.9],
  "dpad.left": [490.8, 354.9],
  "dpad.right": [545.2, 354.8],
  "dpad.down": [517.4, 382.2],
  north: [786.8, 213.5],
  east: [837.7, 257.8],
  west: [740.8, 251.7],
  south: [792.2, 295.5],
  rightstick: [698.6, 339.6],
};

const pictureUrl = new URL("./assets/xbox-controller.png", import.meta.url)
  .href;

export interface PictureSceneState {
  input?: PadInput;
  selected?: string;
  unbound?: readonly string[];
}

const round = (value: number) => Math.round(value);

function svgNode(tag: string, attributes: Record<string, string | number>) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(attributes))
    node.setAttribute(name, String(value));
  return node;
}

/**
 * The same mount interface as the WebGL scene (createControllerScene), so
 * Controller can keep its chips, arrangement and update calls unchanged.
 */
export function createControllerScene(
  host: HTMLElement,
  info: ModelInfo,
  onReady: (
    callouts: Callout[],
    frame?: { width: number; halfHeight: number },
  ) => void,
  onFailure: () => void,
  labels?: SVGSVGElement,
  initial: PictureSceneState = {},
) {
  const callouts = controllerCallouts(info);
  const image = document.createElement("img");
  image.className = "controller-picture";
  image.src = pictureUrl;
  image.alt = "";
  image.draggable = false;
  image.setAttribute("aria-hidden", "true");

  let input = initial.input;
  let selectedControl = initial.selected;
  let unboundControls = new Set(initial.unbound);
  let disposed = false;
  let announced = false;
  let pending: number | undefined;

  const layers = labels
    ? {
        back: svgNode("g", {}),
        gauges: svgNode("g", {}),
        front: svgNode("g", {}),
      }
    : undefined;
  if (labels && layers)
    labels.replaceChildren(layers.back, layers.gauges, layers.front);

  const draw = () => {
    pending = undefined;
    if (disposed) return;
    const box = host.getBoundingClientRect();
    const { width, height } = box;
    if (width <= 0 || height <= 0) return;
    // The picture is drawn with object-fit: contain, so its own rectangle is
    // centred in the stage and may be narrower or shorter than the stage.
    const scale = Math.min(width / pictureWidth, height / pictureHeight);
    const left = (width - pictureWidth * scale) / 2;
    const top = (height - pictureHeight * scale) / 2;
    const anchorOf = (control: string): Point | undefined => {
      const anchor = anchors[control];
      if (!anchor) return undefined;
      return {
        x: left + anchor[0] * scale,
        y: top + anchor[1] * scale,
      };
    };
    if (!labels || !layers) return;
    labels.setAttribute("viewBox", `0 0 ${width} ${height}`);
    const boxes = new Map<string, Rect>();
    for (const callout of callouts) {
      const chip = calloutBox(host, callout.control);
      const rect = chip?.getBoundingClientRect();
      if (rect && rect.width > 0 && rect.height > 0)
        boxes.set(callout.control, {
          left: rect.left - box.left,
          top: rect.top - box.top,
          width: rect.width,
          height: rect.height,
        });
    }
    const back: SVGElement[] = [];
    const front: SVGElement[] = [];
    for (const callout of callouts) {
      const anchor = anchorOf(callout.control);
      const rect = boxes.get(callout.control);
      if (!anchor || !rect) continue;
      const start = calloutEdge(callout, rect);
      const x = round(anchor.x);
      const y = round(anchor.y);
      const sx = round(start.x);
      const sy = round(start.y);
      const active = controlStrength(callout.control, input) > 0;
      const selected = selectedControl === callout.control;
      const g = svgNode("g", {
        "data-line": callout.control,
        "data-placement": callout.placement,
        "data-active": String(active),
        "data-selected": String(selected),
        "data-bound": String(!unboundControls.has(callout.control)),
      });
      let gap: Point | undefined;
      const route = callout.route;
      if (route && typeof route !== "string") {
        const [first, second] = route.gap.map(anchorOf);
        if (first && second)
          gap = {
            x: (first.x + second.x) / 2,
            y: (first.y + second.y) / 2,
          };
      }
      const avoid =
        route === "steep"
          ? [...boxes]
              .filter(([name]) => name !== callout.control)
              .map(([, r]) => r)
          : [];
      const path = leaderPath(callout, { x: sx, y: sy }, { x, y }, gap, avoid);
      const d = path
        .map(
          (p, index) =>
            `${index === 0 ? "M" : "L"} ${round(p.x)} ${round(p.y)}`,
        )
        .join(" ");
      g.append(
        svgNode("path", { class: "stage-line-halo", d }),
        svgNode("path", { class: "stage-line", d }),
        svgNode("circle", {
          class: "stage-line-end",
          cx: sx,
          cy: sy,
          r: 2.2,
        }),
        svgNode("circle", {
          class: "stage-line-glow",
          cx: x,
          cy: y,
          r: 12,
        }),
        svgNode("circle", {
          class: "stage-line-anchor",
          cx: x,
          cy: y,
          r: 4.2,
        }),
      );
      (active || selected ? front : back).push(g);
    }
    layers.back.replaceChildren(...back);
    layers.front.replaceChildren(...front);
    layers.gauges.replaceChildren();
    if (!announced) {
      announced = true;
      onReady(callouts);
    }
  };

  const schedule = () => {
    if (disposed || pending !== undefined) return;
    pending = window.requestAnimationFrame(() => {
      try {
        draw();
      } catch {
        dispose();
        onFailure();
      }
    });
  };

  const resize =
    typeof ResizeObserver === "undefined"
      ? undefined
      : new ResizeObserver(() => schedule());
  const labelObserver =
    typeof MutationObserver === "undefined"
      ? undefined
      : new MutationObserver(() => schedule());
  const labelLayer = host.querySelector(".controller-labels");

  const dispose = () => {
    if (disposed) return;
    disposed = true;
    if (pending !== undefined) window.cancelAnimationFrame(pending);
    resize?.disconnect();
    labelObserver?.disconnect();
    window.removeEventListener("resize", schedule);
    labels?.replaceChildren();
    image.remove();
  };

  host.prepend(image);
  resize?.observe(host);
  if (labelLayer) {
    labelObserver?.observe(labelLayer, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
    });
  }
  window.addEventListener("resize", schedule);
  if (typeof document !== "undefined" && document.fonts)
    void document.fonts.ready.then(schedule);
  draw();

  return {
    update(
      next?: PadInput,
      selected?: string,
      unbound: readonly string[] = [],
    ) {
      if (disposed) return;
      input = next;
      selectedControl = selected;
      unboundControls = new Set(unbound);
      schedule();
    },
    dispose,
  };
}
