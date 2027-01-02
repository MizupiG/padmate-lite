/* padmate-lite bridge shim.
 * The original padmate renderer talks to the daemon through the small
 * `window.padmate` preload API. This shim supplies that surface in the
 * WebView2 page: a JSON RPC over wry's window.ipc.postMessage for the calls
 * the mapper implements, local implementations for the keyboard/mouse
 * shortcut capture, and quiet defaults for the parts this small program
 * does not have (scripts, Joy-Con 2, overlay, updater).
 */
(() => {
  if (window.__padmateShimInstalled) return;
  window.__padmateShimInstalled = true;

  const listeners = {
    connection: new Set(),
    event: new Set(),
    capture: new Set(),
    update: new Set(),
    closing: new Set(),
  };
  const pending = new Map();
  let seq = 0;

  function post(obj) {
    const text = JSON.stringify(obj);
    const send = () => {
      if (window.ipc && typeof window.ipc.postMessage === "function") {
        window.ipc.postMessage(text);
        return true;
      }
      return false;
    };
    if (!send()) setTimeout(send, 20);
  }

  function call(method, args) {
    return new Promise((resolve, reject) => {
      const id = ++seq;
      pending.set(id, { resolve, reject });
      post({ id, method, args: Array.from(args || []) });
    });
  }

  function emit(name, payload) {
    for (const cb of Array.from(listeners[name] || [])) {
      try {
        cb(payload);
      } catch (e) {
        console.error("[padmate shim] listener error", e);
      }
    }
  }

  function subscribe(name, cb) {
    if (typeof cb !== "function") return () => {};
    listeners[name].add(cb);
    return () => listeners[name].delete(cb);
  }

  // Responses and events arrive from the Rust host in batches.
  window.__padmateShimPush = (batch) => {
    if (!Array.isArray(batch)) return;
    for (const msg of batch) {
      if (!msg) continue;
      if (msg.id !== undefined) {
        const p = pending.get(msg.id);
        if (!p) continue;
        pending.delete(msg.id);
        if (msg.ok) {
          p.resolve(msg.result === undefined ? null : msg.result);
        } else {
          const info = msg.error || {};
          const err = new Error(
            typeof info.message === "string"
              ? info.message
              : "padmate 请求失败",
          );
          if (typeof info.code === "number") err.code = info.code;
          if (info.data !== undefined) err.data = info.data;
          p.reject(err);
        }
      } else if (msg.event === "event") {
        emit("event", { topic: msg.topic, data: msg.data });
        if (msg.topic === "update") emit("update", msg.data);
      } else if (msg.event === "connection") {
        emit("connection", msg.connection);
      }
    }
  };

  // ---- keyboard / mouse shortcut capture ---------------------------------
  const MOD_CATS = {
    ControlLeft: ["Ctrl", "LCtrl"],
    ControlRight: ["Ctrl", "RCtrl"],
    ShiftLeft: ["Shift", "LShift"],
    ShiftRight: ["Shift", "RShift"],
    AltLeft: ["Alt", "LAlt"],
    AltRight: ["Alt", "RAlt"],
    MetaLeft: ["Win", "LWin"],
    MetaRight: ["Win", "RWin"],
  };
  const MOD_ORDER = ["Ctrl", "Shift", "Alt", "Win"];
  const PLAIN_CODES = {
    Space: "Space",
    Enter: "Enter",
    NumpadEnter: "Enter",
    Tab: "Tab",
    Escape: "Esc",
    Backspace: "Backspace",
    Delete: "Delete",
    Insert: "Insert",
    Home: "Home",
    End: "End",
    PageUp: "PageUp",
    PageDown: "PageDown",
    ArrowUp: "Up",
    ArrowDown: "Down",
    ArrowLeft: "Left",
    ArrowRight: "Right",
    CapsLock: "CapsLock",
    NumLock: "NumLock",
    ScrollLock: "ScrollLock",
    PrintScreen: "PrintScreen",
    Pause: "Pause",
    ContextMenu: "Menu",
    Minus: "-",
    Equal: "=",
    BracketLeft: "[",
    BracketRight: "]",
    Backslash: "\\",
    Semicolon: ";",
    Quote: "'",
    Backquote: "`",
    Comma: ",",
    Period: ".",
    Slash: "/",
    NumpadMultiply: "NumMultiply",
    NumpadAdd: "NumAdd",
    NumpadSubtract: "NumSubtract",
    NumpadDecimal: "NumDecimal",
    NumpadDivide: "NumDivide",
  };

  function codeToken(code) {
    if (typeof code !== "string") return null;
    if (/^Key[A-Z]$/.test(code)) return code.slice(3);
    if (/^Digit[0-9]$/.test(code)) return code.slice(5);
    if (/^Numpad[0-9]$/.test(code)) return "Num" + code.slice(6);
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
    return PLAIN_CODES[code] || null;
  }

  // Some inputs (remote desktop, virtual keyboards, automation) deliver key
  // events with an empty `code`. Fall back to the virtual key code and `key`
  // so Ctrl+Z and friends still record there.
  const KEYCODE_TOKENS = {
    8: "Backspace",
    9: "Tab",
    13: "Enter",
    19: "Pause",
    20: "CapsLock",
    27: "Esc",
    32: "Space",
    33: "PageUp",
    34: "PageDown",
    35: "End",
    36: "Home",
    37: "Left",
    38: "Up",
    39: "Right",
    40: "Down",
    44: "PrintScreen",
    45: "Insert",
    46: "Delete",
    93: "Menu",
    106: "NumMultiply",
    107: "NumAdd",
    109: "NumSubtract",
    110: "NumDecimal",
    111: "NumDivide",
    144: "NumLock",
    145: "ScrollLock",
    186: ";",
    187: "=",
    188: ",",
    189: "-",
    190: ".",
    191: "/",
    192: "`",
    219: "[",
    220: "\\",
    221: "]",
    222: "'",
  };
  const KEY_TOKENS = {
    " ": "Space",
    Spacebar: "Space",
    Escape: "Esc",
    ArrowUp: "Up",
    ArrowDown: "Down",
    ArrowLeft: "Left",
    ArrowRight: "Right",
    Control: "Ctrl",
    Meta: "Win",
    OS: "Win",
    ContextMenu: "Menu",
  };

  function modifierCategory(event) {
    if (typeof event.code === "string" && MOD_CATS[event.code]) {
      return MOD_CATS[event.code];
    }
    const key = typeof event.key === "string" ? event.key : "";
    const right =
      event.location === 2 ||
      event.keyCode === 161 ||
      event.keyCode === 163 ||
      event.keyCode === 165 ||
      event.keyCode === 92;
    if (key === "Control" || key === "Ctrl" || event.keyCode === 17) {
      return ["Ctrl", right ? "RCtrl" : "LCtrl"];
    }
    if (key === "Shift" || event.keyCode === 16) {
      return ["Shift", right ? "RShift" : "LShift"];
    }
    if (key === "Alt" || event.keyCode === 18) {
      return ["Alt", right ? "RAlt" : "LAlt"];
    }
    if (
      key === "Meta" ||
      key === "OS" ||
      key === "Win" ||
      event.keyCode === 91 ||
      event.keyCode === 92
    ) {
      return ["Win", right ? "RWin" : "LWin"];
    }
    return null;
  }

  function keyToken(event) {
    const fromCode = codeToken(event.code);
    if (fromCode) return fromCode;
    const vk = event.keyCode || event.which || 0;
    if (vk >= 65 && vk <= 90) return String.fromCharCode(vk);
    if (vk >= 48 && vk <= 57) return String.fromCharCode(vk);
    if (vk >= 96 && vk <= 105) return "Num" + (vk - 96);
    if (vk >= 112 && vk <= 135) return "F" + (vk - 111);
    if (KEYCODE_TOKENS[vk]) return KEYCODE_TOKENS[vk];
    const key = typeof event.key === "string" ? event.key : "";
    if (/^[a-zA-Z]$/.test(key)) return key.toUpperCase();
    if (/^[0-9]$/.test(key)) return key;
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(key)) return key;
    return KEY_TOKENS[key] || null;
  }

  const heldMods = new Map();
  let nextCaptureId = 1;
  let activeSession = null;
  let captureChain = Promise.resolve();
  // A completed recording keeps the keyboard away from the page until the
  // user clicks or tabs away. This is the WebView equivalent of XP-Pen's
  // dedicated hotkey dialog: after Ctrl+Z has been recorded, pressing it again
  // must not undo the page, and Space must not press the control that still
  // has focus (which was what started the capture).
  let captureRecorded = false;
  let keyboardGuard = false;
  let lastPointerDown = -Infinity;
  let escHoldTimer = null;

  function clearEscHold() {
    if (escHoldTimer === null) return;
    clearTimeout(escHoldTimer);
    escHoldTimer = null;
  }

  function currentMods() {
    return MOD_ORDER.map((cat) => heldMods.get(cat)).filter(Boolean);
  }
  function sendChord(chord) {
    if (activeSession === null) return;
    const session = activeSession;
    captureRecorded = true;
    // Let the current keydown finish dispatching first. Capture consumers are
    // React listeners; ending the recorder synchronously in the window
    // capture phase would re-enable global shortcuts (Ctrl+Z undo) before
    // the same key event reaches the page.
    setTimeout(() => {
      emit("capture", { session, active: true, chord, physicalChord: chord });
    }, 0);
  }

  window.addEventListener(
    "keydown",
    (e) => {
      if (activeSession === null) {
        if (!keyboardGuard) return;
        // Tab is the one way out without a mouse: move to another control.
        if (e.key === "Tab") {
          keyboardGuard = false;
          return;
        }
        e.preventDefault();
        e.stopImmediatePropagation();
        return;
      }
      // The key belongs to the recorder. Stop before React, the app's global
      // undo shortcut and the focused control's Space/Enter activation see it.
      e.preventDefault();
      e.stopImmediatePropagation();
      // Esc is a capturable key, but holding it alone for a second cancels
      // the recording instead of saving it. The page cannot time this hold
      // itself: this listener is the only part that sees the key-down.
      if (e.key === "Escape" && !e.repeat && !e.isComposing) {
        const alone = !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey;
        if (alone && currentMods().length === 0) {
          clearEscHold();
          const session = activeSession;
          escHoldTimer = setTimeout(() => {
            escHoldTimer = null;
            if (activeSession !== session) return;
            activeSession = null;
            heldMods.clear();
            captureRecorded = false;
            keyboardGuard = false;
            emit("capture", { session, active: false, reason: "escapeHeld" });
          }, 1000);
        } else {
          clearEscHold();
        }
      } else if (!e.repeat) {
        clearEscHold();
      }
      const cat = modifierCategory(e);
      if (cat) {
        if (e.repeat) return;
        heldMods.set(cat[0], cat[1]);
        sendChord(currentMods().join("+"));
        return;
      }
      const token = keyToken(e);
      if (!token || e.repeat) return;
      const mods = currentMods();
      sendChord(mods.length ? mods.concat([token]).join("+") : token);
    },
    true,
  );
  window.addEventListener(
    "keyup",
    (e) => {
      if (activeSession === null) {
        if (!keyboardGuard) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        return;
      }
      // Capture consumers finish modifier-only chords and Esc from keyup, so
      // this event still reaches their window listeners. Its browser default
      // (Space/Enter pressing the focused button) is prevented.
      e.preventDefault();
      if (e.key === "Escape") clearEscHold();
      const cat = modifierCategory(e);
      if (cat) heldMods.delete(cat[0]);
    },
    true,
  );
  window.addEventListener(
    "pointerdown",
    () => {
      lastPointerDown = performance.now();
      if (activeSession === null) keyboardGuard = false;
    },
    true,
  );
  window.addEventListener("blur", () => {
    if (activeSession !== null) {
      const session = activeSession;
      activeSession = null;
      heldMods.clear();
      emit("capture", { session, active: false, reason: "windowLostFocus" });
    }
    clearEscHold();
    keyboardGuard = false;
  });

  function captureStart() {
    // Serialise starts so two overlapping clicks cannot both grab the field.
    const run = () => {
      if (activeSession !== null) return activeSession;
      activeSession = nextCaptureId++;
      clearEscHold();
      heldMods.clear();
      captureRecorded = false;
      keyboardGuard = false;
      return activeSession;
    };
    captureChain = captureChain.then(run, run);
    return captureChain;
  }
  function captureStop(id) {
    if (
      activeSession !== null &&
      (id === undefined || id === null || id === activeSession)
    ) {
      activeSession = null;
      clearEscHold();
      heldMods.clear();
      // If a click is what ended the capture (the field blurred), that click
      // is already the user's way out: do not keep the keyboard locked after
      // it. A chord that ended the capture by itself keeps the guard on.
      if (captureRecorded && performance.now() - lastPointerDown > 250) {
        keyboardGuard = true;
      }
      captureRecorded = false;
    }
    if (activeSession === null) clearEscHold();
    return Promise.resolve(null);
  }

  // ---- defaults for daemon features the small mapper does not provide -----
  const UPDATE_IDLE = {
    supported: true,
    phase: "idle",
    autoCheck: true,
    version: "",
    percent: 0,
    dialog: "none",
    errorCode: "",
  };
  const PADS_EMPTY = {
    revision: "",
    legacy: { any: false, functionKey: false, feedback: false, panic: false },
    pads: [],
  };
  const JOYCON_STUB = {
    available: false,
    supported: false,
    connected: false,
    paired: false,
    devices: [],
  };
  const emptyScriptStatus = () => [];
  const emptyMacroList = () => ({ macros: [], missing: [], legacy: [] });
  const nullAsync = () => Promise.resolve(null);
  const emptyShim = {
    getConnection: () => call("getConnection", []),
    onConnection: (cb) => subscribe("connection", cb),
    reconnect: () => call("getConnection", []),
    onEvent: (cb) => subscribe("event", cb),
    getStatus: () => call("getStatus", []),
    pause: () => call("pause", []),
    resume: () => call("resume", []),
    releaseAll: () => call("releaseAll", []),
    quit: () => call("quit", []),
    onClosing: (cb) => subscribe("closing", cb),
    readyToClose: () => Promise.resolve(null),

    getConfig: () => call("getConfig", []),
    putConfig: (text, revision) => call("putConfig", [text, revision]),
    listProfiles: () => call("listProfiles", []),
    getProfile: (id) => call("getProfile", [id]),
    putProfile: (id, text, revision) =>
      call("putProfile", [id, text, revision]),
    deleteProfile: (id, revision) => call("deleteProfile", [id, revision]),
    activateProfile: (id) => call("activateProfile", [id]),
    copyProfile: (from, to) => call("copyProfile", [from, to]),
    validateProfile: (text) => call("validateProfile", [text]),
    resolveProfile: (id) => call("resolveProfile", [id]),
    exportProfile: () => Promise.resolve({ canceled: true }),
    importProfile: (options) => call("importProfile", [options ?? null]),
    getLanguage: () => call("getLanguage", []),
    setLanguage: (language) => call("setLanguage", [language]),
    getRadial: () => call("getRadial", []),
    putRadial: (config) => call("putRadial", [config]),

    // Shortcut capture is handled in this page, not by the daemon.
    captureStart: () => captureStart(),
    captureStop: (id) => captureStop(id),
    onCapture: (cb) => subscribe("capture", cb),

    // Scripts are not executed by the lite build.
    getScriptStatus: () => Promise.resolve(emptyScriptStatus()),
    getScriptRegistrations: () => Promise.resolve([]),
    getScriptDescription: nullAsync,
    listMacros: () => Promise.resolve(emptyMacroList()),
    listScripts: () => Promise.resolve([]),
    createMacro: () => Promise.resolve({ canceled: true }),
    importMacro: () => Promise.resolve({ canceled: true }),
    renameMacro: nullAsync,
    deleteMacro: nullAsync,
    detachScript: nullAsync,
    detachAllScripts: nullAsync,
    editScript: () => Promise.resolve({ canceled: true }),
    editMacro: () => Promise.resolve({ canceled: true }),
    readScriptLogs: () => Promise.resolve({ entries: [], oldest: 0, next: 0 }),
    exportScript: () => Promise.resolve({ canceled: true }),

    // Programs page.
    getRecentApps: () => call("getRecentApps", []),
    listInstalledApps: () => call("listInstalledApps", []),
    getAppIcon: (path) => call("getAppIcon", [path]),
    browseApp: () => call("browseApp", []),
    resolveAppPath: (exe) => call("resolveAppPath", [exe]),
    explainProfile: nullAsync,
    minimizeWindow: () => Promise.resolve(null),
    openStartFolder: () => Promise.resolve(null),
    showConfigBackup: () => Promise.resolve(null),
    markConfigRepairSeen: () => Promise.resolve(null),
    exportCheatSheet: () => Promise.resolve({ canceled: true }),

    // Controller / pads pages: no SDL, no feedback LEDs, one XInput pad.
    listPads: () => Promise.resolve(PADS_EMPTY),
    setPad: () => Promise.resolve(PADS_EMPTY),
    migratePads: () => Promise.resolve(PADS_EMPTY),
    getDevices: () => Promise.resolve([]),
    identifyDevice: () =>
      Promise.resolve({ rumble: false, led: false, player: false }),
    rawWatchStart: () => Promise.resolve({ device: -1, watching: false }),
    rawWatchStop: () => Promise.resolve(null),
    setMapping: () => Promise.resolve([]),
    resetMapping: () => Promise.resolve([]),
    getJoyCon2Status: () => Promise.resolve(JOYCON_STUB),
    watchJoyCon2: () => Promise.resolve(JOYCON_STUB),
    pairJoyCon2: () => Promise.resolve(JOYCON_STUB),
    cancelJoyCon2Pairing: () => Promise.resolve(JOYCON_STUB),
    forgetJoyCon2: () => Promise.resolve(JOYCON_STUB),
    getJoyCon2Settings: () => Promise.resolve(null),
    setJoyCon2Settings: () => Promise.resolve(null),

    // Startup is provided by the lite host through the HKCU Run key.
    getStartup: () => call("getStartup", []),
    setStartup: (enabled) => call("setStartup", [enabled]),
    // Prompt-only updater: the host checks GitHub and opens the release page;
    // nothing is downloaded, installed, or restarted by padmate lite itself.
    getUpdateState: () => call("getUpdateState", []),
    checkForUpdate: () => call("checkForUpdate", []),
    downloadUpdate: () => call("getUpdateState", []),
    installUpdate: () => Promise.resolve({ dryRun: false }),
    skipUpdate: () => call("dismissUpdate", ["skip"]),
    dismissUpdate: (choice) => call("dismissUpdate", [choice]),
    setAutoUpdate: (enabled) => call("setAutoUpdate", [enabled]),
    openManualDownload: () =>
      call("openManualDownload", []).then(() => undefined),
    onUpdateState: (cb) => subscribe("update", cb),
    getLatency: nullAsync,
    setSendToPadmate: () =>
      Promise.resolve({ sendToOwnWindow: false, localDryRun: false }),
  };

  window.padmate = new Proxy(emptyShim, {
    get(target, prop) {
      if (prop in target) return target[prop];
      if (typeof prop === "string") {
        return function unsupported() {
          console.warn("[padmate shim] unimplemented API call:", prop);
          return Promise.resolve(null);
        };
      }
      return undefined;
    },
  });
})();
