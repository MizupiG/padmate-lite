// @vitest-environment jsdom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fakeCapture } from "../testing/capture-fixture";
import { editorAPIFixture } from "../testing/editor-api-fixture";
import { WheelShortcutField } from "./WheelWorkspace";

afterEach(() => {
  cleanup();
  window.dispatchEvent(new Event("blur"));
});

function field(value: string) {
  const api = editorAPIFixture();
  const capture = fakeCapture(api);
  const onCommit = vi.fn<(chord: string) => void>();
  render(
    <WheelShortcutField
      id="wheel-test"
      value={value}
      disabled={false}
      language="zh-CN"
      onCommit={onCommit}
    />,
  );
  return { api, capture, onCommit };
}

const shown = () =>
  (document.querySelector(".wheel-shortcut-input") as HTMLInputElement).value;

function clickAction(name: string) {
  const button = screen.getByRole("button", { name });
  fireEvent.mouseDown(button);
  fireEvent.click(button);
}

async function start(value = "") {
  const result = field(value);
  fireEvent.click(screen.getByRole("button", { name: "按顺序录制多个快捷键" }));
  await waitFor(() => expect(result.api.captureStart).toHaveBeenCalledTimes(1));
  return result;
}

describe("wheel shortcut sequence recording", () => {
  it("records Enter as a step and saves the ordered keys on Finish", async () => {
    const { api, capture, onCommit } = await start();
    await capture.emit({ active: true, chord: "6" });
    expect(shown()).toBe("6");
    await capture.emit({ active: true, chord: "Enter" });
    expect(shown()).toBe("6, Enter");
    expect(onCommit).not.toHaveBeenCalled();
    expect(api.captureStop).not.toHaveBeenCalled();

    clickAction("完成");
    expect(onCommit).toHaveBeenCalledExactlyOnceWith("6, Enter");
    await waitFor(() =>
      expect(api.captureStop).toHaveBeenCalledExactlyOnceWith(1),
    );
  });

  it("appends more keys to an existing sequence", async () => {
    const { capture, onCommit } = await start("6, Enter");
    expect(shown()).toBe("6, Enter");
    await capture.emit({ active: true, chord: "Space" });
    expect(shown()).toBe("6, Enter, Space");
    clickAction("完成");
    expect(onCommit).toHaveBeenCalledExactlyOnceWith("6, Enter, Space");
  });

  it("undoes and clears steps without leaving the recording", async () => {
    const { api, capture, onCommit } = await start("6, Enter");
    clickAction("撤销");
    expect(shown()).toBe("6");
    clickAction("清空");
    expect(shown()).toBe("");
    expect(api.captureStop).not.toHaveBeenCalled();
    await capture.emit({ active: true, chord: "Space" });
    expect(shown()).toBe("Space");
    clickAction("完成");
    expect(onCommit).toHaveBeenCalledExactlyOnceWith("Space");
  });

  it("finishing an emptied draft clears the direction", async () => {
    const { onCommit } = await start("6, Enter");
    clickAction("清空");
    clickAction("完成");
    expect(onCommit).toHaveBeenCalledExactlyOnceWith("");
  });

  it("discards the draft on Cancel and leaves the old shortcut alone", async () => {
    const { api, capture, onCommit } = await start("6, Enter");
    await capture.emit({ active: true, chord: "Space" });
    clickAction("取消");
    expect(onCommit).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "完成" })).toBeNull();
    await waitFor(() =>
      expect(api.captureStop).toHaveBeenCalledExactlyOnceWith(1),
    );
  });

  it("discards the draft when Esc is held for the cancel delay", async () => {
    const { api, capture, onCommit } = await start("6, Enter");
    await capture.emit({ active: true, chord: "Esc" });
    expect(shown()).toBe("6, Enter, Esc");
    await capture.emit({ active: false, reason: "escapeHeld" });
    expect(onCommit).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "完成" })).toBeNull();
    expect(shown()).toBe("6, Enter");
    await waitFor(() =>
      expect(api.captureStop).toHaveBeenCalledExactlyOnceWith(1),
    );
  });

  it("cancels a single recording when Esc is held for the cancel delay", async () => {
    const { api, capture, onCommit } = field("6, Enter");
    fireEvent.click(screen.getByRole("textbox"));
    await waitFor(() => expect(api.captureStart).toHaveBeenCalledTimes(1));
    await capture.emit({ active: true, chord: "Esc" });
    expect(shown()).toBe("Esc");
    await capture.emit({ active: false, reason: "escapeHeld" });
    expect(onCommit).not.toHaveBeenCalled();
    expect(shown()).toBe("6, Enter");
  });
});
