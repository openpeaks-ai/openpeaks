"use strict";

const PROVIDERS = ["anthropic", "openai-codex"];
const PROVIDER_INFO = {
  anthropic: { signInLabel: "Claude", rowId: "anthropic" },
  "openai-codex": { signInLabel: "ChatGPT", rowId: "codex" }
};

// Mirrors UPLOAD_WATERMARK in crates/openpeaks-core/src/trainingpeaks/mod.rs,
// which adds it to every upload.
const UPLOAD_WATERMARK = "Suggested by OpenPeaks";
const UPLOAD_WATERMARK_NOTICE = `The athlete's notes will end with “${UPLOAD_WATERMARK}”.`;

const SPORT_OPTIONS = [
  [null, "Unspecified"],
  ["bike", "Bike"],
  ["run", "Run"],
  ["swim", "Swim"],
  ["mtb", "MTB"],
  ["rowing", "Rowing"],
  ["walk", "Walk"],
  ["x_train", "Cross training"],
  ["xc_ski", "XC ski"],
  ["other", "Other"]
];

const INTENSITY_METRIC_OPTIONS = [
  [null, "Unspecified"],
  ["percentOfFtp", "% FTP"],
  ["percentOfMaxHr", "% Max HR"],
  ["percentOfThresholdHr", "% Threshold HR"],
  ["percentOfThresholdPace", "% Threshold pace"],
  ["rpe", "RPE"],
  ["watt", "Watts (absolute)"]
];

const INTENSITY_CLASS_OPTIONS = [
  ["warmUp", "Warm-up"],
  ["active", "Active"],
  ["rest", "Rest"],
  ["coolDown", "Cool-down"],
  ["other", "Other"]
];

const ECO_ZONE_OPTIONS = [
  [null, "Unspecified"],
  ["a0", "A0 (<AeT)"],
  ["a1", "A1 (AeT)"],
  ["a2", "A2 (between thresholds)"],
  ["ant", "ANT (AnT)"],
  ["above_ant", "Above ANT (>AnT to MAP)"],
  ["map", "MAP"],
  ["lac_cap", "LAC CAP"],
  ["lac_pow", "LAC POW"]
];

const RECOVERY_KIND_OPTIONS = [
  [null, "Unspecified"],
  ["active", "Active"],
  ["passive", "Passive"]
];

const PRIMARY_LENGTH_OPTIONS = [
  ["duration", "Duration (seconds)"],
  ["distance", "Distance (meters)"]
];

const SIDEBAR_STORAGE_KEY = "openpeaks.sidebarCollapsed";
const PANE_WIDTH_STORAGE_KEY = "openpeaks.pane.width";
const EXPORT_FORMAT_STORAGE_KEY = "openpeaks.export.format";
const PANE_MIN_WIDTH = 440;
const PANE_MAX_WIDTH = 560;
const PANE_DEFAULT_WIDTH = 480;

const timeFormatCache = new Map();

function cachedTimeFormat(key, options) {
  if (timeFormatCache.has(key)) return timeFormatCache.get(key);
  let formatter = null;
  try {
    formatter = new Intl.DateTimeFormat(undefined, options);
  } catch (error) {
    formatter = null;
  }
  timeFormatCache.set(key, formatter);
  return formatter;
}

function toTimeDate(value) {
  if (value instanceof Date) return value;
  if (typeof value === "number") return new Date(value);
  if (typeof value === "string" && value) return new Date(value);
  return null;
}

function timeFormatterUnavailable(date, options) {
  try {
    return date.toLocaleTimeString(undefined, options);
  } catch (error) {
    return date.toLocaleString();
  }
}

function wallClockDate(hour, minute) {
  const h = Number(hour);
  const m = Number(minute);
  if (!Number.isFinite(h) || !Number.isFinite(m)) return null;
  if (h < 0 || h > 23 || m < 0 || m > 59) return null;
  const date = new Date(2000, 0, 1, Math.trunc(h), Math.trunc(m));
  return Number.isNaN(date.getTime()) ? null : date;
}

window.OpenPeaksTime = {
  formatTime(value) {
    const date = toTimeDate(value);
    if (!date || Number.isNaN(date.getTime())) {
      return typeof value === "string" && value ? value : "—";
    }
    const options = { hour: "numeric", minute: "2-digit" };
    const formatter = cachedTimeFormat("time", options);
    return formatter ? formatter.format(date) : timeFormatterUnavailable(date, options);
  },
  formatClock(hour, minute) {
    const date = wallClockDate(hour, minute);
    if (!date) return "—";
    const options = { hour: "numeric", minute: "2-digit" };
    const formatter = cachedTimeFormat("time", options);
    return formatter ? formatter.format(date) : timeFormatterUnavailable(date, options);
  },
  formatDateTime(value) {
    if (value === null || value === undefined || value === "") return "—";
    const date = toTimeDate(value);
    if (!date || Number.isNaN(date.getTime())) return String(value);
    const options = {
      month: "short",
      day: "numeric",
      year: "numeric",
      hour: "numeric",
      minute: "2-digit"
    };
    const formatter = cachedTimeFormat("datetime", options);
    if (formatter) return formatter.format(date);
    try {
      return date.toLocaleString(undefined, options);
    } catch (error) {
      return date.toLocaleString();
    }
  }
};

const state = {
  activeTab: "chat",
  sidebarCollapsed: false,
  tp: { loaded: false, signedIn: false, athletes: [], busy: false, failed: false },
  tpError: null,
  models: {
    loaded: false,
    checkFailed: false,
    statuses: [],
    options: [],
    optionsSeq: 0,
    pending: null,
    cancelling: false,
    selected: null,
    error: null,
    refreshing: {},
    refreshErrors: {},
    saving: {},
    toggleErrors: {},
    autoRefreshed: {},
    reloadPending: false,
    reloadRunning: false
  },
  athlete: {
    id: null,
    date: "",
    today: "",
    startTime: "",
    timeZone: "",
    zones: [],
    ftpWatts: null,
    pickedDates: {},
    loadingContext: false,
    contextLoaded: false
  },
  calendar: {
    weekStart: "",
    requestedKey: null,
    seq: 0,
    sessions: null,
    summary: null,
    loading: false,
    ecoDone: 0,
    ecoTargets: [],
    error: "",
    rendered: []
  },
  // Completed ECO looked up from the builder's day dialog, by "athlete|workout".
  ecoCache: new Map(),
  dayDialog: null,
  dayContext: {
    requestedKey: null,
    seq: 0,
    timer: null,
    days: [],
    sessions: null,
    loading: false,
    error: "",
    rendered: []
  },
  athleteError: null,
  prompt: "",
  build: { running: false, error: null },
  draft: null,
  // Whose zones the draft was built with; the upload target can differ.
  draftAthleteId: null,
  // Set when the current draft came from a chat workout proposal.
  draftApprovalId: null,
  // Bumped whenever the draft is replaced or cleared; async completions compare it.
  draftEpoch: 0,
  analysis: null,
  analysisFresh: false,
  analysisError: null,
  analyzeSeq: 0,
  analyzeTimer: null,
  confirmOpen: false,
  confirmMeta: null,
  upload: {
    running: false,
    receipt: null,
    receiptMeta: null,
    error: null,
    failureMeta: null
  },
  speech: {
    loaded: false,
    modelName: "TinyASR (English, Spanish, Italian, Portuguese)",
    downloaded: false,
    downloading: false,
    downloadPending: false,
    downloadedBytes: 0,
    totalBytes: 0,
    recording: false,
    transcribing: false,
    busy: false,
    cancelBusy: false,
    error: "",
    statusText: "",
    pollTimer: null,
    pollBusy: false
  },
  telemetry: {
    available: false,
    enabled: false,
    saving: false,
    error: ""
  },
  artifactsView: {
    loaded: false,
    loading: false,
    items: null,
    projects: [],
    error: "",
    status: "",
    savedPath: "",
    menuId: null,
    pendingId: null
  },
  artifactPane: {
    artifact: null,
    busy: false,
    status: "",
    error: "",
    savedPath: "",
    opener: null,
    docked: false,
    width: null,
    epoch: 0,
    refreshPending: false,
    switchPending: false
  },
  search: {
    query: "",
    results: null,
    loading: false,
    error: "",
    searched: false,
    seq: 0
  },
  update: {
    loaded: false,
    state: "idle",
    currentVersion: "",
    version: null,
    progress: null,
    error: null,
    automatic: true,
    saving: false,
    checking: false,
    installing: false,
    manualUpToDate: false,
    localError: "",
    dismissedVersion: null,
    hint: "",
    hintTimer: null,
    confirm: null
  }
};

function invokeCore(command, args) {
  const tauri = window.__TAURI__;
  const invoke = tauri && tauri.core && tauri.core.invoke;
  if (typeof invoke !== "function") {
    return Promise.reject({
      kind: "config",
      detail: "Tauri bridge is unavailable."
    });
  }
  return invoke(command, args || {});
}

function h(tag, attrs, ...children) {
  const node = document.createElement(tag);
  if (attrs) {
    for (const key of Object.keys(attrs)) {
      const value = attrs[key];
      if (value === undefined || value === null || value === false) continue;
      if (key === "class") {
        node.className = value;
      } else if (key === "text") {
        node.textContent = String(value);
      } else if (key === "dataset") {
        for (const name of Object.keys(value)) {
          node.dataset[name] = String(value[name]);
        }
      } else if (key === "value") {
        node.value = String(value);
      } else if (key === "checked" || key === "disabled" || key === "selected") {
        node[key] = Boolean(value);
      } else {
        node.setAttribute(key, value === true ? "" : String(value));
      }
    }
  }
  appendChildren(node, children);
  return node;
}

function appendChildren(parent, children) {
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    if (Array.isArray(child)) {
      appendChildren(parent, child);
    } else if (typeof child === "string" || typeof child === "number") {
      parent.appendChild(document.createTextNode(String(child)));
    } else {
      parent.appendChild(child);
    }
  }
}

function setText(id, text) {
  const node = document.getElementById(id);
  if (!node) return;
  const next = text == null ? "" : String(text);
  // Rewriting identical text re-announces role="alert" regions to screen readers.
  if (node.textContent !== next) node.textContent = next;
}

const ICON_PATHS = {
  workout: ["M2.1 17.7V13.5H4.5V6.3H7.5V13.5H10.5V6.3H13.5V13.5H16.5V6.3H19.5V13.5H21.9V17.7H2.1Z"],
  settings: ["M4 7h9M17 7h3M4 17h3M11 17h9M13 4v6M7 14v6"],
  calendar: [
    "M8 2v3",
    "M16 2v3",
    "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z",
    "M3 9h18"
  ],
  "panel-collapse": [
    "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z",
    "M9 5v14",
    "M16 9l-3 3 3 3"
  ],
  "panel-expand": [
    "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z",
    "M9 5v14",
    "M13 9l3 3-3 3"
  ],
  microphone: [
    "M12 4a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V7a3 3 0 0 0-3-3z",
    "M5 11a7 7 0 0 0 14 0",
    "M12 18v3",
    "M8 21h8"
  ],
  stop: ["M7 7h10v10H7z"],
  close: ["M6 6l12 12", "M18 6L6 18"],
  up: ["M12 19V5", "M6 11l6-6 6 6"],
  down: ["M12 5v14", "M6 13l6 6 6-6"],
  duplicate: ["M9 9h10v10H9z", "M5 15V5h10"],
  delete: ["M4 7h16", "M9 7V4h6v3", "M6 7l1 13h10l1-13", "M10 11v6", "M14 11v6"],
  convert: ["M4 8h14l-3-3", "M20 16H6l3 3"],
  add: ["M12 5v14", "M5 12h14"],
  upload: ["M12 16V4", "M7 9l5-5 5 5", "M4 20h16"],
  check: ["M5 12l5 5 9-10"],
  restart: ["M20 12a8 8 0 1 1-2.35-5.65", "M20 4v5h-5"],
  chat: ["M4 5h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H9l-5 4v-4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2z"],
  projects: ["M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"],
  scheduled: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z", "M12 7v5l3 2"],
  artifacts: ["M4 20V10", "M10 20V4", "M16 20v-7", "M22 20H2"],
  search: ["M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16z", "M21 21l-4.35-4.35"],
  tool: ["M14.7 6.3a4 4 0 0 0-5.4 5.4l-5.6 5.6a1.5 1.5 0 0 0 2.1 2.1l5.6-5.6a4 4 0 0 0 5.4-5.4l-2.5 2.5-2.1-2.1 2.5-2.5z"],
  send: ["M22 2L11 13", "M22 2l-7 20-4-9-9-4z"],
  edit: ["M4 20h4l10-10-4-4L4 16z", "M13.5 6.5l4 4"],
  play: ["M7 4l12 8-12 8z"],
  refresh: ["M20 12a8 8 0 1 1-2.35-5.65", "M20 4v5h-5"]
};

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "24");
  svg.setAttribute("height", "24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.classList.add("icon");
  for (const d of ICON_PATHS[name] || []) {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", d);
    svg.appendChild(path);
  }
  return svg;
}

function setIcon(container, name) {
  if (!container) return;
  container.replaceChildren(icon(name));
}

function hydrateStaticIcons() {
  for (const holder of document.querySelectorAll("[data-icon]")) {
    const name = holder.getAttribute("data-icon");
    if (!name) continue;
    holder.replaceChildren(icon(name));
  }
}

function setButtonLabel(button, text) {
  if (!button) return;
  const label = button.querySelector(".btn-label");
  if (label) {
    label.textContent = text;
    return;
  }
  button.textContent = text;
}

function humanize(value) {
  return String(value == null ? "" : value)
    .replace(/_/g, " ")
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .trim();
}

function providerLabel(provider) {
  if (provider === "anthropic") return PROVIDER_INFO.anthropic.signInLabel;
  if (provider === "openai-codex" || provider === "openai_codex") {
    return PROVIDER_INFO["openai-codex"].signInLabel;
  }
  return provider ? humanize(provider) : "provider";
}

function formatPrimitive(value) {
  if (value === null || value === undefined) return "";
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  if (Array.isArray(value)) {
    return value.map((item) => formatPrimitive(item)).join("; ");
  }
  if (typeof value === "object") {
    return Object.keys(value)
      .map((key) => `${humanize(key)}: ${formatPrimitive(value[key])}`)
      .join(", ");
  }
  return String(value);
}

function stripTrailingPunctuation(text) {
  return String(text == null ? "" : text).replace(/[.\s]+$/, "");
}

function formatWait(seconds) {
  const value = Number(seconds);
  if (!Number.isFinite(value) || value <= 0) return "";
  const total = Math.max(1, Math.ceil(value));
  if (total < 60) return `${total} second${total === 1 ? "" : "s"}`;
  if (total < 3600) {
    const minutes = Math.ceil(total / 60);
    return `${minutes} minute${minutes === 1 ? "" : "s"}`;
  }
  const hours = Math.ceil(total / 3600);
  return `${hours} hour${hours === 1 ? "" : "s"}`;
}

function errorSourceLabel(endpoint) {
  const name = String(endpoint == null ? "" : endpoint).toLowerCase();
  if (name.includes("anthropic") || name.includes("claude")) return PROVIDER_INFO.anthropic.signInLabel;
  if (name.includes("codex") || name.includes("openai")) {
    return PROVIDER_INFO["openai-codex"].signInLabel;
  }
  if (
    name.includes("trainingpeaks") ||
    name.includes("fitness") ||
    name.includes("users") ||
    name === "user" ||
    name === "athlete-settings" ||
    name === "create-workout" ||
    name === "token-exchange" ||
    name === "calendar" ||
    name === "workout-details"
  ) {
    return "TrainingPeaks";
  }
  return "OpenPeaks";
}

function reasonType(reason) {
  if (reason && typeof reason === "object") return String(reason.type || reason.kind || "");
  if (typeof reason === "string") return reason;
  return "";
}

function describeTransportFailure(reason) {
  const token = String(reason == null ? "" : reason).trim();
  switch (token.toLowerCase()) {
    case "timeout":
      return "the connection timed out";
    case "connect":
      return "the connection could not be established";
    case "body":
    case "decode":
      return "the connection dropped mid-response";
    case "redirect":
      return "the server redirected unexpectedly";
    case "request":
      return "the request could not be completed";
    default:
      return token ? humanize(token) : "the connection failed";
  }
}

function describeOAuthFailure(reason) {
  const type = reasonType(reason);
  const detail = reason && typeof reason === "object" ? reason.detail : null;
  switch (type) {
    case "port_in_use": {
      const port = detail && detail.port != null ? detail.port : "?";
      return `A local sign-in port (${port}) is already in use. Close any other sign-in window and try again.`;
    }
    case "timeout":
      return "Sign-in timed out. Try again.";
    case "denied":
      return "Access was denied in the browser. Try again and approve the request.";
    case "already_pending":
      return "Another sign-in is already in progress. Finish or cancel it first.";
    case "browser_open":
      return "The browser could not be opened. Check that a default browser is available and try again.";
    case "token_endpoint": {
      const status = detail && detail.status != null ? detail.status : null;
      const raw = detail && detail.error ? String(detail.error) : "";
      if (status === 400 && /invalid_grant/i.test(raw)) {
        return "The sign-in code was rejected. Try again.";
      }
      const bits = [];
      if (status !== null) bits.push(`HTTP ${status}`);
      if (raw) bits.push(humanize(raw));
      const suffix = bits.length ? ` (${bits.join(", ")})` : "";
      return `The provider rejected the sign-in${suffix}. Try again.`;
    }
    case "token_schema":
      return "The provider returned an unexpected sign-in response. Try again.";
    case "invalid_grant":
      return "The stored sign-in is no longer valid. Try again.";
    case "account_on_hold":
      return "The provider put this account on hold. Check your account with the provider.";
    default:
      return "The sign-in did not finish. Try again.";
  }
}

function describeModelFailure(reason) {
  const type = reasonType(reason);
  const detail = reason && typeof reason === "object" ? reason.detail : null;
  switch (type) {
    case "refusal":
      return "The model declined the request. Rephrase the workout or choose another provider.";
    case "max_tokens":
      return "The reply was too long to finish. Shorten the description and try again.";
    case "no_tool_call":
      return "The reply contained text instead of a draft. Rephrase the description or try again.";
    case "multiple_tool_calls":
      return "The reply contained more than one draft. Try again.";
    case "wrong_tool_name":
      return "The reply was not a workout draft. Try again.";
    case "unexpected_stop_reason":
      return `The reply stopped early (${humanize(detail || "unknown")}). Try again.`;
    case "schema_invalid":
      return "The generated draft did not match the workout format. Rephrase the description or try again.";
    case "malformed":
      return "The generated draft could not be read. Try again.";
    case "stream_failed":
      return "The connection ended before the draft finished. Try again.";
    case "timeout":
      return "The model took too long to answer. Try again.";
    default:
      return "The model did not return a usable draft. Try again.";
  }
}

function formatError(error) {
  if (error === null || error === undefined) return "Unknown error.";
  if (typeof error === "string") return error;
  if (typeof error !== "object") return String(error);
  const kind = error.kind || "";
  const detail = error.detail;
  switch (kind) {
    case "config": {
      const text = stripTrailingPunctuation(formatPrimitive(detail));
      return text
        ? `OpenPeaks is not set up correctly: ${text}.`
        : "OpenPeaks is not set up correctly. Check the app setup and restart OpenPeaks.";
    }
    case "input": {
      const text = stripTrailingPunctuation(formatPrimitive(detail));
      if (!text) return "That action can’t be done right now.";
      return `${text.charAt(0).toUpperCase()}${text.slice(1)}.`;
    }
    case "storage": {
      const text = stripTrailingPunctuation(formatPrimitive(detail));
      return text
        ? `OpenPeaks could not read or save its local data (${text}). Try again, or restart OpenPeaks.`
        : "OpenPeaks could not read or save its local data. Try again, or restart OpenPeaks.";
    }
    case "not_found": {
      const text = stripTrailingPunctuation(formatPrimitive(detail));
      return text
        ? `That item no longer exists (${text}). Refresh and try again.`
        : "That item no longer exists. Refresh and try again.";
    }
    case "conflict": {
      const text = stripTrailingPunctuation(formatPrimitive(detail));
      return text
        ? `That action is not allowed right now: ${text}.`
        : "That action is not allowed right now. Refresh and try again.";
    }
    case "validation": {
      if (Array.isArray(detail)) {
        const messages = detail
          .map((issue) => {
            if (issue && typeof issue === "object") {
              if (typeof issue.message === "string" && issue.message) return issue.message;
              if (typeof issue.detail === "string" && issue.detail) return issue.detail;
              if (typeof issue.path === "string" && issue.path) {
                return `${issue.path}: ${issue.kind || "invalid"}`;
              }
            }
            return formatPrimitive(issue);
          })
          .filter(Boolean);
        if (messages.length) return messages.join(" ");
      }
      const text = stripTrailingPunctuation(formatPrimitive(detail));
      return text ? `Please check the input: ${text}.` : "Please check the input and try again.";
    }
    case "credential_expired":
      return "TrainingPeaks sign-in expired. Sign in to TrainingPeaks again in Settings.";
    case "training_peaks_signed_out":
      return "Not signed in to TrainingPeaks. Sign in to TrainingPeaks in Settings.";
    case "login_refused": {
      if (detail && typeof detail === "object") {
        const where = detail.host
          ? `${detail.scheme || "https"}://${detail.host}`
          : "the sign-in page";
        const why = detail.reason ? humanize(detail.reason) : "refused";
        return `TrainingPeaks sign-in was blocked at ${where} (${why}). Try signing in again.`;
      }
      return "TrainingPeaks sign-in was refused. Try again.";
    }
    case "rate_limited": {
      const wait = formatWait(detail && detail.retry_after_seconds);
      return wait
        ? `TrainingPeaks is limiting requests right now. Try again in about ${wait}.`
        : "TrainingPeaks is limiting requests right now. Try again shortly.";
    }
    case "request": {
      if (detail && typeof detail === "object") {
        const source = errorSourceLabel(detail.endpoint);
        const status = detail.status;
        if (status === 401) {
          if (source === "TrainingPeaks") {
            return "TrainingPeaks sign-in expired. Sign in to TrainingPeaks again in Settings.";
          }
          return `${source} rejected the sign-in (HTTP 401). Sign in again in Settings.`;
        }
        if (status === 403) {
          return `${source} refused the request (HTTP 403). Check your account permissions and try again.`;
        }
        if (status == null) {
          return `${source} rejected the request. Try again shortly.`;
        }
        return `${source} returned HTTP ${status}. Try again shortly.`;
      }
      return "The request failed. Try again shortly.";
    }
    case "schema": {
      if (detail && typeof detail === "object") {
        const source = errorSourceLabel(detail.endpoint);
        const reasonText = detail.reason ? String(detail.reason) : "unexpected response";
        return `${source} sent a response OpenPeaks could not read (${reasonText}). Try again.`;
      }
      return "OpenPeaks received a response it could not read. Try again.";
    }
    case "transport": {
      if (detail && typeof detail === "object") {
        const source = errorSourceLabel(detail.endpoint);
        return `${source} could not be reached: ${describeTransportFailure(detail.reason)}. Check your connection and try again.`;
      }
      return "The network request failed. Check your connection and try again.";
    }
    case "origin_refused": {
      const origin = detail && typeof detail === "object" ? detail.origin : detail;
      return origin
        ? `OpenPeaks blocked a request to an address that is not configured (${origin}).`
        : "OpenPeaks blocked a request to an address that is not configured.";
    }
    case "secret": {
      const text = stripTrailingPunctuation(formatPrimitive(detail));
      return text
        ? `Could not access the macOS Keychain: ${text}. Try again, or restart OpenPeaks.`
        : "Could not access the macOS Keychain. Try again, or restart OpenPeaks.";
    }
    case "model_signed_out": {
      const provider = detail && typeof detail === "object" ? detail.provider : detail;
      const label = providerLabel(provider);
      return `Not signed in to ${label}. Sign in to ${label} in Settings.`;
    }
    case "oauth": {
      const provider = detail && typeof detail === "object" ? detail.provider : null;
      const reason = detail && typeof detail === "object" ? detail.reason : null;
      return `${providerLabel(provider)} sign-in failed. ${describeOAuthFailure(reason)}`;
    }
    case "model": {
      const provider = detail && typeof detail === "object" ? detail.provider : null;
      const reason = detail && typeof detail === "object" ? detail.reason : null;
      if (reason && typeof reason === "object" && reason.type === "rate_limited") {
        const wait = formatWait(reason.detail && reason.detail.retry_after_seconds);
        return wait
          ? `${providerLabel(provider)} has reached its usage limit. Try again in about ${wait}, or choose another provider.`
          : `${providerLabel(provider)} has reached its usage limit. Try again shortly, or choose another provider.`;
      }
      return `${providerLabel(provider)} did not return a usable workout draft. ${describeModelFailure(reason)}`;
    }
    default: {
      const label = humanize(kind || "error");
      const detailText =
        detail !== undefined && detail !== null
          ? stripTrailingPunctuation(formatPrimitive(detail))
          : "";
      return detailText
        ? `Something went wrong (${label}: ${detailText}). Try again.`
        : `Something went wrong (${label}). Try again.`;
    }
  }
}

function uiFormatDateTime(value) {
  return window.OpenPeaksTime.formatDateTime(value);
}

function uiFormatDateOnly(day) {
  if (!day) return "—";
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(day));
  if (match) {
    const date = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
    if (!Number.isNaN(date.getTime())) {
      try {
        return new Intl.DateTimeFormat(undefined, {
          weekday: "short",
          month: "short",
          day: "numeric",
          year: "numeric"
        }).format(date);
      } catch (error) {
        return String(day);
      }
    }
  }
  const date = new Date(day);
  if (Number.isNaN(date.getTime())) return String(day);
  try {
    return new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" }).format(date);
  } catch (error) {
    return String(day);
  }
}

function uiShortJson(value) {
  if (value === null || value === undefined) return "";
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  let text;
  try {
    text = JSON.stringify(value);
  } catch (error) {
    text = String(value);
  }
  if (!text) return "";
  if (text.length <= 120) return text;
  return `${text.slice(0, 117)}…`;
}

function uiKindLabel(kind) {
  if (!kind) return "—";
  if (kind === "athlete_dashboard") return "Dashboard";
  return humanize(kind).replace(/\b\w/g, (char) => char.toUpperCase());
}

function isCancellationError(error) {
  if (!error || typeof error !== "object") return false;
  if (error.kind === "login_cancelled") return true;
  if (error.kind === "oauth" && error.detail && error.detail.reason) {
    const reason = error.detail.reason;
    if (typeof reason === "object" && reason.type === "cancelled") return true;
    if (typeof reason === "string" && reason === "cancelled") return true;
  }
  return false;
}

function parseU32(raw, fallback) {
  const text = String(raw == null ? "" : raw).trim();
  if (text === "") return fallback;
  const value = Number(text);
  if (!Number.isFinite(value)) return fallback;
  return Math.max(0, Math.min(4294967295, Math.trunc(value)));
}

function parseOptionalU32(raw) {
  const text = String(raw == null ? "" : raw).trim();
  if (text === "") return null;
  const value = Number(text);
  if (!Number.isFinite(value)) return null;
  return Math.max(0, Math.min(4294967295, Math.trunc(value)));
}

// Display only: two decimals; the draft keeps the exact value.
function rangeToInput(range, key) {
  if (!range || typeof range !== "object") return "";
  const value = range[key];
  return typeof value === "number" && Number.isFinite(value) ? String(Math.round(value * 100) / 100) : "";
}

function formatHms(totalSeconds) {
  if (typeof totalSeconds !== "number" || !Number.isFinite(totalSeconds)) return "—";
  const total = Math.max(0, Math.round(totalSeconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  return `${hours}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

function formatMmSs(totalSeconds) {
  const numeric = Number(totalSeconds);
  const total = Number.isFinite(numeric) ? Math.max(0, Math.round(numeric)) : 0;
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

// h:mm:ss from one hour up, mm:ss below; one convention for every duration shown.
function formatDuration(totalSeconds) {
  // Round once so 3599.6 s reads 1:00:00, not 60:00.
  const rounded = Math.round(Number(totalSeconds) || 0);
  return rounded >= 3600 ? formatHms(rounded) : formatMmSs(rounded);
}

function formatDistance(meters) {
  const value = Math.max(0, Number(meters) || 0);
  return value >= 1000 ? `${Math.round(value / 10) / 100} km` : `${Math.round(value)} m`;
}

// Exact metres, with kilometres alongside once they are useful.
function formatDistanceExact(meters) {
  const value = Math.max(0, Math.round(Number(meters) || 0));
  return value >= 1000 ? `${value} m (${formatDistance(value)})` : `${value} m`;
}

function formatDensityRange(min, max) {
  if (Math.abs(min - max) < 1e-12) return `1:${min.toFixed(2)}`;
  return `1:${min.toFixed(2)}–1:${max.toFixed(2)}`;
}

function formatEcoRange(min, max) {
  if (Math.abs(min - max) < 1e-12) return min.toFixed(1);
  return `${min.toFixed(1)}–${max.toFixed(1)}`;
}

function cloneValue(value) {
  if (typeof structuredClone === "function") return structuredClone(value);
  return JSON.parse(JSON.stringify(value));
}

const SVG_NS = "http://www.w3.org/2000/svg";
const TIMELINE_MAX_STEPS = 400;
const TIMELINE_VIEW_WIDTH = 1000;
const TIMELINE_VIEW_HEIGHT = 180;
const TIMELINE_LANE_TOP = 4;
const TIMELINE_PLOT_TOP = 28;
const TIMELINE_PLOT_BOTTOM = 164;
// Minimum pointer/focus target in rendered CSS pixels; converted to SVG units per render.
const TIMELINE_HIT_PX = 16;
const TIMELINE_MIN_BAND = 2;
// Bands thinner than this are drawn at this width, centred on their true position.
const TIMELINE_MIN_BAND_WIDTH = 1.5;
// Off-scale caps sit inside the lane so they do not share an edge with outlines.
const TIMELINE_OVERFLOW_CAP_Y = TIMELINE_LANE_TOP + 6;
const TIMELINE_BLANK_HEIGHT = 10;
const TIMELINE_TOOLTIP_MAX_STEPS = 8;
const TIMELINE_TOOLTIP_MAX_ISSUES = 5;
// Mirrors tp_targetless_default in crates/openpeaks-core/src/workout/structure.rs. Its watt
// entry is 40-50 % of FTP on the wire, so the plot converts it with the athlete's FTP.
// The pace entry is the fixed fallback (percent of threshold speed); upload prefers the
// athlete's own pace zones (see timelinePaceZone).
const TIMELINE_ZONE_ONE_DEFAULTS = {
  percentOfFtp: [40, 50],
  watt: [40, 50],
  percentOfMaxHr: [50, 60],
  percentOfThresholdHr: [80, 85],
  percentOfThresholdPace: [10000 / 120, 10000 / 110],
  rpe: [1, 2]
};
// Fixed Run pace fallbacks: zone 1 through mid-zone 2 for warm-ups and cool-downs,
// zone 1 for recoveries.
const TIMELINE_RUN_WARMUP_COOLDOWN_DEFAULT = [0, 83];
const TIMELINE_RUN_REST_DEFAULT = [0, 78];

// Run warm-ups and cool-downs on threshold pace span zone 1 through mid-zone 2.
function timelineRunWarmCool(step, sport) {
  return sport === "run" && ["warmUp", "coolDown"].includes(step.intensity_class);
}

// Mirrors pace_zone_defaults in crates/openpeaks-core/src/workout/zones.rs: the athlete's
// pace set for the draft sport, else the default set; exact ids "1" and "2", except for
// Run on a wholly named set, where they are the two slowest zones.
function timelinePaceZones() {
  const sport = state.draft && state.draft.sport ? state.draft.sport : null;
  const sets = (Array.isArray(state.athlete.zones) ? state.athlete.zones : []).filter(
    (set) => set && set.family === "pace" && set.primary_intensity === "percentOfThresholdPace"
  );
  const chosen =
    (sport ? sets.find((set) => set.sport === sport) : null) ||
    sets.find((set) => set.sport === null || set.sport === undefined);
  if (!chosen || !Array.isArray(chosen.zones)) return [];
  const range = (zone) => {
    const min = zone && zone.target ? Number(zone.target.min) : NaN;
    const max = zone && zone.target ? Number(zone.target.max) : NaN;
    return Number.isFinite(min) && Number.isFinite(max) ? { min, max } : null;
  };
  if (sport === "run" && chosen.zones.every((zone) => zone && !/^\d/.test(zone.id))) {
    return chosen.zones
      .map(range)
      .filter(Boolean)
      .sort((a, b) => a.min - b.min || a.max - b.max)
      .slice(0, 2);
  }
  return ["1", "2"].map((id) => range(chosen.zones.find((zone) => zone && zone.id === id)));
}

// Upload may resolve different athlete zones until the athlete context has loaded.
function timelinePaceContextUnresolved() {
  return state.athlete.id === null || state.athlete.loadingContext || Boolean(state.athleteError);
}

function draftTimelineSteps(draft) {
  const entries = [];
  if (!draft || !Array.isArray(draft.blocks)) return entries;
  draft.blocks.forEach((block, blockIndex) => {
    if (!block || entries.length >= TIMELINE_MAX_STEPS) return;
    if (block.type === "step") {
      entries.push({
        step: block,
        blockIndex,
        stepIndex: null,
        repetition: null,
        repetitions: null,
        path: `blocks[${blockIndex}]`
      });
    } else if (block.type === "repeat" && Array.isArray(block.steps)) {
      // An empty repeat adds nothing; skipping it also avoids looping a huge repetition count.
      if (block.steps.length === 0) return;
      const repetitions = Math.max(0, Math.floor(block.repetitions || 0));
      for (let rep = 1; rep <= repetitions; rep += 1) {
        for (let stepIndex = 0; stepIndex < block.steps.length; stepIndex += 1) {
          if (entries.length >= TIMELINE_MAX_STEPS) return;
          entries.push({
            step: block.steps[stepIndex],
            blockIndex,
            stepIndex,
            repetition: rep,
            repetitions,
            path: `blocks[${blockIndex}].steps[${stepIndex}]`
          });
        }
      }
    }
  });
  return entries;
}

// Steps the timeline would plot if the entry cap did not apply.
function draftTimelineStepCount(draft) {
  let count = 0;
  if (!draft || !Array.isArray(draft.blocks)) return count;
  for (const block of draft.blocks) {
    if (!block) continue;
    if (block.type === "step") count += 1;
    else if (block.type === "repeat" && Array.isArray(block.steps)) {
      count += Math.max(0, Math.floor(block.repetitions || 0)) * block.steps.length;
    }
  }
  return count;
}

function estimatedSeconds(step) {
  const est = step.estimated_duration;
  if (!est || typeof est !== "object") return null;
  const lo = Number(est.min);
  const hi = Number(est.max);
  // Same shape the analysis accepts: non-negative, ordered bounds with a positive midpoint.
  if (!(lo >= 0) || !(hi >= lo)) return null;
  const mid = (lo + hi) / 2;
  return Number.isFinite(mid) && mid > 0 ? mid : null;
}

// What the chart's width axis measures: seconds, metres when every step is
// distance-based, seconds with distance steps estimated when each has an estimate,
// otherwise "mixed" (incomparable: equal widths, no total).
function timelineBasis(entries) {
  let seconds = 0;
  let meters = 0;
  let unestimated = 0;
  for (const entry of entries) {
    // Steps without a positive length do not decide what the axis measures.
    if (!(Number(entry.step.length_value) > 0)) continue;
    if (entry.step.length_unit === "meter") {
      meters += 1;
      if (estimatedSeconds(entry.step) === null) unestimated += 1;
    } else {
      seconds += 1;
    }
  }
  if (meters === 0) return { kind: "time", estimated: false };
  if (seconds === 0) return { kind: "distance", estimated: false };
  if (unestimated === 0) return { kind: "time", estimated: true };
  return { kind: "mixed", estimated: false };
}

// Zero stays zero in the arithmetic; thin or empty steps are given visibility by
// the drawing code, not by inflating the total.
function stepTimelineWeight(step, basis) {
  if (basis.kind === "mixed") return 1;
  const length = Number(step.length_value);
  if (!(length > 0)) return 0;
  if (basis.kind === "time" && step.length_unit === "meter") {
    const est = estimatedSeconds(step);
    return est !== null ? est : 0;
  }
  return length;
}

function timelineTargetRange(step, primaryIntensity) {
  const target = step.target;
  if (target && typeof target === "object") {
    const a = Number(target.min);
    const b = Number(target.max);
    if (!Number.isFinite(a) || !Number.isFinite(b)) return null;
    return { min: Math.max(0, Math.min(a, b)), max: Math.max(0, Math.max(a, b)), isDefault: false };
  }
  if (target === null || target === undefined) {
    if (!["warmUp", "rest", "coolDown"].includes(step.intensity_class)) return null;
    const def = primaryIntensity ? TIMELINE_ZONE_ONE_DEFAULTS[primaryIntensity] : null;
    if (!def) return null;
    if (primaryIntensity === "percentOfThresholdPace") {
      if (timelinePaceContextUnresolved()) return null;
      const [zoneOne, zoneTwo] = timelinePaceZones();
      const sport = state.draft && state.draft.sport;
      if (timelineRunWarmCool(step, sport)) {
        const zoneId = "1-to-mid-2";
        if (zoneOne && zoneTwo) {
          const max = (zoneTwo.min + zoneTwo.max) / 2;
          return { min: zoneOne.min, max, isDefault: true, source: "athlete", zoneId };
        }
        const [min, max] = TIMELINE_RUN_WARMUP_COOLDOWN_DEFAULT;
        return { min, max, isDefault: true, source: "fixed", zoneId };
      }
      if (zoneOne) return { min: zoneOne.min, max: zoneOne.max, isDefault: true, source: "athlete" };
      const [min, max] = sport === "run" ? TIMELINE_RUN_REST_DEFAULT : def;
      return { min, max, isDefault: true, source: "fixed" };
    }
    if (primaryIntensity === "watt") {
      // Without the athlete's FTP the percentage cannot be drawn on a watt axis.
      const ftp = state.athlete.ftpWatts;
      if (!(typeof ftp === "number" && ftp > 0)) return null;
      return { min: (def[0] * ftp) / 100, max: (def[1] * ftp) / 100, isDefault: true };
    }
    return { min: def[0], max: def[1], isDefault: true };
  }
  return null;
}

function timelineNiceCeiling(value) {
  if (!Number.isFinite(value) || value <= 0) return 1;
  const magnitude = 10 ** Math.floor(Math.log10(value));
  for (const factor of [1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) {
    if (factor * magnitude >= value) return factor * magnitude;
  }
  return 10 * magnitude;
}

// Outliers may be cut off the scale only while they are a small part of the workout:
// a long hard main set is the workout, not an outlier.
const TIMELINE_OUTLIER_MAX_SHARE = 0.25;

function timelineIntensityScale(entries, draft) {
  const basis = timelineBasis(entries);
  const byPath = new Map();
  let total = 0;
  for (const entry of entries) {
    const weight = stepTimelineWeight(entry.step, basis);
    total += weight;
    const range = timelineTargetRange(entry.step, draft.primary_intensity || null);
    if (!range) continue;
    const item = byPath.get(entry.path) || { max: range.max, weight: 0 };
    item.weight += weight;
    byPath.set(entry.path, item);
  }
  const items = [...byPath.values()].sort((a, b) => b.max - a.max);
  if (items.length === 0) return { axisMax: null, clipped: false };
  // The first big drop (> 3x) from the top separates the outliers, however many there
  // are, from the targets the scale should be fitted to.
  let outlierWeight = 0;
  for (let i = 0; i + 1 < items.length; i += 1) {
    outlierWeight += items[i].weight;
    if (items[i + 1].max > 0 && items[i].max > 3 * items[i + 1].max) {
      if (total > 0 && outlierWeight / total > TIMELINE_OUTLIER_MAX_SHARE) break;
      const axisMax = timelineNiceCeiling(items[i + 1].max * 1.25);
      return { axisMax, clipped: axisMax < items[0].max };
    }
  }
  return { axisMax: timelineNiceCeiling(items[0].max), clipped: false };
}

function svgEl(tag, attrs) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const key of Object.keys(attrs || {})) {
    if (attrs[key] !== null && attrs[key] !== undefined) node.setAttribute(key, String(attrs[key]));
  }
  return node;
}

function hideWorkoutTooltip() {
  for (const node of document.querySelectorAll("body > .timeline-tooltip")) node.remove();
}

// The tooltip is position:fixed, so a resize would strand it at stale coordinates.
window.addEventListener("resize", () => {
  if (timelineResizeTooltip) timelineResizeTooltip();
});

// Hit-target size and clustering depend on the rendered chart width, so the timeline
// is re-rendered whenever the editor width changes (window resize, sidebar toggle).
function watchTimelineWidth() {
  const host = document.getElementById("draft-editor");
  if (!host || typeof ResizeObserver !== "function") return;
  let observedWidth = host.clientWidth;
  let timer = null;
  new ResizeObserver(() => {
    const width = host.clientWidth;
    if (Math.abs(width - observedWidth) < 2) return;
    observedWidth = width;
    clearTimeout(timer);
    timer = setTimeout(() => {
      if (state.draft && width > 0) refreshWorkoutTimeline();
    }, 120);
  }).observe(host);
}

// Set by the current timeline render; keeps a keyboard-anchored tooltip on its
// segment while the page scrolls, and hides it once the segment is off screen.
let timelineRelayout = null;
let timelineRefreshTooltip = null;
let timelineResizeTooltip = null;
// Escape dismissal survives a resize-driven re-render until the user moves to another segment.
let timelineDismissedKey = null;
let timelineRestoringFocus = false;
// The entry the user actually focused; kept across resize-driven regroupings.
let timelineFocusKey = null;
window.addEventListener("scroll", () => timelineRelayout && timelineRelayout(), true);

function timelineStepLength(step) {
  if (step.length_unit === "meter") return `${step.length_value} m`;
  const secs = Number(step.length_value);
  return `${step.length_value} s (${formatDuration(secs)})`;
}

function optionLabel(options, value) {
  const found = options.find((option) => option[0] === value);
  return found ? found[1] : humanize(value);
}

function timelineNumber(value) {
  const n = Number(value);
  return Number.isFinite(n) ? String(Math.round(n * 100) / 100) : String(value);
}

function timelineTargetText(step, draft, range) {
  const unit = optionLabel(INTENSITY_METRIC_OPTIONS, draft.primary_intensity || null);
  const formatRange = (min, max) => {
    const lo = timelineNumber(min);
    const hi = timelineNumber(max);
    const text = lo === hi ? lo : `${lo}–${hi}`;
    return draft.primary_intensity ? `${text} ${unit}` : text;
  };
  if (range && range.isDefault) {
    const toMidTwo = range.zoneId === "1-to-mid-2";
    let source = toMidTwo ? "zone-1 to mid-zone-2 default" : "zone-1 default";
    if (range.source === "athlete") source = toMidTwo ? "athlete zone 1 to mid-zone 2" : "athlete zone 1";
    return `${formatRange(range.min, range.max)} (${source} on upload)`;
  }
  const target = step.target;
  if (target && typeof target === "object") return formatRange(target.min, target.max);
  if (["rest", "warmUp", "coolDown"].includes(step.intensity_class)) {
    if (draft.primary_intensity === "percentOfThresholdPace") {
      return timelineRunWarmCool(step, draft.sport)
        ? "None (athlete zone 1 to mid-zone 2 or fixed default on upload; athlete zones not loaded)"
        : "None (athlete zone 1 or zone-1 default on upload; athlete zones not loaded)";
    }
    return draft.primary_intensity === "watt"
      ? "None (zone-1 default on upload; not plotted without athlete FTP)"
      : "None (zone-1 default on upload)";
  }
  return "None";
}

function timelineRow(label, value, extraClass) {
  return h(
    "div",
    { class: extraClass ? `tooltip-row ${extraClass}` : "tooltip-row" },
    h("span", { class: "tooltip-label", text: label }),
    h("span", { text: value })
  );
}

// Comma-separated for screen-reader labels; the tooltip passes " · ".
function timelineStepSummary(entry, draft, axisMax, separator = ", ") {
  const step = entry.step;
  const range = timelineTargetRange(step, draft.primary_intensity || null);
  const parts = [
    optionLabel(INTENSITY_CLASS_OPTIONS, step.intensity_class || "other"),
    timelineStepLength(step),
    timelineTargetText(step, draft, range)
  ];
  if (range && axisMax && range.max > axisMax) parts.push("off\u2011scale");
  return parts.join(separator);
}

// Sum of the plotted entries in the cluster, in the chart's width unit. When the
// plotting cap cuts a repeat short this is the plotted part, not the full repeat.
function timelineClusterTotalText(entries, basis) {
  if (basis.kind === "mixed") return null;
  const total = entries.reduce((sum, entry) => sum + stepTimelineWeight(entry.step, basis), 0);
  if (basis.kind === "distance") return formatDistanceExact(total);
  const converted = basis.estimated && entries.some((entry) => entry.step.length_unit === "meter");
  return `${converted ? "≈ " : ""}${Math.round(total)} s (${formatDuration(total)})`;
}

// True when the plotting cap cut this repeat short (its pattern size comes from the block).
function timelineClusterPartial(entries, draft) {
  const first = entries[0];
  if (first.repetition === null) return false;
  const block = draft && Array.isArray(draft.blocks) ? draft.blocks[first.blockIndex] : null;
  const patternSize = block && Array.isArray(block.steps) ? block.steps.length : 0;
  return entries.length !== patternSize * first.repetitions;
}

function timelineMoreRow(count, noun) {
  return h("div", { class: "tooltip-more", text: `+${count} more ${noun}${count === 1 ? "" : "s"}` });
}

function timelineClusterDetails(entries, draft, axisMax, basis, stepCap = TIMELINE_TOOLTIP_MAX_STEPS) {
  const first = entries[0];
  const pattern = entries.filter((entry) => entry.repetition === first.repetition);
  const block = draft && Array.isArray(draft.blocks) ? draft.blocks[first.blockIndex] : null;
  const patternSize =
    first.repetition !== null && block && Array.isArray(block.steps) ? block.steps.length : pattern.length;
  const rows = [
    first.repetition === null
      ? timelineRow("Short steps", String(pattern.length))
      : timelineRow(
          "Repeat",
          `${first.repetitions} × ${patternSize} step${patternSize === 1 ? "" : "s"}${
            timelineClusterPartial(entries, draft) ? " (partly plotted)" : ""
          }`
        )
  ];
  const totalText = timelineClusterTotalText(entries, basis);
  if (totalText) rows.push(timelineRow("Total", totalText));
  for (const entry of pattern.slice(0, stepCap)) {
    rows.push(
      h(
        "div",
        { class: "tooltip-cluster-step" },
        h("span", { class: "tooltip-cluster-name", text: entry.step.name || "Unnamed step" }),
        h("span", { class: "tooltip-cluster-summary", text: timelineStepSummary(entry, draft, axisMax, " · ") })
      )
    );
  }
  if (pattern.length > stepCap) rows.push(timelineMoreRow(pattern.length - stepCap, "step"));
  return rows;
}

// Name plus position, so duplicate or empty names stay distinguishable.
function timelineIssueSubject(draft, path) {
  const match = /^blocks\[(\d+)\](?:\.steps\[(\d+)\])?/.exec(path);
  const block = match && draft && Array.isArray(draft.blocks) ? draft.blocks[Number(match[1])] : null;
  if (!block) return path;
  const blockNumber = Number(match[1]) + 1;
  if (block.type === "repeat" && match[2] === undefined) return `Repeat block ${blockNumber}`;
  const isRepeatStep = block.type === "repeat";
  const step = isRepeatStep ? (block.steps || [])[Number(match[2])] : block;
  const name = step && step.name ? step.name : "Unnamed step";
  return isRepeatStep
    ? `${name} (block ${blockNumber}, step ${Number(match[2]) + 1})`
    : `${name} (block ${blockNumber})`;
}

function timelineIssueTexts(draft, paths) {
  const issues =
    state.analysis && !analysisPathsStale && Array.isArray(state.analysis.issues) ? state.analysis.issues : [];
  return issues
    .filter((issue) => issue && issue.path && paths.some((path) => pathOverlaps(issue.path, path)))
    .map((issue) => `${timelineIssueSubject(draft, issue.path)}: ${issue.message || "invalid"}`);
}

function timelineIssueRows(draft, paths, cap = TIMELINE_TOOLTIP_MAX_ISSUES) {
  const texts = timelineIssueTexts(draft, paths);
  const rows = texts
    .slice(0, cap)
    .map((text, index) => timelineRow("Issue", text, index === 0 ? "tooltip-issue tooltip-issue-first" : "tooltip-issue"));
  if (texts.length > cap) rows.push(timelineMoreRow(texts.length - cap, "issue"));
  return rows;
}

function timelineStepDetails(entry, draft, axisMax) {
  const step = entry.step;
  const range = timelineTargetRange(step, draft.primary_intensity || null);
  const row = timelineRow;
  const block = draft && Array.isArray(draft.blocks) ? draft.blocks[entry.blockIndex] : null;
  const blockLabel = `${block && block.type === "repeat" ? "Repeat block" : "Step block"} ${entry.blockIndex + 1}`;
  const rows = [
    row("Step", step.name || "Unnamed step"),
    row("Block", blockLabel),
    row("Class", optionLabel(INTENSITY_CLASS_OPTIONS, step.intensity_class || "other")),
    row("Length", timelineStepLength(step) + (step.open_duration ? " · Open duration" : ""))
  ];
  if (entry.repetition !== null) rows.push(row("Repetition", `${entry.repetition} of ${entry.repetitions}`));
  rows.push(row("Target", timelineTargetText(step, draft, range)));
  if (step.cadence && typeof step.cadence === "object") {
    const cadLo = timelineNumber(step.cadence.min);
    const cadHi = timelineNumber(step.cadence.max);
    rows.push(row("Cadence", `${cadLo === cadHi ? cadLo : `${cadLo}–${cadHi}`} per min`));
  }
  if (step.recovery_kind) {
    rows.push(row("Recovery kind", step.recovery_kind.charAt(0).toUpperCase() + step.recovery_kind.slice(1)));
  }
  if (step.is_default_recovery) rows.push(row("Default recovery", "Yes"));
  if (range && axisMax && range.max > axisMax) {
    rows.push(row("Display", `Off-scale (above ${timelineNumber(axisMax)} on the chart)`));
  }
  return rows;
}

function renderWorkoutTimeline(draft) {
  hideWorkoutTooltip();
  timelineRelayout = null;
  timelineRefreshTooltip = null;
  timelineResizeTooltip = null;
  const heading = h("h3", { class: "timeline-heading", text: "Workout timeline" });
  const entries = draftTimelineSteps(draft);
  if (entries.length === 0) {
    return h(
      "section",
      { id: "workout-timeline", class: "workout-timeline", "aria-label": "Workout steps" },
      heading,
      h("p", { class: "muted", text: "No steps yet." })
    );
  }

  const tooltip = h("div", { class: "timeline-tooltip", role: "tooltip", hidden: true });
  document.body.appendChild(tooltip);
  const placeTooltip = (clientX, clientY, anchorRect) => {
    // Measure from the origin so the previous position cannot squeeze the width.
    tooltip.style.left = "0px";
    tooltip.style.top = "0px";
    const width = tooltip.offsetWidth;
    const height = tooltip.offsetHeight;
    let left;
    let top;
    if (anchorRect) {
      // Keyboard focus: keep the plot and axis readable by going under the whole
      // panel, else under the chart (covering only legend/caption), else beside the
      // segment, else above the chart.
      const chartRect = svg.parentElement.getBoundingClientRect();
      const panelRect = svg.closest(".workout-timeline").getBoundingClientRect();
      const panelBelow = panelRect.bottom + 8;
      const chartBelow = chartRect.bottom + 8;
      const fitsRight = anchorRect.right + 8 + width <= window.innerWidth - 8;
      const fitsLeft = anchorRect.left - 8 - width >= 8;
      if (panelBelow + height <= window.innerHeight - 8) {
        left = anchorRect.left;
        top = panelBelow;
      } else if (chartBelow + height <= window.innerHeight - 8) {
        left = anchorRect.left;
        top = chartBelow;
      } else if (fitsRight || fitsLeft) {
        left = fitsRight ? anchorRect.right + 8 : anchorRect.left - width - 8;
        top = anchorRect.top;
      } else {
        left = anchorRect.left;
        top = chartRect.top - height - 8;
      }
    } else {
      // Pointer: flip to the other side of the cursor before clamping so the
      // tooltip does not slide over the segment being inspected.
      left = clientX + 14;
      if (left + width > window.innerWidth - 8) left = clientX - width - 14;
      top = clientY + 16;
      if (top + height > window.innerHeight - 8) top = clientY - height - 12;
    }
    left = Math.max(8, Math.min(left, window.innerWidth - width - 8));
    top = Math.max(8, Math.min(top, window.innerHeight - height - 8));
    tooltip.style.left = `${left}px`;
    tooltip.style.top = `${top}px`;
  };

  const basis = timelineBasis(entries);
  let weights = entries.map((entry) => stepTimelineWeight(entry.step, basis));
  let total = weights.reduce((sum, w) => sum + w, 0);
  // Incomparable or unset lengths: equal widths, and no time/distance total or axis.
  const equalWidths = !(total > 0);
  if (equalWidths) {
    weights = entries.map(() => 1);
    total = entries.length;
  }
  const hasAxis = !equalWidths && basis.kind !== "mixed";
  const stepCount = draftTimelineStepCount(draft);
  // Pointer targets are sized in rendered pixels, so convert via the editor width.
  const host = document.getElementById("draft-editor");
  const chartPx = Math.max(240, (host && host.clientWidth ? host.clientWidth : 720) - 84);
  const clusterWidth = (TIMELINE_VIEW_WIDTH * TIMELINE_HIT_PX) / chartPx;
  const { axisMax, clipped } = timelineIntensityScale(entries, draft);
  // The overflow lane is only reserved when something is off-scale.
  const plotTop = clipped ? TIMELINE_PLOT_TOP : TIMELINE_LANE_TOP;
  const plotHeight = TIMELINE_PLOT_BOTTOM - plotTop;
  const yOf = (value) => TIMELINE_PLOT_BOTTOM - (Math.min(value, axisMax) / axisMax) * plotHeight;
  const svg = svgEl("svg", {
    viewBox: `0 0 ${TIMELINE_VIEW_WIDTH} ${TIMELINE_VIEW_HEIGHT}`,
    preserveAspectRatio: "none",
    role: "list",
    "aria-label": "Workout timeline",
    "aria-describedby": "timeline-keyboard-hint"
  });
  // No scale, no gridlines: the empty state keeps the box height, baseline and time axis only.
  for (const y of axisMax ? [plotTop, (plotTop + TIMELINE_PLOT_BOTTOM) / 2, TIMELINE_PLOT_BOTTOM] : [TIMELINE_PLOT_BOTTOM]) {
    svg.appendChild(
      svgEl("line", { class: "timeline-grid-line", x1: 0, x2: TIMELINE_VIEW_WIDTH, y1: y, y2: y })
    );
  }
  // Widths are strictly proportional so the time axis is honest; thin steps get a
  // wider hit column instead of a wider band.
  const widths = weights.map((w) => (w / total) * TIMELINE_VIEW_WIDTH);
  // Repeats whose steps are too narrow to point at, and runs of adjacent narrow
  // standalone steps, become one hover/focus target.
  const units = [];
  const xs = [];
  let cursor = 0;
  entries.forEach((entry, index) => {
    const prev = units[units.length - 1];
    const x = cursor;
    xs.push(x);
    cursor += widths[index];
    const repeated = entry.repetition !== null;
    const joinsRepeat = repeated && prev && prev.repeated && prev.blockIndex === entry.blockIndex;
    const joinsNarrowRun =
      !repeated &&
      prev &&
      !prev.repeated &&
      widths[index] < clusterWidth &&
      widths[prev.indices[prev.indices.length - 1]] < clusterWidth;
    if (joinsRepeat || joinsNarrowRun) {
      prev.indices.push(index);
      prev.width += widths[index];
      return;
    }
    units.push({ blockIndex: entry.blockIndex, repeated, indices: [index], x, width: widths[index] });
  });
  for (const unit of units) {
    unit.cluster = unit.repeated
      ? unit.indices.some((i) => widths[i] < clusterWidth)
      : unit.indices.length > 1;
  }
  const hitGroups = [];
  const showers = new Map();
  let descIndex = 0;
  // Escape hides the keyboard tooltip until focus moves; lastShown re-renders the
  // open tooltip when analysis results change underneath it.
  let dismissed = false;
  let hiddenByScroll = false;
  let lastShown = null;
  // How the open tooltip is anchored: scroll re-anchors only keyboard tooltips, and
  // refreshes re-render pointer tooltips at the latest pointer position.
  let anchorMode = null;
  let anchorGroup = null;
  const pointer = { x: 0, y: 0 };
  const overlayRects = [];
  const buildBand = (group, entry, trueX, trueWidth) => {
    const step = entry.step;
    const cls = step.intensity_class || "other";
    const range = axisMax ? timelineTargetRange(step, draft.primary_intensity || null) : null;
    const width = Math.max(trueWidth, TIMELINE_MIN_BAND_WIDTH);
    const x = Math.min(Math.max(trueX + trueWidth / 2 - width / 2, 0), TIMELINE_VIEW_WIDTH - width);
    if (!range) {
      // Targetless: a neutral outline just above the baseline, inset from the
      // issue/focus outlines so it stays readable beneath them.
      const inset = width > 8 ? 2 : 0;
      group.appendChild(
        svgEl("rect", {
          class: "timeline-blank",
          x: (x + inset).toFixed(2),
          y: TIMELINE_PLOT_BOTTOM - TIMELINE_BLANK_HEIGHT - 4,
          width: Math.max(width - 2 * inset, 1).toFixed(2),
          height: TIMELINE_BLANK_HEIGHT,
          rx: 1
        })
      );
      return;
    }
    const offScale = range.max > axisMax;
    let bandY;
    let bandHeight;
    if (offScale) {
      const bottom = range.min >= axisMax ? plotTop : yOf(range.min);
      bandY = TIMELINE_OVERFLOW_CAP_Y - 1.5;
      bandHeight = bottom - bandY;
    } else if (range.max > range.min) {
      bandHeight = Math.max(TIMELINE_MIN_BAND, yOf(range.min) - yOf(range.max));
      bandY = Math.min(yOf(range.max), TIMELINE_PLOT_BOTTOM - bandHeight);
    } else {
      bandHeight = TIMELINE_MIN_BAND;
      bandY = Math.min(
        Math.max(yOf(range.max) - bandHeight / 2, plotTop),
        TIMELINE_PLOT_BOTTOM - bandHeight
      );
    }
    group.appendChild(
      svgEl("rect", {
        class: `timeline-band timeline-segment-${cls}${range.isDefault ? " timeline-band-default" : ""}`,
        x: x.toFixed(2),
        y: bandY.toFixed(2),
        width: width.toFixed(2),
        height: bandHeight.toFixed(2),
        rx: 1
      })
    );
    if (offScale) {
      group.appendChild(
        svgEl("line", {
          class: "timeline-overflow",
          x1: x.toFixed(2),
          x2: (x + width).toFixed(2),
          y1: TIMELINE_OVERFLOW_CAP_Y,
          y2: TIMELINE_OVERFLOW_CAP_Y
        })
      );
    }
  };
  const allParts = [];
  for (const unit of units) {
    if (unit.cluster) {
      allParts.push({ indices: unit.indices, x: unit.x, width: unit.width, cluster: true });
    } else {
      for (const i of unit.indices) allParts.push({ indices: [i], x: xs[i], width: widths[i], cluster: false });
    }
  }
  // Narrow targets get a wider hit column centred on them. Segments stay in
  // chronological DOM order (screen readers), so overlaps are resolved by
  // trimming the neighbour's hit interval instead of by paint order.
  for (const part of allParts) {
    const hitWidth = Math.max(part.width, clusterWidth);
    part.narrow = part.width < clusterWidth;
    part.hit0 = Math.min(Math.max(part.x + part.width / 2 - hitWidth / 2, 0), TIMELINE_VIEW_WIDTH - hitWidth);
    part.hit1 = part.hit0 + hitWidth;
  }
  for (let i = 0; i + 1 < allParts.length; i += 1) {
    const a = allParts[i];
    const b = allParts[i + 1];
    if (a.hit1 <= b.hit0) continue;
    if (a.narrow && b.narrow) {
      a.hit1 = b.x;
      b.hit0 = b.x;
    } else if (a.narrow) {
      b.hit0 = a.hit1;
    } else {
      a.hit1 = b.hit0;
    }
  }
  // Independent trimming of both sides can invert a crowded part's interval; such a part
  // falls back to its own bounds so every step stays reachable.
  for (const part of allParts) {
    if (part.hit1 - part.hit0 < 1) {
      part.hit0 = part.x;
      part.hit1 = part.x + Math.max(part.width, 1);
    }
  }
  for (const part of allParts) {
    const unitEntries = part.indices.map((i) => entries[i]);
    const entry = unitEntries[0];
    const step = entry.step;
    const patternEntries = unitEntries.filter((e) => e.repetition === entry.repetition);
    const label = part.cluster
      ? `${entry.repetition !== null ? `${entry.repetitions} repetitions of` : `${unitEntries.length} short steps:`} ${patternEntries
          .map((e) => `${e.step.name || "Unnamed step"} (${timelineStepSummary(e, draft, axisMax)})`)
          .join(", ")}`
      : `${step.name || "Unnamed step"}, ${timelineStepSummary(entry, draft, axisMax)}${
          entry.repetition !== null ? `, repetition ${entry.repetition} of ${entry.repetitions}` : ""
        }`;
    const issuePaths = unitEntries.map((e) => e.path);
    if (part.cluster && entry.repetition !== null) issuePaths.push(`blocks[${entry.blockIndex}]`);
    const descId = `timeline-desc-${descIndex}`;
    descIndex += 1;
    const group = svgEl("g", {
      class: "timeline-segment",
      "data-path": part.cluster ? `blocks[${entry.blockIndex}]` : entry.path,
      "data-paths": part.cluster
        ? entry.repetition !== null
          ? `blocks[${entry.blockIndex}]`
          : unitEntries.map((e) => e.path).join(" ")
        : null,
      "data-label": label,
      "data-key": `${entry.path}#${entry.repetition === null ? 0 : entry.repetition}`,
      "data-keys": unitEntries.map((e) => `${e.path}#${e.repetition === null ? 0 : e.repetition}`).join(" "),
      tabindex: "-1",
      role: "listitem",
      "aria-label": label,
      "aria-describedby": descId
    });
    // Cluster total and named issues for assistive tech; refreshed when analysis lands.
    const descNode = svgEl("desc", { id: descId });
    group.appendChild(descNode);
    group.updateDescription = () => {
      const bits = [];
      const totalText = part.cluster ? timelineClusterTotalText(unitEntries, basis) : null;
      if (totalText) bits.push(`Total ${totalText}${timelineClusterPartial(unitEntries, draft) ? ", partly plotted" : ""}`);
      for (const text of timelineIssueTexts(draft, issuePaths)) bits.push(`Issue: ${text}`);
      descNode.textContent = bits.join(". ");
    };
    group.updateDescription();
    // The hit lane spans the full plot height whether or not the overflow lane is drawn.
    const hitTop = TIMELINE_LANE_TOP;
    const hitGeometry = {
      x: part.hit0.toFixed(2),
      y: hitTop,
      width: (part.hit1 - part.hit0).toFixed(2),
      height: TIMELINE_PLOT_BOTTOM - hitTop
    };
    // Outlines follow the part's own bounds (not the hit interval trimmed by
    // neighbours). Wide parts are outlined just outside so edge bands stay visible;
    // thin parts get a ~6 px ring centred on them.
    // A wide part does not spill its outline into a thin neighbour (whose bands it
    // would cover); it is inflated only on sides that border another wide part or the chart edge.
    const pxUnit = TIMELINE_VIEW_WIDTH / chartPx;
    const partIndex = allParts.indexOf(part);
    const inflateLeft = allParts[partIndex - 1] && allParts[partIndex - 1].narrow ? 0 : pxUnit;
    const inflateRight = allParts[partIndex + 1] && allParts[partIndex + 1].narrow ? 0 : pxUnit;
    const outlineWidth = part.narrow
      ? Math.max(part.width, 6 * pxUnit)
      : part.width + inflateLeft + inflateRight;
    const outlineX = part.narrow
      ? Math.min(Math.max(part.x + part.width / 2 - outlineWidth / 2, 0), TIMELINE_VIEW_WIDTH - outlineWidth)
      : part.x - inflateLeft;
    const outlineGeometry = Object.assign({}, hitGeometry, {
      x: outlineX.toFixed(2),
      width: outlineWidth.toFixed(2)
    });
    group.appendChild(svgEl("rect", Object.assign({ class: "timeline-hit-area" }, hitGeometry)));
    for (const i of part.indices) buildBand(group, entries[i], xs[i], widths[i]);
    // Issue and focus outlines live in a final overlay (below) so no later band paints
    // over them, and focus is a separate layer from the validation outline.
    const outlineRect = svgEl("rect", Object.assign({ class: "timeline-outline" }, outlineGeometry));
    const focusRect = svgEl(
      "rect",
      Object.assign({ class: "timeline-focus-ring" }, outlineGeometry, {
        x: (outlineX - 2.5 * pxUnit).toFixed(2),
        y: hitTop - 3,
        width: (outlineWidth + 5 * pxUnit).toFixed(2),
        height: TIMELINE_PLOT_BOTTOM - hitTop + 6
      })
    );
    overlayRects.push(outlineRect, focusRect);
    group.outlineRect = outlineRect;

    const show = (event, anchorRect) => {
      const paint = (stepCap, issueCap, withHint) => {
        const rows = part.cluster
          ? timelineClusterDetails(unitEntries, draft, axisMax, basis, stepCap)
          : timelineStepDetails(entry, draft, axisMax);
        rows.push(...timelineIssueRows(draft, issuePaths, issueCap));
        if (anchorRect && withHint) {
          rows.push(h("div", { class: "tooltip-hint", text: "←/→ move between segments · Home/End first/last · Esc closes" }));
        }
        tooltip.style.left = "0px";
        tooltip.style.top = "0px";
        tooltip.replaceChildren(...rows);
        tooltip.hidden = false;
      };
      // Shed detail explicitly ("+N more") instead of clipping it: steps first,
      // then the key hint, then issues (never below one).
      const limit = window.innerHeight - 16;
      let stepCap = TIMELINE_TOOLTIP_MAX_STEPS;
      let issueCap = TIMELINE_TOOLTIP_MAX_ISSUES;
      paint(stepCap, issueCap, true);
      // scrollHeight, not offsetHeight: CSS caps the box, the content height is what must fit.
      while (part.cluster && tooltip.scrollHeight > limit && stepCap > 1) {
        stepCap -= 1;
        paint(stepCap, issueCap, true);
      }
      if (tooltip.scrollHeight > limit) paint(stepCap, issueCap, false);
      while (tooltip.scrollHeight > limit && issueCap > 1) {
        issueCap -= 1;
        paint(stepCap, issueCap, false);
      }
      anchorMode = anchorRect ? "keyboard" : "pointer";
      anchorGroup = group;
      if (event) {
        pointer.x = event.clientX;
        pointer.y = event.clientY;
      }
      lastShown = () =>
        anchorRect
          ? show(null, group.getBoundingClientRect())
          : show({ clientX: pointer.x, clientY: pointer.y }, null);
      placeTooltip(pointer.x, pointer.y, anchorRect);
    };
    showers.set(group, show);
    group.addEventListener("mouseenter", (event) => show(event, null));
    group.addEventListener("mousemove", (event) => {
      pointer.x = event.clientX;
      pointer.y = event.clientY;
      // Keyboard navigation may have replaced the tooltip since mouseenter.
      if (anchorGroup !== group || anchorMode !== "pointer") show(event, null);
      else placeTooltip(event.clientX, event.clientY, null);
    });
    group.addEventListener("mouseleave", () => {
      // Leaving a hovered segment must not dismiss the keyboard-focused segment's details.
      const active = document.activeElement;
      const focusedShow = showers.get(active);
      if (focusedShow && !dismissed && active.matches(":focus-visible")) {
        focusedShow(null, active.getBoundingClientRect());
      } else {
        tooltip.hidden = true;
      }
    });
    group.addEventListener("focus", () => {
      dismissed =
        timelineRestoringFocus &&
        (group.getAttribute("data-keys") || "").split(" ").includes(timelineDismissedKey);
      if (!timelineRestoringFocus) timelineFocusKey = group.getAttribute("data-key");
      if (!dismissed) timelineDismissedKey = null;
      for (const other of hitGroups) other.setAttribute("tabindex", other === group ? "0" : "-1");
      if (group.matches(":focus-visible")) {
        focusRect.classList.add("focus");
        const rect = group.getBoundingClientRect();
        if (!dismissed && timelineRestoringFocus && (rect.bottom < 0 || rect.top > window.innerHeight)) {
          // Restored while scrolled away: stay hidden until the segment returns to view.
          anchorMode = "keyboard";
          anchorGroup = group;
          hiddenByScroll = true;
        } else if (!dismissed) {
          show(null, rect);
        }
      }
    });
    group.addEventListener("blur", () => {
      focusRect.classList.remove("focus");
      tooltip.hidden = true;
      // Clear the anchor so the next pointer movement over a segment shows its tooltip again.
      anchorMode = null;
      anchorGroup = null;
    });
    hitGroups.push(group);
    svg.appendChild(group);
  }
  const overlay = svgEl("g", { class: "timeline-overlay", "aria-hidden": "true" });
  overlay.append(...overlayRects);
  svg.appendChild(overlay);
  timelineRelayout = () => {
    if (dismissed || anchorMode !== "keyboard" || !anchorGroup) return;
    if (tooltip.hidden && !hiddenByScroll) return;
    const rect = anchorGroup.getBoundingClientRect();
    if (rect.bottom < 0 || rect.top > window.innerHeight) {
      tooltip.hidden = true;
      hiddenByScroll = true;
    } else {
      hiddenByScroll = false;
      showers.get(anchorGroup)(null, rect);
    }
  };
  timelineRefreshTooltip = () => {
    if (!tooltip.hidden && lastShown) lastShown();
  };
  // Pointer tooltips would sit at stale coordinates after a resize; a keyboard tooltip
  // is re-anchored to its (moved) segment unless Escape dismissed it.
  timelineResizeTooltip = () => {
    if (anchorMode === "keyboard" && !dismissed && anchorGroup) {
      // Same visibility decision as scrolling: hide when off screen, restore when back.
      timelineRelayout();
      return;
    }
    if (tooltip.hidden) return;
    {
      tooltip.hidden = true;
      // Drop a stale pointer anchor so the next movement over a segment shows it again.
      if (anchorMode === "pointer") {
        anchorMode = null;
        anchorGroup = null;
      }
    }
  };
  hitGroups[0].setAttribute("tabindex", "0");
  svg.addEventListener("keydown", (event) => {
    const current = hitGroups.indexOf(document.activeElement);
    if (current < 0) return;
    if (event.key === "Escape") {
      dismissed = true;
      timelineDismissedKey = timelineFocusKey;
      tooltip.hidden = true;
      return;
    }
    let next = current;
    if (event.key === "ArrowRight") next = Math.min(hitGroups.length - 1, current + 1);
    else if (event.key === "ArrowLeft") next = Math.max(0, current - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = hitGroups.length - 1;
    else return;
    event.preventDefault();
    hitGroups[next].focus();
  });

  const axis = h("div", { class: "timeline-axis", "aria-hidden": "true" });
  const children = [heading];
  const unitLabel = optionLabel(INTENSITY_METRIC_OPTIONS, draft.primary_intensity || null);
  if (draft.primary_intensity) {
    heading.append(h("span", { class: "timeline-unit", text: ` · ${unitLabel}` }));
  }
  // Under 4 s the quarter ticks would round to repeated labels, so show tenths of a second.
  const formatTime =
    total < 4
      ? (value) => `${Math.round(value * 10) / 10} s`
      : Math.round(total) >= 3600
        ? formatHms
        : formatMmSs;
  // One unit for the whole distance axis (exact metres stay in the tooltips).
  const formatTick =
    basis.kind === "distance"
      ? (value) =>
          total >= 1000
            ? `${Math.round(value / 10) / 100} km`
            : total < 4
              ? `${Math.round(value * 10) / 10} m`
              : `${Math.round(value)} m`
      : formatTime;
  let durationText;
  if (stepCount > entries.length) durationText = ` · First ${entries.length} of ${stepCount} steps`;
  else if (equalWidths) durationText = " · No step lengths set";
  else if (basis.kind === "mixed") durationText = " · Mixed time and distance";
  else if (basis.kind === "time") durationText = ` · Total ${formatDuration(total)}${basis.estimated ? " (est.)" : ""}`;
  else durationText = ` · Total ${formatDistance(total)}`;
  heading.append(h("span", { class: "timeline-unit timeline-duration", text: durationText }));
  children.push(
    h("p", {
      id: "timeline-keyboard-hint",
      class: "sr-only",
      text:
        "Use left and right arrow keys to move between segments. Narrow repeats and adjacent short steps may be grouped into one segment. Home and End jump to the first and last segment. Escape closes the details."
    })
  );
  let emptyNote = null;
  const axisLabel = (cls, top, text) => {
    const node = h("span", { class: `timeline-axis-label ${cls}`, text });
    if (top !== null) node.style.top = `${top}px`;
    return node;
  };
  if (axisMax) {
    axis.append(
      axisLabel("timeline-axis-top", plotTop, timelineNumber(axisMax)),
      axisLabel("timeline-axis-mid", (plotTop + TIMELINE_PLOT_BOTTOM) / 2, timelineNumber(axisMax / 2)),
      axisLabel("timeline-axis-bottom", TIMELINE_PLOT_BOTTOM, "0")
    );
    if (clipped) axis.append(axisLabel("timeline-axis-lane", null, `>${timelineNumber(axisMax)}`));
  } else {
    // Inside the fixed-height chart box, so the first target never shifts the editor.
    emptyNote = h("p", { class: "muted timeline-empty-note", text: "No intensity targets to plot." });
  }
  const timeAxis = h("div", { class: "timeline-time-axis", "aria-hidden": "true" });
  for (const fraction of hasAxis ? [0, 0.25, 0.5, 0.75, 1] : []) {
    const label = h("span", { text: formatTick(total * fraction) });
    label.style.left = `${fraction * 100}%`;
    timeAxis.append(label);
  }
  children.push(h("div", { class: "timeline-chart" }, axis, svg, timeAxis, ...(emptyNote ? [emptyNote] : [])));
  // Always rendered so the editor below does not move when clipping toggles.
  let noteText = "";
  if (clipped) {
    const offScale = new Set();
    let offScaleEntries = 0;
    for (const entry of entries) {
      const range = timelineTargetRange(entry.step, draft.primary_intensity || null);
      if (range && range.max > axisMax) {
        offScale.add(entry.path);
        offScaleEntries += 1;
      }
    }
    const n = offScale.size;
    const limit = `${timelineNumber(axisMax)}${draft.primary_intensity ? ` ${unitLabel}` : ""}`;
    const tail = "shown above the scale";
    if (n === 1 && offScaleEntries > 1) {
      noteText = `1 repeated step (×${offScaleEntries}) exceeds ${limit}; ${tail}.`;
    } else if (n > 1 && offScaleEntries > n) {
      noteText = `${n} steps (${offScaleEntries} including repetitions) exceed ${limit}; ${tail}.`;
    } else {
      noteText = `${n} step${n === 1 ? "" : "s"} exceed${n === 1 ? "s" : ""} ${limit}; ${tail}.`;
    }
  }
  const noteNode = h("p", { class: `timeline-note${clipped ? "" : " timeline-note-empty"}`, text: noteText });
  const legendClasses = [];
  let hasDefault = false;
  let hasBlank = false;
  for (const entry of entries) {
    const cls = entry.step.intensity_class || "other";
    if (!legendClasses.includes(cls)) legendClasses.push(cls);
    const range = axisMax ? timelineTargetRange(entry.step, draft.primary_intensity || null) : null;
    if (range && range.isDefault) hasDefault = true;
    // A watt zone-1 default without athlete FTP, or a pace one before athlete zones load,
    // is unplotted but not "no target".
    const pendingDefault =
      (draft.primary_intensity === "watt" || draft.primary_intensity === "percentOfThresholdPace") &&
      !entry.step.target &&
      ["rest", "warmUp", "coolDown"].includes(entry.step.intensity_class);
    if (!range && !pendingDefault) hasBlank = true;
  }
  const legend = h("div", { class: "timeline-legend", "aria-hidden": "true" });
  for (const cls of legendClasses) {
    legend.append(
      h(
        "span",
        { class: "timeline-legend-item" },
        h("span", { class: `timeline-legend-swatch timeline-segment-${cls}` }),
        optionLabel(INTENSITY_CLASS_OPTIONS, cls)
      )
    );
  }
  // State keys always occupy their own row (hidden when unused), so editing the last
  // default/blank target never changes the legend's height and unused keys leave no gaps
  // between the class keys.
  const stateRow = h("div", { class: "timeline-legend-states" });
  legend.append(stateRow);
  {
    stateRow.append(
      h(
        "span",
        { class: `timeline-legend-item timeline-legend-state${hasDefault ? "" : " is-off"}` },
        h(
          "span",
          { class: "timeline-legend-default-pair" },
          h("span", { class: "timeline-legend-swatch timeline-legend-chip" }),
          h("span", { class: "timeline-legend-swatch timeline-legend-chip timeline-legend-default" })
        ),
        "Faded = zone target on upload"
      )
    );
  }
  {
    stateRow.append(
      h(
        "span",
        { class: `timeline-legend-item timeline-legend-state${hasBlank ? "" : " is-off"}` },
        h("span", { class: "timeline-legend-swatch timeline-legend-blank" }),
        "Blank = no target"
      )
    );
  }
  // Shown by applyIssueHighlights while the draft has validation issues.
  stateRow.append(
    h(
      "span",
      { class: "timeline-legend-item timeline-legend-state timeline-legend-issue is-off" },
      h("span", { class: "timeline-legend-swatch timeline-legend-issue-swatch" }),
      "Validation issue"
    )
  );
  // The caption is reserved below the legend so the legend stays attached to the chart.
  children.push(legend, noteNode);

  return h(
    "section",
    { id: "workout-timeline", class: "workout-timeline", "aria-label": "Workout steps" },
    ...children
  );
}

function refreshWorkoutTimeline() {
  hideWorkoutTooltip();
  const existing = document.getElementById("workout-timeline");
  if (!existing || !state.draft) return;
  // A resize re-renders the timeline; keep keyboard focus on the same segment.
  const active = document.activeElement;
  const focusKey =
    active && active.classList && active.classList.contains("timeline-segment") ? timelineFocusKey : null;
  existing.replaceWith(renderWorkoutTimeline(state.draft));
  applyIssueHighlights();
  if (focusKey) {
    // The focused entry may now sit inside a grouped segment, so match any of its keys.
    const next = [...document.querySelectorAll(".timeline-segment")].find((node) =>
      (node.getAttribute("data-keys") || "").split(" ").includes(focusKey)
    );
    if (next) {
      timelineRestoringFocus = true;
      next.focus({ preventScroll: true });
      timelineRestoringFocus = false;
    }
  }
}

function allStepsOf(draft) {
  const steps = [];
  if (!draft || !Array.isArray(draft.blocks)) return steps;
  for (const block of draft.blocks) {
    if (!block) continue;
    if (block.type === "step") {
      steps.push(block);
    } else if (block.type === "repeat" && Array.isArray(block.steps)) {
      for (const step of block.steps) steps.push(step);
    }
  }
  return steps;
}

function primaryUnitFor(primaryLength) {
  return primaryLength === "distance" ? "meter" : "second";
}

function makeEmptyStep() {
  const unit = primaryUnitFor(state.draft ? state.draft.primary_length : "duration");
  return {
    name: "",
    intensity_class: "active",
    length_unit: unit,
    length_value: unit === "meter" ? 100 : 60,
    open_duration: false,
    target: null,
    cadence: null,
    estimated_duration: null,
    send_off_seconds: null,
    eco_zone: null,
    recovery_kind: null,
    is_default_recovery: false
  };
}

function normalizeStep(step) {
  const normalized = step && typeof step === "object" ? step : {};
  return {
    name: typeof normalized.name === "string" ? normalized.name : "",
    intensity_class: normalized.intensity_class || "active",
    length_unit: normalized.length_unit === "meter" ? "meter" : "second",
    length_value: typeof normalized.length_value === "number" ? normalized.length_value : 0,
    open_duration: Boolean(normalized.open_duration),
    target: normalized.target || null,
    cadence: normalized.cadence || null,
    estimated_duration: normalized.estimated_duration || null,
    send_off_seconds: normalized.send_off_seconds === undefined ? null : normalized.send_off_seconds,
    eco_zone: normalized.eco_zone || null,
    recovery_kind: normalized.recovery_kind || null,
    is_default_recovery: Boolean(normalized.is_default_recovery)
  };
}

function normalizeDraft(raw) {
  const source = raw && typeof raw === "object" ? raw : {};
  const primaryLength = source.primary_length === "distance" ? "distance" : "duration";
  const draft = {
    title: typeof source.title === "string" ? source.title : "",
    sport: source.sport || null,
    description: typeof source.description === "string" ? source.description : null,
    primary_length: primaryLength,
    primary_intensity: source.primary_intensity || null,
    blocks: []
  };
  const blocks = Array.isArray(source.blocks) ? source.blocks : [];
  for (const block of blocks) {
    if (!block || typeof block !== "object") continue;
    if (block.type === "repeat") {
      const steps = Array.isArray(block.steps) ? block.steps.map(normalizeStep) : [];
      draft.blocks.push({
        type: "repeat",
        repetitions: typeof block.repetitions === "number" ? block.repetitions : 1,
        steps
      });
    } else {
      draft.blocks.push(Object.assign({ type: "step" }, normalizeStep(block)));
    }
  }
  return draft;
}

function isSignedIn(provider) {
  return state.models.statuses.some(
    (status) => status && status.provider === provider && status.signed_in
  );
}

function modelKey(provider, id) {
  return `${provider}/${id}`;
}

function enabledModels() {
  if (!state.models.loaded || state.models.checkFailed) return [];
  return state.models.options.filter(
    (option) => option && option.enabled && isSignedIn(option.provider)
  );
}

function modelLabel(provider, id) {
  const option = state.models.options.find(
    (item) => item && item.provider === provider && item.id === id
  );
  return option && option.label ? option.label : id;
}

function modelOptionNodes(models) {
  const nodes = [];
  for (const provider of PROVIDERS) {
    const group = models.filter((model) => model && model.provider === provider);
    if (!group.length) continue;
    const optgroup = h("optgroup", { label: PROVIDER_INFO[provider].signInLabel });
    for (const model of group) {
      optgroup.appendChild(
        h("option", {
          value: modelKey(provider, model.id),
          text: model.label ? model.label : model.id
        })
      );
    }
    nodes.push(optgroup);
  }
  return nodes;
}

function athleteById(id) {
  return state.tp.athletes.find((athlete) => athlete && athlete.id === id) || null;
}

function athleteDisplayName(id) {
  const athlete = athleteById(id);
  return athlete ? athlete.display_name : "—";
}

function expandedCount() {
  if (state.analysis && typeof state.analysis.expanded_step_count === "number") {
    return state.analysis.expanded_step_count;
  }
  if (!state.draft || !Array.isArray(state.draft.blocks)) return null;
  let total = 0;
  for (const block of state.draft.blocks) {
    if (!block) continue;
    if (block.type === "repeat") {
      const reps = typeof block.repetitions === "number" ? block.repetitions : 0;
      const count = Array.isArray(block.steps) ? block.steps.length : 0;
      total += reps * count;
    } else {
      total += 1;
    }
  }
  return total;
}

/* ---------- TrainingPeaks ---------- */

function renderTp() {
  const statusEl = document.getElementById("tp-status");
  const signInBtn = document.getElementById("tp-sign-in");
  const signOutBtn = document.getElementById("tp-sign-out");
  const retryBtn = document.getElementById("tp-retry");
  const actions = document.getElementById("tp-actions");
  const busyHint = document.getElementById("tp-busy-hint");
  const failed = Boolean(state.tp.failed) && state.tp.loaded && !state.tp.busy;
  if (state.tp.busy) {
    statusEl.textContent = "Working…";
  } else if (!state.tp.loaded) {
    statusEl.textContent = "Checking…";
  } else if (failed) {
    statusEl.textContent = "Couldn't check";
  } else if (state.tp.signedIn) {
    const count = state.tp.athletes.length;
    statusEl.textContent = `Signed in (${count} athlete${count === 1 ? "" : "s"})`;
  } else {
    statusEl.textContent = "Not signed in";
  }
  statusEl.className = failed
    ? "badge badge-default"
    : state.tp.loaded && state.tp.signedIn && !state.tp.busy
      ? "badge badge-ok"
      : "badge";
  signInBtn.disabled = state.tp.busy || state.tp.signedIn || !state.tp.loaded || failed;
  signOutBtn.disabled = state.tp.busy || !state.tp.signedIn;
  signInBtn.classList.toggle("hidden", state.tp.signedIn || !state.tp.loaded || failed);
  signOutBtn.classList.toggle("hidden", !state.tp.signedIn || !state.tp.loaded || failed);
  if (actions) actions.classList.toggle("hidden", !state.tp.loaded);
  if (retryBtn) {
    retryBtn.classList.toggle("hidden", !failed);
    retryBtn.disabled = state.tp.busy;
  }
  if (busyHint) busyHint.classList.toggle("hidden", !(state.tp.busy && !state.tp.signedIn));
  setText("tp-error", state.tpError || "");
}

let tpResyncInFlight = false;

function isTpAuthError(error) {
  return Boolean(
    error &&
      typeof error === "object" &&
      (error.kind === "credential_expired" || error.kind === "training_peaks_signed_out")
  );
}

function isModelAuthError(error) {
  if (!error || typeof error !== "object") return false;
  return error.kind === "model_signed_out" || error.kind === "oauth";
}

async function resyncAuthAfter(error) {
  if (!error || typeof error !== "object") return;
  if (isTpAuthError(error)) {
    if (tpResyncInFlight) return;
    tpResyncInFlight = true;
    try {
      await loadTpStatus();
      renderTp();
      renderAthlete();
      updateUploadState();
      renderUpload();
    } finally {
      tpResyncInFlight = false;
    }
    return;
  }
  if (isModelAuthError(error)) {
    await refreshModelStatus();
  }
}

async function loadTpStatus() {
  try {
    const roster = await invokeCore("trainingpeaks_status", {});
    state.tp.loaded = true;
    state.tp.failed = false;
    state.tpError = null;
    if (Array.isArray(roster)) {
      state.tp.signedIn = true;
      state.tp.athletes = roster;
      const keepId =
        state.athlete.id !== null && roster.some((athlete) => athlete.id === state.athlete.id)
          ? state.athlete.id
          : roster.length > 0
            ? roster[0].id
            : null;
      await setAthlete(keepId);
    } else {
      state.tp.signedIn = false;
      state.tp.athletes = [];
      await setAthlete(null);
    }
  } catch (error) {
    state.tp.loaded = true;
    state.tp.failed = true;
    state.tp.signedIn = false;
    state.tp.athletes = [];
    state.tpError = formatError(error);
    await setAthlete(null);
  }
  renderTp();
  renderAthlete();
  updateUploadState();
  renderUpload();
  notifyChatStatus();
}

function notifyChatStatus() {
  if (window.OpenPeaksChat && typeof window.OpenPeaksChat.onStatusChanged === "function") {
    window.OpenPeaksChat.onStatusChanged();
  }
}

async function onTpRetry() {
  if (state.tp.busy) return;
  const fromButton = document.activeElement === document.getElementById("tp-retry");
  state.tp.loaded = false;
  state.tp.failed = false;
  renderTp();
  await loadTpStatus();
  if (fromButton) {
    const target = state.tp.failed
      ? document.getElementById("tp-retry")
      : state.tp.signedIn
        ? document.getElementById("tp-sign-out")
        : document.getElementById("tp-sign-in");
    if (target && !target.classList.contains("hidden")) target.focus();
  }
}

async function onTpSignIn() {
  if (state.tp.busy) return;
  const fromButton = document.activeElement === document.getElementById("tp-sign-in");
  state.tp.busy = true;
  state.tp.failed = false;
  state.tpError = null;
  renderTp();
  if (fromButton) document.getElementById("tp-status").focus();
  try {
    const roster = await invokeCore("trainingpeaks_sign_in", {});
    state.tp.loaded = true;
    state.tp.failed = false;
    state.tp.signedIn = true;
    state.tp.athletes = Array.isArray(roster) ? roster : [];
    const keepId =
      state.athlete.id !== null &&
      state.tp.athletes.some((athlete) => athlete.id === state.athlete.id)
        ? state.athlete.id
        : state.tp.athletes.length > 0
          ? state.tp.athletes[0].id
          : null;
    await setAthlete(keepId);
  } catch (error) {
    if (!isCancellationError(error)) {
      state.tpError = formatError(error);
    }
  } finally {
    state.tp.busy = false;
    renderTp();
    renderAthlete();
    updateUploadState();
    renderUpload();
    const activeEl = document.activeElement;
    const statusEl = document.getElementById("tp-status");
    const focusLost = !activeEl || activeEl === document.body || activeEl === statusEl;
    if (fromButton && focusLost) {
      const next = state.tp.signedIn
        ? document.getElementById("tp-sign-out")
        : document.getElementById("tp-sign-in");
      if (next && !next.classList.contains("hidden")) next.focus();
    }
  }
}

async function onTpSignOut() {
  if (state.tp.busy) return;
  const fromButton = document.activeElement === document.getElementById("tp-sign-out");
  state.tp.busy = true;
  state.tp.failed = false;
  state.tpError = null;
  renderTp();
  if (fromButton) document.getElementById("tp-status").focus();
  try {
    await invokeCore("trainingpeaks_sign_out", {});
    state.tp.signedIn = false;
    state.tp.athletes = [];
    state.athlete.pickedDates = {};
    await setAthlete(null);
  } catch (error) {
    if (!isCancellationError(error)) {
      state.tpError = formatError(error);
    }
  } finally {
    state.tp.busy = false;
    renderTp();
    renderAthlete();
    updateUploadState();
    renderUpload();
    const activeEl = document.activeElement;
    const statusEl = document.getElementById("tp-status");
    const focusLost = !activeEl || activeEl === document.body || activeEl === statusEl;
    if (fromButton && focusLost) {
      const next = state.tp.signedIn
        ? document.getElementById("tp-sign-out")
        : document.getElementById("tp-sign-in");
      if (next && !next.classList.contains("hidden")) next.focus();
    }
  }
}

/* ---------- Athlete / date / start time ---------- */

function invalidateUploadForContextChange(options) {
  const keepGuard =
    Boolean(options && options.keepCreatedGuard) && maybeCreatedUploadError(state.upload.error);
  state.confirmOpen = false;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  if (!keepGuard) {
    state.upload.error = null;
    state.upload.failureMeta = null;
  }
  renderUpload();
  updateUploadState();
}

async function setAthlete(id) {
  const previousId = state.athlete.id;
  state.athlete.id = id;
  state.athlete.today = "";
  state.athlete.timeZone = "";
  state.athlete.zones = [];
  state.athlete.ftpWatts = null;
  state.athlete.date = id !== null ? state.athlete.pickedDates[id] || "" : "";
  state.athleteError = null;
  state.athlete.loadingContext = id !== null;
  state.athlete.contextLoaded = false;
  if (previousId !== id) closeDayDialog(false);
  if (id === null) {
    resetCalendarForSignOut();
    resetDayContext();
  } else if (previousId !== id) {
    resetCalendarForAthleteChange();
    resetDayContext();
  }
  // After the loading flags: zones are emptied, so an earlier refresh would plot the fixed fallback.
  refreshWorkoutTimeline();
  // Switching athlete and back must not drop a "may already be uploaded" warning.
  invalidateUploadForContextChange({ keepCreatedGuard: id !== null });
  renderAthlete();
  renderPromptState();
  if (id === null) {
    ensureCalendarWeek();
    ensureDayContext();
    return;
  }
  try {
    const context = await invokeCore("athlete_context", { athleteId: id });
    if (state.athlete.id !== id) return;
    state.athlete.timeZone = context && context.time_zone ? context.time_zone : "";
    state.athlete.zones = context && Array.isArray(context.zones) ? context.zones : [];
    state.athlete.ftpWatts =
      context && typeof context.ftp_watts === "number" ? context.ftp_watts : null;
    state.athlete.today =
      context && typeof context.default_date === "string" ? context.default_date : "";
    if (!state.athlete.pickedDates[id]) {
      state.athlete.date =
        context && typeof context.default_date === "string" ? context.default_date : "";
      const dateInput = document.getElementById("athlete-date");
      if (dateInput) dateInput.value = state.athlete.date;
    }
    state.athlete.contextLoaded = true;
  } catch (error) {
    if (state.athlete.id !== id) return;
    const message = formatError(error);
    state.athleteError = message;
    await resyncAuthAfter(error);
    // Re-apply only when the resync signed out (the overlay explains the empty select).
    if (!state.athleteError && (state.athlete.id === null || !state.tp.signedIn)) {
      state.athleteError = message;
    }
  } finally {
    if (state.athlete.id === id) state.athlete.loadingContext = false;
  }
  refreshWorkoutTimeline();
  renderAthlete();
  renderPromptState();
  updateUploadState();
  ensureCalendarWeek();
  ensureDayContext();
}

function athleteSelectPlaceholderText() {
  if (!state.tp.signedIn || state.tp.athletes.length === 0) {
    return !state.tp.loaded
      ? "Checking TrainingPeaks…"
      : state.tp.failed
        ? "TrainingPeaks check failed — Settings"
        : state.tp.signedIn
          ? "No athletes found"
          : "Sign in to TrainingPeaks";
  }
  return "Select an athlete";
}

/** Why the athlete, date and start time can't change right now; "" when they can. */
function targetLockReason() {
  if (state.build.running) return "Wait for the draft to finish building.";
  if (state.upload.running || state.confirmOpen) return "Finish or cancel the upload first.";
  return "";
}

function applyTargetLock() {
  const reason = targetLockReason();
  const noList = !state.tp.loaded || !state.tp.signedIn || state.tp.athletes.length === 0;
  const noAthlete = !state.tp.loaded || !state.tp.signedIn || state.athlete.id === null;
  for (const [id, unavailable] of [
    ["athlete-select", noList],
    ["calendar-athlete", noList],
    ["athlete-date", noAthlete],
    ["athlete-start-time", noAthlete]
  ]) {
    const control = document.getElementById(id);
    if (!control) continue;
    control.disabled = Boolean(reason) || unavailable;
    control.title = reason;
  }
  // The calendar has no upload panel to explain a disabled athlete menu.
  setText("calendar-lock", reason);
  applyDayLocks();
  renderDayDialog();
}

function fillAthleteSelect(select, placeholderText) {
  if (!select) return;
  const options = [];
  const placeholder = document.createElement("option");
  placeholder.value = "";
  placeholder.textContent = placeholderText;
  options.push(placeholder);
  if (state.tp.signedIn && state.tp.athletes.length > 0) {
    for (const athlete of state.tp.athletes) {
      const option = document.createElement("option");
      option.value = String(athlete.id);
      option.textContent = athlete.display_name;
      options.push(option);
    }
  }
  select.replaceChildren(...options);
  select.value = state.athlete.id !== null ? String(state.athlete.id) : "";
}

function renderAthlete() {
  const select = document.getElementById("athlete-select");
  const dateInput = document.getElementById("athlete-date");
  const startInput = document.getElementById("athlete-start-time");
  const placeholderText = athleteSelectPlaceholderText();
  fillAthleteSelect(select, placeholderText);
  fillAthleteSelect(document.getElementById("calendar-athlete"), placeholderText);
  const hasAthlete = state.tp.loaded && state.tp.signedIn && state.athlete.id !== null;
  applyTargetLock();
  dateInput.value = state.athlete.date || "";
  startInput.value = state.athlete.startTime || "";
  startInput.classList.toggle("has-value", Boolean(state.athlete.startTime));
  const tzParts = [];
  if (state.athlete.timeZone) {
    tzParts.push(`Athlete time zone: ${state.athlete.timeZone}`);
  }
  if (hasAthlete && !state.athlete.startTime) {
    tzParts.push("No start time set");
  }
  let tzText = "";
  if (state.athlete.loadingContext && !state.athlete.timeZone) {
    tzText = "Loading athlete time zone…";
  } else if (tzParts.length) {
    tzText = tzParts.join(" · ");
  }
  setText("athlete-tz", tzText);
  setText("athlete-error", state.athleteError || "");
  const retryBtn = document.getElementById("athlete-retry");
  if (retryBtn) {
    retryBtn.classList.toggle(
      "hidden",
      !(state.athleteError && state.athlete.id !== null && !state.athlete.loadingContext)
    );
  }
  renderCalendar();
  renderDayContext();
}

function onAthleteSelectChanged(select) {
  if (!select) return;
  const value = select.value;
  const id = value === "" ? null : Number(value);
  if (id !== null && !Number.isFinite(id)) return;
  if (id === state.athlete.id && !(id !== null && state.athleteError)) return;
  setAthlete(id).then(() => {
    renderAthlete();
    updateUploadState();
  });
}

function onAthleteSelectChange() {
  onAthleteSelectChanged(document.getElementById("athlete-select"));
}

function onCalendarAthleteSelectChange() {
  onAthleteSelectChanged(document.getElementById("calendar-athlete"));
}

function onAthleteRetry() {
  if (state.athlete.id === null || state.athlete.loadingContext) return;
  const select = document.getElementById("athlete-select");
  const fromButton = document.activeElement === document.getElementById("athlete-retry");
  if (fromButton && select) select.focus();
  setAthlete(state.athlete.id).then(() => {
    renderAthlete();
    updateUploadState();
    const retryBtn = document.getElementById("athlete-retry");
    if (fromButton && retryBtn && !retryBtn.classList.contains("hidden")) retryBtn.focus();
  });
}

function onDateChange() {
  selectAthleteDate(document.getElementById("athlete-date").value, { fromField: true });
}

/** Sets the workout date and shows that week in Plan & Calendar. */
function selectAthleteDate(day, options) {
  const fromField = Boolean(options && options.fromField);
  state.athlete.date = day;
  if (state.athlete.id !== null) {
    if (day) {
      state.athlete.pickedDates[state.athlete.id] = day;
    } else {
      delete state.athlete.pickedDates[state.athlete.id];
    }
  }
  // Writing back to the field while it is being typed in would disturb the caret.
  if (!fromField) document.getElementById("athlete-date").value = day;
  invalidateUploadForContextChange({ keepCreatedGuard: true });
  renderPromptState();
  if (isUsableDayContextDate(day) && mondayOfIso(day) !== displayedWeekStart()) {
    setCalendarWeekStart(mondayOfIso(day));
  } else {
    renderCalendar();
  }
  // Typing is debounced; a click on a day is already final.
  if (fromField) scheduleDayContext();
  else ensureDayContext();
}

function onStartTimeChange() {
  const startInput = document.getElementById("athlete-start-time");
  state.athlete.startTime = startInput.value;
  invalidateUploadForContextChange({ keepCreatedGuard: true });
  renderAthlete();
  renderPromptState();
}

/* ---------- Model accounts ---------- */

function organizationRepeatsEmail(organization, email) {
  if (!organization || !email) return false;
  return String(organization).toLowerCase().includes(String(email).toLowerCase());
}

function formatOrganization(organization, provider) {
  const text = String(organization || "").trim();
  if (!text) return "";
  if (provider === "openai-codex" && /^[a-z][a-z0-9_-]*$/.test(text)) {
    return `${text.charAt(0).toUpperCase()}${text.slice(1)} plan`;
  }
  return text;
}

let pendingModelFocusId = null;

function renderProviderModels(provider, info) {
  const options = state.models.options.filter(
    (option) => option && option.provider === provider
  );
  const labelCounts = new Map();
  for (const option of options) {
    const label = option.label ? String(option.label) : String(option.id);
    labelCounts.set(label, (labelCounts.get(label) || 0) + 1);
  }
  const refreshing = Boolean(state.models.refreshing[provider]);
  const block = h("div", { class: "account-models" });
  const refreshBtn = h("button", {
    type: "button",
    class: "btn small",
    id: `model-${info.rowId}-refresh`,
    "aria-label": `Refresh ${info.signInLabel} models`,
    text: "Refresh models"
  });
  refreshBtn.disabled = refreshing;
  refreshBtn.addEventListener("click", () => {
    void refreshProviderModels(provider);
  });
  block.appendChild(
    h(
      "div",
      { class: "model-block-head" },
      h("span", { class: "field-label", text: "Models" }),
      refreshBtn
    )
  );
  block.appendChild(
    h("p", {
      class: "muted model-refresh-status",
      id: `model-${info.rowId}-refresh-status`,
      role: "status",
      text: refreshing ? "Checking for models…" : ""
    })
  );
  block.appendChild(
    h("p", {
      class: "error model-block-error",
      id: `model-${info.rowId}-refresh-error`,
      role: "alert",
      text: state.models.refreshErrors[provider] || ""
    })
  );
  const group = h("fieldset", { class: "model-group" });
  group.appendChild(h("legend", { class: "sr-only", text: `${info.signInLabel} models` }));
  const list = h("div", { class: "model-options" });
  for (const option of options) {
    const key = modelKey(provider, option.id);
    const saving = Object.prototype.hasOwnProperty.call(state.models.saving, key);
    const checkboxId = `model-${info.rowId}-option-${option.id}`;
    const checkbox = h("input", {
      id: checkboxId,
      type: "checkbox",
      checked: saving ? Boolean(state.models.saving[key]) : Boolean(option.enabled),
      disabled: saving
    });
    checkbox.addEventListener("change", () => {
      void onModelToggle(provider, option.id, checkbox.checked);
    });
    const label = option.label ? String(option.label) : String(option.id);
    const metaBits = [];
    if (labelCounts.get(label) > 1) metaBits.push(option.id);
    if (option.listed === false) {
      metaBits.push(`No longer listed by ${info.signInLabel}`);
    }
    const textWrap = h("span", { class: "model-option-text" });
    textWrap.appendChild(h("span", { text: label }));
    if (metaBits.length) {
      textWrap.appendChild(
        h("span", { class: "model-option-meta", text: metaBits.join(" · ") })
      );
    }
    list.appendChild(h("label", { class: "field-check model-option", for: checkboxId }, checkbox, textWrap));
  }
  group.appendChild(list);
  block.appendChild(group);
  block.appendChild(
    h("p", {
      class: "hint model-models-helper",
      id: `model-${info.rowId}-models-helper`,
      text: "Checked models appear in the chat, Workout Builder and scheduled-task pickers."
    })
  );
  const anyEnabled = options.some((option) => option && option.enabled);
  block.appendChild(
    h("p", {
      class: "hint",
      id: `model-${info.rowId}-models-hint`,
      text: anyEnabled ? "" : `Turn on at least one model to use ${info.signInLabel}.`
    })
  );
  block.appendChild(
    h("p", {
      class: "error model-block-error",
      id: `model-${info.rowId}-models-error`,
      role: "alert",
      text: state.models.toggleErrors[provider] || ""
    })
  );
  return block;
}

function renderModel() {
  const pending = state.models.pending;
  const cancelBtn = document.getElementById("model-cancel-sign-in");
  const pendingEl = document.getElementById("model-pending");
  const loaded = state.models.loaded || state.models.statuses.length > 0;
  const checkFailed = Boolean(state.models.checkFailed);
  if (pending) {
    cancelBtn.classList.remove("hidden");
    cancelBtn.disabled = state.models.cancelling;
    pendingEl.classList.remove("hidden");
    pendingEl.textContent = `Waiting for browser sign-in to ${PROVIDER_INFO[pending].signInLabel}. Complete the flow in your browser, or cancel here.`;
  } else {
    cancelBtn.classList.add("hidden");
    pendingEl.classList.add("hidden");
    pendingEl.textContent = "";
  }
  const modelActions = document.getElementById("model-actions");
  if (modelActions) modelActions.classList.toggle("hidden", !pending);
  const retryBtn = document.getElementById("model-retry");
  if (retryBtn) {
    retryBtn.classList.toggle("hidden", !(loaded && checkFailed));
    retryBtn.disabled = Boolean(pending) || state.models.cancelling;
  }
  for (const provider of PROVIDERS) {
    const info = PROVIDER_INFO[provider];
    const btn = document.getElementById(`model-${info.rowId}-sign-in`);
    if (!btn) continue;
    const signedIn = !checkFailed && isSignedIn(provider);
    btn.disabled = Boolean(pending) || state.models.cancelling || !loaded || checkFailed;
    btn.classList.toggle("primary", !signedIn);
    setButtonLabel(
      btn,
      signedIn ? `Reconnect ${info.signInLabel}` : `Continue with ${info.signInLabel}`
    );
  }

  const accounts = document.getElementById("model-accounts");
  const active = document.activeElement;
  let restoreFocusId = null;
  if (active && active.id && accounts.contains(active)) {
    restoreFocusId = active.id;
  } else if ((!active || active === document.body) && pendingModelFocusId) {
    restoreFocusId = pendingModelFocusId;
  } else {
    pendingModelFocusId = null;
  }
  const rows = [];
  for (const provider of PROVIDERS) {
    const info = PROVIDER_INFO[provider];
    const status =
      state.models.statuses.find((item) => item && item.provider === provider) || null;
    const signedIn = !checkFailed && Boolean(status && status.signed_in);
    const row = h("div", { class: "account-row" });
    const left = h("div", { class: "account-main" });
    left.appendChild(
      h(
        "div",
        { class: "account-name" },
        h("span", { class: "account-model", text: info.signInLabel }),
        h("span", {
          class: `badge ${
            loaded && signedIn ? "badge-ok" : checkFailed ? "badge-default" : "badge-muted"
          }`,
          text: !loaded
            ? "Checking…"
            : checkFailed
              ? "Couldn't check"
              : signedIn
                ? "Signed in"
                : "Not signed in"
        })
      )
    );
    if (signedIn && status) {
      const identityBits = [];
      if (status.email) identityBits.push(status.email);
      if (status.organization && !organizationRepeatsEmail(status.organization, status.email)) {
        identityBits.push(formatOrganization(status.organization, provider));
      }
      if (identityBits.length) {
        left.appendChild(h("div", { class: "account-meta", text: identityBits.join(" · ") }));
      }
    }
    row.appendChild(left);
    const rowActions = h("div", { class: "row compact account-actions" });
    const signInBtn = document.getElementById(`model-${info.rowId}-sign-in`);
    if (signInBtn) rowActions.appendChild(signInBtn);
    if (signedIn) {
      const signOutBtn = h("button", {
        type: "button",
        class: "btn small",
        id: `model-${info.rowId}-sign-out`,
        "aria-label": `Sign out of ${info.signInLabel}`,
        text: "Sign out"
      });
      signOutBtn.disabled = Boolean(pending) || state.models.cancelling;
      signOutBtn.addEventListener("click", () => {
        onModelSignOut(provider);
      });
      rowActions.appendChild(signOutBtn);
    }
    if (rowActions.childElementCount) row.appendChild(rowActions);
    const entry = h("div", { class: "account-entry" });
    entry.appendChild(row);
    if (signedIn && loaded && !checkFailed) {
      entry.appendChild(renderProviderModels(provider, info));
    }
    rows.push(entry);
  }
  accounts.replaceChildren(...rows);
  if (restoreFocusId) {
    const focused = document.getElementById(restoreFocusId);
    if (focused && !focused.disabled) {
      focused.focus();
      pendingModelFocusId = null;
    } else if (focused) {
      pendingModelFocusId = restoreFocusId;
    } else {
      pendingModelFocusId = null;
    }
  }

  const providerSelect = document.getElementById("build-provider");
  if (providerSelect) {
    const enabled = enabledModels();
    let chosen = state.models.selected;
    if (!chosen && enabled.length > 0) {
      chosen = { provider: enabled[0].provider, id: enabled[0].id };
    }
    const valid =
      chosen &&
      enabled.some((model) => model.provider === chosen.provider && model.id === chosen.id);
    if (valid) {
      providerSelect.replaceChildren(...modelOptionNodes(enabled));
      providerSelect.value = modelKey(chosen.provider, chosen.id);
    } else {
      const placeholder = h("option", {
        value: "",
        text: "Choose a model",
        disabled: true,
        selected: true
      });
      providerSelect.replaceChildren(placeholder, ...modelOptionNodes(enabled));
      providerSelect.value = "";
    }
    providerSelect.disabled =
      Boolean(pending) ||
      state.models.cancelling ||
      !state.models.loaded ||
      checkFailed ||
      enabled.length === 0 ||
      !PROVIDERS.some((provider) => isSignedIn(provider));
  }
  setText("model-error", state.models.error || "");
  renderPromptState();
}

function hasPendingModelSaves() {
  return Object.keys(state.models.saving).length > 0;
}

function modelViewsChanged() {
  renderModel();
  updateUploadState();
  notifyChatStatus();
  if (window.OpenPeaksScheduled && typeof window.OpenPeaksScheduled.onStatusChanged === "function") {
    window.OpenPeaksScheduled.onStatusChanged();
  }
}

function maybeAutoRefreshModelsOnSettings() {
  if (state.activeTab !== "settings") return;
  if (!state.models.loaded || state.models.checkFailed) return;
  for (const provider of PROVIDERS) {
    if (!isSignedIn(provider)) continue;
    if (state.models.autoRefreshed[provider]) continue;
    state.models.autoRefreshed[provider] = true;
    void refreshProviderModels(provider);
  }
}

function requestModelReload() {
  state.models.reloadPending = true;
  if (!hasPendingModelSaves() && !state.models.reloadRunning) {
    void flushModelReload();
  }
}

async function flushModelReload() {
  if (state.models.reloadRunning || hasPendingModelSaves()) return;
  state.models.reloadPending = false;
  state.models.reloadRunning = true;
  const seq = state.models.optionsSeq;
  try {
    const list = await invokeCore("model_list", {});
    if (state.models.optionsSeq === seq && !hasPendingModelSaves()) {
      state.models.options = Array.isArray(list) ? list : [];
      state.models.optionsSeq += 1;
      modelViewsChanged();
    } else {
      state.models.reloadPending = true;
    }
  } catch (error) {
    // Keep the last known options when the re-read fails.
  } finally {
    state.models.reloadRunning = false;
    if (state.models.reloadPending && !hasPendingModelSaves()) {
      void flushModelReload();
    }
  }
}

async function refreshProviderModels(provider) {
  if (state.models.refreshing[provider]) return;
  state.models.refreshing[provider] = true;
  delete state.models.refreshErrors[provider];
  const seq = state.models.optionsSeq;
  renderModel();
  try {
    const list = await invokeCore("model_refresh", { provider });
    if (state.models.optionsSeq !== seq || hasPendingModelSaves()) {
      requestModelReload();
    } else {
      state.models.options = Array.isArray(list) ? list : [];
      state.models.optionsSeq += 1;
    }
  } catch (error) {
    state.models.refreshErrors[provider] =
      `Couldn't refresh the model list. ${formatError(error)}`;
  } finally {
    delete state.models.refreshing[provider];
    modelViewsChanged();
    if (state.models.reloadPending && !hasPendingModelSaves() && !state.models.reloadRunning) {
      void flushModelReload();
    }
  }
}

async function onModelToggle(provider, modelId, enabled) {
  const key = modelKey(provider, modelId);
  if (Object.prototype.hasOwnProperty.call(state.models.saving, key)) return;
  state.models.saving[key] = Boolean(enabled);
  delete state.models.toggleErrors[provider];
  const seq = state.models.optionsSeq;
  state.models.optionsSeq += 1;
  renderModel();
  try {
    const list = await invokeCore("model_set_enabled", {
      provider,
      model: modelId,
      enabled: Boolean(enabled)
    });
    if (state.models.optionsSeq !== seq + 1) {
      requestModelReload();
    } else {
      state.models.options = Array.isArray(list) ? list : [];
      state.models.optionsSeq += 1;
    }
  } catch (error) {
    state.models.toggleErrors[provider] = formatError(error);
    if (state.models.optionsSeq !== seq + 1) {
      requestModelReload();
    }
  } finally {
    delete state.models.saving[key];
    modelViewsChanged();
    if (state.models.reloadPending && !hasPendingModelSaves() && !state.models.reloadRunning) {
      void flushModelReload();
    }
  }
}

async function refreshModelStatus() {
  try {
    const [statusList, optionList] = await Promise.all([
      invokeCore("model_status", {}),
      invokeCore("model_list", {})
    ]);
    state.models.loaded = true;
    state.models.checkFailed = false;
    state.models.statuses = Array.isArray(statusList) ? statusList : [];
    state.models.options = Array.isArray(optionList) ? optionList : [];
    state.models.optionsSeq += 1;
    state.models.error = null;
    state.models.refreshErrors = {};
    state.models.toggleErrors = {};
  } catch (error) {
    state.models.loaded = true;
    state.models.checkFailed = true;
    state.models.error = formatError(error);
  }
  modelViewsChanged();
  if (state.models.loaded && !state.models.checkFailed) {
    maybeAutoRefreshModelsOnSettings();
  }
}

async function onModelRetry() {
  if (state.models.pending || state.models.cancelling) return;
  const fromButton = document.activeElement === document.getElementById("model-retry");
  state.models.loaded = false;
  state.models.checkFailed = false;
  renderModel();
  await refreshModelStatus();
  if (fromButton) {
    let target = null;
    if (state.models.checkFailed) {
      target = document.getElementById("model-retry");
    } else {
      const selected = state.models.selected;
      const provider =
        selected && isSignedIn(selected.provider)
          ? selected.provider
          : PROVIDERS.find((item) => isSignedIn(item));
      if (provider) {
        target = document.getElementById(`model-${PROVIDER_INFO[provider].rowId}-sign-in`);
      }
    }
    if (target && !target.classList.contains("hidden")) target.focus();
  }
}

async function onModelSignIn(provider) {
  if (state.models.pending) return;
  const signInBtn = document.getElementById(`model-${PROVIDER_INFO[provider].rowId}-sign-in`);
  const fromButton = document.activeElement === signInBtn;
  state.models.pending = provider;
  state.models.error = null;
  renderModel();
  if (fromButton) {
    const cancelBtn = document.getElementById("model-cancel-sign-in");
    if (cancelBtn) cancelBtn.focus();
  }
  try {
    await invokeCore("model_sign_in", { provider });
    await refreshModelStatus();
    if (!state.models.checkFailed) {
      state.models.autoRefreshed[provider] = true;
      void refreshProviderModels(provider);
    }
  } catch (error) {
    if (!isCancellationError(error)) {
      state.models.error = formatError(error);
    }
  } finally {
    if (state.models.pending === provider) state.models.pending = null;
    state.models.cancelling = false;
    renderModel();
    updateUploadState();
    const activeEl = document.activeElement;
    const cancelBtn = document.getElementById("model-cancel-sign-in");
    const focusLost = !activeEl || activeEl === document.body || activeEl === cancelBtn;
    if (fromButton && focusLost) {
      const next = document.getElementById(`model-${PROVIDER_INFO[provider].rowId}-sign-in`);
      if (next && !next.disabled) next.focus();
    }
  }
}

async function onCancelModelSignIn() {
  if (!state.models.pending || state.models.cancelling) return;
  state.models.cancelling = true;
  state.models.error = null;
  renderModel();
  try {
    await invokeCore("cancel_model_sign_in", {});
  } catch (error) {
    state.models.error = formatError(error);
  } finally {
    state.models.cancelling = false;
    renderModel();
  }
}

async function onModelSignOut(provider) {
  if (state.models.pending) return;
  const signOutId = `model-${PROVIDER_INFO[provider].rowId}-sign-out`;
  const fromButton = document.activeElement && document.activeElement.id === signOutId;
  state.models.error = null;
  renderModel();
  try {
    await invokeCore("model_sign_out", { provider });
    await refreshModelStatus();
  } catch (error) {
    state.models.error = formatError(error);
    renderModel();
  } finally {
    if (fromButton && document.activeElement === document.body) {
      const next = document.getElementById(`model-${PROVIDER_INFO[provider].rowId}-sign-in`);
      if (next && !next.disabled) next.focus();
    }
  }
}

/* ---------- Prompt / build ---------- */

function effectiveBuildModel() {
  if (state.models.selected) return state.models.selected;
  const first = enabledModels()[0];
  return first ? { provider: first.provider, id: first.id } : null;
}

function buildModelAvailable() {
  const chosen = effectiveBuildModel();
  if (!chosen) return false;
  return enabledModels().some(
    (model) => model.provider === chosen.provider && model.id === chosen.id
  );
}

function canBuildDraft() {
  return (
    !(state.athlete.id !== null && state.athlete.loadingContext) &&
    !state.confirmOpen &&
    !state.upload.running &&
    !state.build.running &&
    !state.speech.recording &&
    !state.speech.transcribing &&
    !state.speech.busy &&
    state.prompt.trim().length > 0 &&
    state.models.loaded &&
    !state.models.checkFailed &&
    buildModelAvailable()
  );
}

function buildDisabledHint() {
  if (state.build.running) return "";
  if (!state.models.loaded) return "";
  if (state.models.checkFailed) return "Couldn't check model accounts — see Settings.";
  if (!PROVIDERS.some((provider) => isSignedIn(provider))) {
    return "Sign in to a model account in Settings to build a workout.";
  }
  if (enabledModels().length === 0) return "No models are turned on.";
  if (!buildModelAvailable()) return "Choose a model.";
  if (state.speech.recording) return "Finish recording before building.";
  if (state.speech.transcribing) return "Wait for transcription to finish before building.";
  if (state.speech.busy) return "Wait for dictation to finish before building.";
  return "";
}

function autoGrowPrompt() {
  const promptInput = document.getElementById("prompt-input");
  if (!promptInput || promptInput.offsetParent === null) return;
  const minHeight = parseFloat(getComputedStyle(promptInput).minHeight) || 132;
  const cap = 420;
  promptInput.style.height = "auto";
  const next = Math.max(minHeight, Math.min(promptInput.scrollHeight, cap));
  promptInput.style.height = `${next}px`;
  promptInput.style.overflowY = promptInput.scrollHeight > cap ? "auto" : "hidden";
}

// Rewrapped text changes the height needed at the same character count, so
// re-measure whenever the prompt column width changes (window resize, sidebar,
// settings tab).
function watchPromptWidth() {
  const host = document.getElementById("prompt-section");
  if (!host || typeof ResizeObserver !== "function") return;
  let observedWidth = host.clientWidth;
  new ResizeObserver(() => {
    const width = host.clientWidth;
    if (Math.abs(width - observedWidth) < 2) return;
    observedWidth = width;
    autoGrowPrompt();
  }).observe(host);
}

function renderPromptState() {
  const buildBtn = document.getElementById("build-draft");
  const running = state.build.running;
  if (running) {
    // Keep focus on the button while building; aria-disabled blocks re-entry.
    buildBtn.disabled = false;
    buildBtn.setAttribute("aria-disabled", "true");
  } else {
    buildBtn.removeAttribute("aria-disabled");
    buildBtn.disabled = !canBuildDraft();
  }
  buildBtn.setAttribute("aria-busy", running ? "true" : "false");
  const promptSection = document.getElementById("prompt-section");
  if (promptSection) promptSection.setAttribute("aria-busy", running ? "true" : "false");
  const promptInput = document.getElementById("prompt-input");
  if (promptInput) promptInput.readOnly = running;
  const providerSelect = document.getElementById("build-provider");
  if (providerSelect) {
    providerSelect.disabled =
      running ||
      !state.models.loaded ||
      state.models.checkFailed ||
      Boolean(state.models.pending) ||
      state.models.cancelling ||
      enabledModels().length === 0 ||
      !PROVIDERS.some((provider) => isSignedIn(provider));
  }
  const settingsBtn = document.getElementById("build-settings");
  if (settingsBtn) {
    const noModelsOn =
      state.models.loaded &&
      !state.models.checkFailed &&
      PROVIDERS.some((provider) => isSignedIn(provider)) &&
      enabledModels().length === 0;
    settingsBtn.classList.toggle("hidden", !noModelsOn);
  }
  setButtonLabel(buildBtn, running ? "Building…" : "Build workout");
  setText("build-status", running ? "Building workout…" : "");
  setText("build-error", state.build.error || "");
  setText("build-hint", buildDisabledHint());
  renderDraftDiscard();
  autoGrowPrompt();
  renderSpeech();
}

async function onBuildDraft() {
  if (!canBuildDraft()) return;
  const chosen = effectiveBuildModel();
  if (!chosen) return;
  const startFocus = document.activeElement;
  const request = {
    provider: chosen.provider,
    model: chosen.id,
    prompt: state.prompt,
    athleteZones: state.athlete.zones,
    athleteFtpWatts: state.athlete.ftpWatts
  };
  const builtFor = state.athlete.contextLoaded ? state.athlete.id : null;
  state.draftEpoch += 1;
  const buildEpoch = state.draftEpoch;
  const buildApprovalId = state.draftApprovalId;
  let buildDiscarded = false;
  state.build.running = true;
  state.build.error = null;
  renderAthlete();
  renderSpeech();
  renderPromptState();
  updateUploadState();
  try {
    const result = await invokeCore("build_draft", request);
    if (state.draftEpoch !== buildEpoch || state.draftApprovalId !== buildApprovalId) {
      buildDiscarded = true;
      return;
    }
    state.draftEpoch += 1;
    if (state.analyzeTimer) {
      clearTimeout(state.analyzeTimer);
      state.analyzeTimer = null;
    }
    state.analyzeSeq += 1;
    state.draft = normalizeDraft(result && result.draft);
    state.draftAthleteId = builtFor;
    state.draftApprovalId = null;
    state.analysis = result && result.analysis ? result.analysis : null;
    state.analysisFresh = Boolean(state.analysis);
    state.analysisError = null;
    state.confirmOpen = false;
    state.upload.receipt = null;
    state.upload.receiptMeta = null;
    if (!maybeCreatedUploadError(state.upload.error)) {
      state.upload.error = null;
      state.upload.failureMeta = null;
    }
    renderEditor();
    renderAnalysis();
    renderUpload();
  } catch (error) {
    if (state.draftEpoch !== buildEpoch || state.draftApprovalId !== buildApprovalId) {
      buildDiscarded = true;
    } else {
      state.build.error = formatError(error);
      await resyncAuthAfter(error);
    }
  } finally {
    state.build.running = false;
    renderAthlete();
    renderSpeech();
    renderPromptState();
    updateUploadState();
    const focusStillHome =
      document.activeElement === startFocus || document.activeElement === document.body;
    if (!buildDiscarded && focusStillHome && !state.build.error && state.draft) {
      const target = document.getElementById("draft-heading");
      if (target) {
        target.setAttribute("tabindex", "-1");
        target.focus();
      }
    }
  }
}

/* ---------- Draft editing ---------- */

// Issue paths are positional, so an edit that shifts blocks or steps (a rerender)
// makes the previous result unusable until the new validation lands.
let analysisPathsStale = false;

function draftEdited(options) {
  const opts = options || {};
  const keepGuard = maybeCreatedUploadError(state.upload.error);
  state.confirmOpen = false;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  if (!keepGuard) {
    state.upload.error = null;
    state.upload.failureMeta = null;
  }
  state.analysisFresh = false;
  state.analysisError = null;
  if (opts.rerender) analysisPathsStale = true;
  if (opts.rerender && state.draft) renderEditor();
  else if (state.draft) refreshWorkoutTimeline();
  renderAnalysis();
  renderUpload();
  updateUploadState();
  scheduleAnalyze();
}

function scheduleAnalyze() {
  if (!state.draft) return;
  clearTimeout(state.analyzeTimer);
  const seq = ++state.analyzeSeq;
  state.analyzeTimer = setTimeout(async () => {
    state.analyzeTimer = null;
    if (!state.draft) return;
    const draftForRequest = state.draft;
    try {
      const analysis = await invokeCore("analyze_draft", { draft: draftForRequest });
      if (seq !== state.analyzeSeq) return;
      state.analysis = analysis;
      state.analysisFresh = true;
      state.analysisError = null;
      renderAnalysis();
      updateUploadState();
    } catch (error) {
      if (seq !== state.analyzeSeq) return;
      state.analysisError = formatError(error);
      state.analysisFresh = false;
      renderAnalysis();
      updateUploadState();
    }
  }, 150);
}

function selectControl(options, current, attrs, onChange) {
  const select = h("select", attrs);
  for (const option of options) {
    const node = document.createElement("option");
    node.value = option[0] === null || option[0] === undefined ? "" : String(option[0]);
    node.textContent = option[1];
    select.appendChild(node);
  }
  select.value =
    current === null || current === undefined ? "" : String(current);
  select.addEventListener("change", () => {
    const value = select.value === "" ? null : select.value;
    onChange(value, select);
  });
  return select;
}

function field(labelText, control, hintText) {
  const wrap = h("label", { class: "field" });
  wrap.appendChild(h("span", { class: "field-label", text: labelText }));
  wrap.appendChild(control);
  if (hintText) wrap.appendChild(h("span", { class: "hint", text: hintText }));
  return wrap;
}

function actionButton(labelText, onClick, options) {
  const opts = options || {};
  const iconOnly = Boolean(opts.icon && opts.iconOnly);
  const accessible = opts.ariaLabel || labelText;
  const button = h("button", {
    type: "button",
    class: iconOnly
      ? `icon-btn${opts.className ? ` ${opts.className}` : ""}`
      : `btn small${opts.className ? ` ${opts.className}` : ""}`
  });
  if (opts.icon) button.appendChild(icon(opts.icon));
  if (iconOnly) {
    button.setAttribute("aria-label", accessible);
    button.title = opts.title || accessible;
  } else if (opts.icon) {
    button.appendChild(h("span", { class: "btn-label", text: labelText }));
    if (opts.title) button.title = opts.title;
  } else {
    button.textContent = labelText;
    if (opts.title) button.title = opts.title;
  }
  if (opts.disabled) button.disabled = true;
  button.addEventListener("click", onClick);
  return button;
}

function makeRangeInputs(path, initialRange, onUpdate) {
  const minInput = h("input", {
    type: "number",
    step: "any",
    placeholder: "—",
    value: rangeToInput(initialRange, "min"),
    "data-path": `${path}.min`
  });
  const maxInput = h("input", {
    type: "number",
    step: "any",
    placeholder: "—",
    value: rangeToInput(initialRange, "max"),
    "data-path": `${path}.max`
  });
  // Inputs display rounded values, so each bound is tracked exactly here rather than
  // read back from the other input's text. A lone bound mirrors into both (a point
  // target); an empty pair clears the range.
  const finiteNumber = (value) => typeof value === "number" && Number.isFinite(value);
  const bounds = {
    min: initialRange && finiteNumber(initialRange.min) ? initialRange.min : null,
    max: initialRange && finiteNumber(initialRange.max) ? initialRange.max : null
  };
  // A lone bound mirrors into both draft values; point validation at the input
  // that actually supplied the value, not at the empty one.
  const syncPaths = () => {
    const lone = (bounds.min === null) !== (bounds.max === null);
    const supplier = bounds.min !== null ? minInput : maxInput;
    const empty = supplier === minInput ? maxInput : minInput;
    minInput.setAttribute("data-path", `${path}.min`);
    maxInput.setAttribute("data-path", `${path}.max`);
    minInput.removeAttribute("data-paths");
    maxInput.removeAttribute("data-paths");
    if (lone) {
      supplier.setAttribute("data-paths", `${path}.min ${path}.max`);
      empty.setAttribute("data-path", `${path}.unset`);
    }
  };
  syncPaths();
  const handlerFor = (key, input) => () => {
    // A partial entry the browser cannot parse (`-`, `1e`) reads as "" but is not a cleared field.
    if (input.validity && input.validity.badInput) return;
    const raw = input.value.trim();
    if (raw === "") {
      bounds[key] = null;
    } else {
      const value = Number(raw);
      if (!Number.isFinite(value)) return;
      bounds[key] = value;
    }
    syncPaths();
    const { min, max } = bounds;
    if (min !== null && max !== null) onUpdate({ min, max });
    else if (min !== null || max !== null) onUpdate({ min: min !== null ? min : max, max: min !== null ? min : max });
    else onUpdate(null);
  };
  const reformat = (key, input) => () => {
    if (bounds[key] !== null) input.value = rangeToInput(bounds, key);
  };
  minInput.addEventListener("input", handlerFor("min", minInput));
  maxInput.addEventListener("input", handlerFor("max", maxInput));
  minInput.addEventListener("blur", reformat("min", minInput));
  maxInput.addEventListener("blur", reformat("max", maxInput));
  return [minInput, maxInput];
}

// A structural edit rebuilds the editor; remember where keyboard focus was so it is not dropped.
let pendingEditorFocus = null;

function editorActionButton(labelText, ariaLabel, focusKey, onClick, options, attrs) {
  const button = actionButton(labelText, onClick, Object.assign({}, options, { ariaLabel }));
  if (ariaLabel && !button.hasAttribute("aria-label")) button.setAttribute("aria-label", ariaLabel);
  button.setAttribute("data-focus-key", focusKey);
  if (attrs) {
    for (const key of Object.keys(attrs)) button.setAttribute(key, attrs[key]);
  }
  return button;
}

function restoreEditorFocus(editor, request, activeKey, activePath) {
  let target = null;
  if (request && request.key) target = editor.querySelector(`[data-focus-key="${request.key}"]`);
  if (!target && request && request.path) target = editor.querySelector(`[data-path="${request.path}"]`);
  if (!target && activeKey) target = editor.querySelector(`[data-focus-key="${activeKey}"]`);
  if (!target && activePath) target = editor.querySelector(`[data-path="${activePath}"]`);
  if (target && (target.disabled || target.getAttribute("aria-disabled") === "true")) {
    const group = target.closest(".block-controls, .step-controls");
    target = group ? group.querySelector("button:not(:disabled):not([aria-disabled='true'])") : null;
  }
  if (!target && (request || activeKey)) {
    target = editor.querySelector('[data-focus-key="add-step-block"]');
  }
  if (target && typeof target.focus === "function") target.focus();
}

function draftDiscardBlocked() {
  return state.upload.running || state.confirmOpen || state.build.running;
}

function renderDraftDiscard() {
  const button = document.getElementById("draft-discard");
  if (!button) return;
  const visible = Boolean(state.draft);
  button.classList.toggle("hidden", !visible);
  button.disabled = !visible || draftDiscardBlocked();
}

function renderEditor() {
  const editor = document.getElementById("draft-editor");
  const draftSection = document.getElementById("draft-section");
  const uploadSection = document.getElementById("upload-section");
  renderDraftDiscard();
  if (!state.draft) {
    draftSection.hidden = true;
    uploadSection.hidden = true;
    hideWorkoutTooltip();
    editor.replaceChildren();
    editor.classList.add("hidden");
    return;
  }
  draftSection.hidden = false;
  uploadSection.hidden = false;
  hideWorkoutTooltip();
  editor.classList.remove("hidden");
  const draft = state.draft;
  const nodes = [];

  const titleInput = h("input", {
    type: "text",
    maxlength: "500",
    value: draft.title || "",
    "data-path": "title"
  });
  titleInput.addEventListener("input", () => {
    draft.title = titleInput.value;
    draftEdited();
  });

  const sportSelect = selectControl(
    SPORT_OPTIONS,
    draft.sport,
    { "data-path": "sport" },
    (value) => {
      draft.sport = value;
      draftEdited();
    }
  );

  const primaryLengthSelect = selectControl(
    PRIMARY_LENGTH_OPTIONS,
    draft.primary_length,
    { "data-path": "primary_length" },
    (value) => {
      draft.primary_length = value === "distance" ? "distance" : "duration";
      const unit = primaryUnitFor(draft.primary_length);
      for (const step of allStepsOf(draft)) {
        step.length_unit = unit;
        if (unit === "second") step.estimated_duration = null;
      }
      draftEdited({ rerender: true });
    }
  );

  const primaryIntensitySelect = selectControl(
    INTENSITY_METRIC_OPTIONS,
    draft.primary_intensity,
    { "data-path": "primary_intensity" },
    (value) => {
      draft.primary_intensity = value;
      // Step cards carry the unit in their headings and aria-labels, so rebuild them.
      draftEdited({ rerender: true });
      const next = document.querySelector('[data-path="primary_intensity"]');
      if (next) next.focus();
    }
  );

  const descriptionInput = h("textarea", {
    rows: "3",
    "data-path": "description"
  });
  descriptionInput.value = draft.description || "";
  descriptionInput.addEventListener("input", () => {
    draft.description = descriptionInput.value === "" ? null : descriptionInput.value;
    draftEdited();
  });

  const metaGrid = h(
    "div",
    { class: "form-grid" },
    field("Title", titleInput),
    field("Sport", sportSelect),
    field("Primary length", primaryLengthSelect),
    field("Primary intensity", primaryIntensitySelect)
  );
  nodes.push(h("div", { class: "card draft-meta" }, metaGrid, field("Description", descriptionInput)));
  nodes.push(renderWorkoutTimeline(draft));

  const blocksContainer = h("div", { class: "blocks" });
  const blocks = Array.isArray(draft.blocks) ? draft.blocks : [];
  blocks.forEach((block, blockIndex) => {
    if (!block) return;
    blocksContainer.appendChild(renderBlockCard(draft, block, blockIndex));
  });
  if (blocks.length === 0) {
    blocksContainer.appendChild(
      h("p", { class: "muted", text: "No blocks yet. Add a step or repeat block." })
    );
  }
  nodes.push(blocksContainer);

  const addStepBtn = actionButton(
    "Add step block",
    () => {
      draft.blocks.push(Object.assign({ type: "step" }, makeEmptyStep()));
      draftEdited({ rerender: true });
    },
    { icon: "add" }
  );
  addStepBtn.setAttribute("data-focus-key", "add-step-block");
  const addRepeatBtn = actionButton(
    "Add repeat block",
    () => {
      draft.blocks.push({
        type: "repeat",
        repetitions: 2,
        steps: [makeEmptyStep()]
      });
      draftEdited({ rerender: true });
    },
    { icon: "add" }
  );
  addRepeatBtn.setAttribute("data-focus-key", "add-repeat-block");
  nodes.push(h("div", { class: "row add-blocks" }, addStepBtn, addRepeatBtn));

  const active = document.activeElement;
  const activeKey = active && editor.contains(active) ? active.getAttribute("data-focus-key") : null;
  const activePath = active && editor.contains(active) ? active.getAttribute("data-path") : null;
  const focusRequest = pendingEditorFocus;
  pendingEditorFocus = null;
  editor.replaceChildren(...nodes);
  applyIssueHighlights();
  restoreEditorFocus(editor, focusRequest, activeKey, activePath);
}

function renderBlockCard(draft, block, blockIndex) {
  const isRepeat = block.type === "repeat";
  const blockTitle = `${isRepeat ? "Repeat block" : "Step block"} ${blockIndex + 1}`;
  const card = h("div", {
    class: isRepeat ? "card block repeat-block" : "card block",
    "data-path": `blocks[${blockIndex}]`,
    role: "group",
    "aria-label": blockTitle
  });

  const head = h("div", { class: "block-head" });
  head.appendChild(h("span", { class: "block-kind", text: blockTitle }));

  if (isRepeat) {
    const repsInput = h("input", {
      type: "number",
      min: "1",
      max: "100",
      step: "1",
      value: String(block.repetitions == null ? 1 : block.repetitions),
      "data-path": `blocks[${blockIndex}].repetitions`,
      class: "repeat-count"
    });
    repsInput.addEventListener("input", () => {
      block.repetitions = Math.max(1, Math.min(100, parseU32(repsInput.value, 1)));
      draftEdited();
    });
    // The draft stores whole numbers; show what is stored once editing ends.
    repsInput.addEventListener("blur", () => {
      repsInput.value = String(block.repetitions == null ? 1 : block.repetitions);
    });
    head.appendChild(
      h(
        "label",
        { class: "inline-field" },
        h("span", { class: "field-label", text: "Repetitions" }),
        repsInput
      )
    );
  }

  const controls = h("div", { class: "row compact block-controls" });
  controls.appendChild(
    editorActionButton(
      "Move up",
      `Move ${blockTitle} up`,
      `block:${blockIndex}:move-up`,
      () => {
        if (blockIndex <= 0) return;
        const blocks = draft.blocks;
        const moved = blocks[blockIndex - 1];
        blocks[blockIndex - 1] = blocks[blockIndex];
        blocks[blockIndex] = moved;
        pendingEditorFocus = { key: `block:${blockIndex - 1}:move-up` };
        draftEdited({ rerender: true });
      },
      { icon: "up", iconOnly: true, disabled: blockIndex === 0 }
    )
  );
  controls.appendChild(
    editorActionButton(
      "Move down",
      `Move ${blockTitle} down`,
      `block:${blockIndex}:move-down`,
      () => {
        const blocks = draft.blocks;
        if (blockIndex >= blocks.length - 1) return;
        const moved = blocks[blockIndex + 1];
        blocks[blockIndex + 1] = blocks[blockIndex];
        blocks[blockIndex] = moved;
        pendingEditorFocus = { key: `block:${blockIndex + 1}:move-down` };
        draftEdited({ rerender: true });
      },
      { icon: "down", iconOnly: true, disabled: blockIndex === draft.blocks.length - 1 }
    )
  );
  controls.appendChild(
    editorActionButton(
      "Duplicate",
      `Duplicate ${blockTitle}`,
      `block:${blockIndex}:duplicate`,
      () => {
        const copy = cloneValue(block);
        draft.blocks.splice(blockIndex + 1, 0, copy);
        pendingEditorFocus = { key: `block:${blockIndex + 1}:duplicate` };
        draftEdited({ rerender: true });
      },
      { icon: "duplicate", iconOnly: true }
    )
  );
  if (isRepeat) {
    const canConvert = Array.isArray(block.steps) && block.steps.length === 1;
    const convertHint = "Only a single-step repeat can convert to a step block";
    const convertBtn = editorActionButton(
      "Convert to step",
      canConvert ? `Convert ${blockTitle} to step` : `Convert ${blockTitle} to step (${convertHint})`,
      `block:${blockIndex}:convert`,
      () => {
        if (!canConvert) return;
        const only = block.steps[0];
        draft.blocks[blockIndex] = Object.assign({ type: "step" }, only);
        pendingEditorFocus = { key: `block:${blockIndex}:convert` };
        draftEdited({ rerender: true });
      },
      {
        icon: "convert",
        iconOnly: true,
        title: canConvert ? `Convert ${blockTitle} to step` : convertHint
      }
    );
    if (!canConvert) convertBtn.setAttribute("aria-disabled", "true");
    controls.appendChild(convertBtn);
  } else {
    controls.appendChild(
      editorActionButton(
        "Convert to repeat",
        `Convert ${blockTitle} to repeat`,
        `block:${blockIndex}:convert`,
        () => {
          const step = Object.assign({}, block);
          delete step.type;
          draft.blocks[blockIndex] = {
            type: "repeat",
            repetitions: 1,
            steps: [step]
          };
          pendingEditorFocus = { key: `block:${blockIndex}:convert` };
          draftEdited({ rerender: true });
        },
        { icon: "convert", iconOnly: true, title: `Convert ${blockTitle} to repeat` }
      )
    );
  }
  // Delete sits apart from the transform controls so a mis-click cannot drop a whole block.
  controls.appendChild(
    editorActionButton(
      "Delete",
      `Delete ${blockTitle}`,
      `block:${blockIndex}:delete`,
      () => {
        draft.blocks.splice(blockIndex, 1);
        if (draft.blocks.length > 0) {
          const nextIndex = Math.min(blockIndex, draft.blocks.length - 1);
          const nextBlock = draft.blocks[nextIndex];
          pendingEditorFocus = {
            path:
              nextBlock && nextBlock.type === "repeat"
                ? Array.isArray(nextBlock.steps) && nextBlock.steps.length > 0
                  ? `blocks[${nextIndex}].steps[0].name`
                  : `blocks[${nextIndex}].repetitions`
                : `blocks[${nextIndex}].name`
          };
        } else {
          pendingEditorFocus = { key: "add-step-block" };
        }
        draftEdited({ rerender: true });
      },
      { icon: "delete", iconOnly: true },
      { "data-action": "delete" }
    )
  );
  head.appendChild(controls);
  card.appendChild(head);

  if (isRepeat) {
    const steps = Array.isArray(block.steps) ? block.steps : [];
    const stepList = h("div", { class: "steps" });
    steps.forEach((step, stepIndex) => {
      const basePath = `blocks[${blockIndex}].steps[${stepIndex}]`;
      stepList.appendChild(renderStepCard(block, step, stepIndex, basePath, true));
    });
    if (steps.length === 0) {
      stepList.appendChild(h("p", { class: "muted", text: "This repeat has no steps." }));
    }
    const addStep = editorActionButton(
      "Add step",
      `Add step to ${blockTitle}`,
      `block:${blockIndex}:add-step`,
      () => {
        if (!Array.isArray(block.steps)) block.steps = [];
        block.steps.push(makeEmptyStep());
        draftEdited({ rerender: true });
      },
      { icon: "add" }
    );
    stepList.appendChild(h("div", { class: "row compact" }, addStep));
    card.appendChild(stepList);
  } else {
    card.appendChild(renderStepCard(null, block, 0, `blocks[${blockIndex}]`, false));
  }

  return card;
}

function renderStepCard(parentBlock, step, stepIndex, basePath, insideRepeat) {
  const pathMatch = /^blocks\[(\d+)\]/.exec(basePath);
  const blockIndex = pathMatch ? Number(pathMatch[1]) : 0;
  const stepTitle = insideRepeat
    ? `Step ${stepIndex + 1} of Repeat block ${blockIndex + 1}`
    : `Step in Step block ${blockIndex + 1}`;
  const card = h("div", {
    class: "card step",
    "data-path": basePath,
    role: "group",
    "aria-label": stepTitle
  });
  const head = h("div", { class: "step-head" });
  const kindWrap = h("div", { class: "step-kind-wrap" });
  kindWrap.appendChild(
    h("span", {
      class: "step-kind",
      text: insideRepeat ? `Step ${stepIndex + 1}` : "Step"
    })
  );
  let defaultBadge = null;
  if (step.is_default_recovery) {
    defaultBadge = h("span", { class: "badge badge-default", text: "Default recovery" });
    kindWrap.appendChild(defaultBadge);
  }
  head.appendChild(kindWrap);
  const edited = (options) => {
    if (step.is_default_recovery) {
      step.is_default_recovery = false;
      if (defaultBadge && defaultBadge.parentNode) defaultBadge.remove();
      defaultBadge = null;
    }
    draftEdited(options);
  };
  if (insideRepeat) {
    const controls = h("div", { class: "row compact step-controls" });
    const focusPrefix = `step:${blockIndex}:${stepIndex}`;
    controls.appendChild(
      editorActionButton(
        "Move up",
        `Move ${stepTitle} up`,
        `${focusPrefix}:move-up`,
        () => {
          if (stepIndex <= 0) return;
          const steps = parentBlock.steps;
          const moved = steps[stepIndex - 1];
          steps[stepIndex - 1] = steps[stepIndex];
          steps[stepIndex] = moved;
          pendingEditorFocus = { key: `step:${blockIndex}:${stepIndex - 1}:move-up` };
          draftEdited({ rerender: true });
        },
        { icon: "up", iconOnly: true, disabled: stepIndex === 0 }
      )
    );
    controls.appendChild(
      editorActionButton(
        "Move down",
        `Move ${stepTitle} down`,
        `${focusPrefix}:move-down`,
        () => {
          const steps = parentBlock.steps;
          if (stepIndex >= steps.length - 1) return;
          const moved = steps[stepIndex + 1];
          steps[stepIndex + 1] = steps[stepIndex];
          steps[stepIndex] = moved;
          pendingEditorFocus = { key: `step:${blockIndex}:${stepIndex + 1}:move-down` };
          draftEdited({ rerender: true });
        },
        { icon: "down", iconOnly: true, disabled: stepIndex === parentBlock.steps.length - 1 }
      )
    );
    controls.appendChild(
      editorActionButton(
        "Duplicate",
        `Duplicate ${stepTitle}`,
        `${focusPrefix}:duplicate`,
        () => {
          parentBlock.steps.splice(stepIndex + 1, 0, cloneValue(step));
          pendingEditorFocus = { key: `step:${blockIndex}:${stepIndex + 1}:duplicate` };
          draftEdited({ rerender: true });
        },
        { icon: "duplicate", iconOnly: true }
      )
    );
    controls.appendChild(
      editorActionButton(
        "Delete",
        `Delete ${stepTitle}`,
        `${focusPrefix}:delete`,
        () => {
          parentBlock.steps.splice(stepIndex, 1);
          if (parentBlock.steps.length > 0) {
            const nextIndex = Math.min(stepIndex, parentBlock.steps.length - 1);
            pendingEditorFocus = { path: `blocks[${blockIndex}].steps[${nextIndex}].name` };
          } else {
            pendingEditorFocus = { key: `block:${blockIndex}:add-step` };
          }
          draftEdited({ rerender: true });
        },
        { icon: "delete", iconOnly: true },
        { "data-action": "delete" }
      )
    );
    head.appendChild(controls);
  }
  card.appendChild(head);

  const nameInput = h("input", {
    type: "text",
    value: step.name || "",
    "data-path": `${basePath}.name`
  });
  nameInput.addEventListener("input", () => {
    step.name = nameInput.value;
    edited();
  });

  const classSelect = selectControl(
    INTENSITY_CLASS_OPTIONS,
    step.intensity_class,
    { "data-path": `${basePath}.intensity_class` },
    (value) => {
      step.intensity_class = value || "active";
      if (step.intensity_class !== "rest") {
        step.recovery_kind = null;
      }
      edited({ rerender: true });
    }
  );

  const lengthInput = h("input", {
    type: "number",
    min: "0",
    step: "1",
    value: String(step.length_value == null ? 0 : step.length_value),
    "data-path": `${basePath}.length_value`
  });
  const unitLabel = h("span", {
    class: "unit-label",
    title: step.length_unit === "meter" ? "meters" : "seconds",
    text: step.length_unit === "meter" ? "m" : "s"
  });
  const lengthHint = h("span", {
    class: "hint",
    text: step.length_unit === "second" ? `= ${formatDuration(step.length_value || 0)}` : ""
  });
  // The draft stores whole numbers; show what is stored once editing ends.
  lengthInput.addEventListener("blur", () => {
    lengthInput.value = String(step.length_value == null ? 0 : step.length_value);
  });
  lengthInput.addEventListener("input", () => {
    step.length_value = parseU32(lengthInput.value, 0);
    if (step.length_unit === "second") {
      lengthHint.textContent = `= ${formatDuration(step.length_value)}`;
    }
    edited();
  });

  const openCheckbox = h("input", {
    type: "checkbox",
    "data-path": `${basePath}.open_duration`
  });
  openCheckbox.checked = Boolean(step.open_duration);
  openCheckbox.addEventListener("change", () => {
    step.open_duration = openCheckbox.checked;
    edited();
  });

  const targetInputs = makeRangeInputs(
    `${basePath}.target`,
    step.target,
    (range) => {
      step.target = range;
      edited();
    }
  );

  const cadenceInputs = makeRangeInputs(
    `${basePath}.cadence`,
    step.cadence,
    (range) => {
      step.cadence = range;
      edited();
    }
  );

  const metric = state.draft ? state.draft.primary_intensity : null;
  const targetUnit = metric === "watt" ? "W" : metric ? optionLabel(INTENSITY_METRIC_OPTIONS, metric) : "";
  const targetOptional = ["rest", "warmUp", "coolDown"].includes(step.intensity_class);

  // Unit and optionality live in the pair heading so they stay visible next to the values.
  const rangeGroup = (title, unit, optional, inputs) => {
    const suffix = unit ? ` (${unit})` : "";
    inputs[0].setAttribute("aria-label", `${title} min${suffix}`);
    inputs[1].setAttribute("aria-label", `${title} max${suffix}`);
    return h(
      "div",
      { class: "form-grid range-grid", role: "group", "aria-label": title },
      h("span", {
        class: "field-label range-title",
        text: [title, unit, optional ? "optional" : ""].filter(Boolean).join(" · ")
      }),
      field("Min", inputs[0]),
      field("Max", inputs[1])
    );
  };

  const rowOne = h(
    "div",
    { class: "form-grid step-grid" },
    field("Step name", nameInput),
    field("Class", classSelect),
    h(
      "div",
      { class: "field-stack" },
      h(
        "label",
        { class: "field" },
        h("span", { class: "field-label", text: "Length" }),
        h("span", { class: "inline-value" }, lengthInput, unitLabel, lengthHint)
      ),
      h(
        "label",
        { class: "field-check" },
        openCheckbox,
        h("span", { class: "field-label", text: "Open duration" })
      )
    )
  );
  card.appendChild(rowOne);

  // Min/max pairs get their own row so they never interleave with the length fields.
  card.appendChild(
    h(
      "div",
      { class: "form-grid step-ranges" },
      rangeGroup("Target", targetUnit, targetOptional, targetInputs),
      rangeGroup("Cadence", "per min", true, cadenceInputs)
    )
  );

  const analytics = h("div", { class: "form-grid analytics-grid" });
  if (step.length_unit === "meter") {
    const estInputs = makeRangeInputs(
      `${basePath}.estimated_duration`,
      step.estimated_duration,
      (range) => {
        step.estimated_duration = range;
        edited();
      }
    );
    analytics.appendChild(field("Estimated duration min (sec)", estInputs[0]));
    analytics.appendChild(field("Estimated duration max (sec)", estInputs[1]));
  }

  const sendOffInput = h("input", {
    type: "number",
    min: "0",
    step: "1",
    placeholder: "optional",
    value:
      step.send_off_seconds === null || step.send_off_seconds === undefined
        ? ""
        : String(step.send_off_seconds),
    "data-path": `${basePath}.send_off_seconds`
  });
  sendOffInput.addEventListener("input", () => {
    step.send_off_seconds = parseOptionalU32(sendOffInput.value);
    edited();
  });
  analytics.appendChild(field("Send-off seconds (analytics only)", sendOffInput));

  const ecoSelect = selectControl(
    ECO_ZONE_OPTIONS,
    step.eco_zone,
    { "data-path": `${basePath}.eco_zone` },
    (value) => {
      step.eco_zone = value;
      edited();
    }
  );
  analytics.appendChild(field("ECO zone (analytics only)", ecoSelect));

  if (step.intensity_class === "rest") {
    const recoverySelect = selectControl(
      RECOVERY_KIND_OPTIONS,
      step.recovery_kind,
      { "data-path": `${basePath}.recovery_kind` },
      (value) => {
        step.recovery_kind = value;
        edited();
      }
    );
    analytics.appendChild(field("Recovery kind (analytics only)", recoverySelect));
  }
  card.appendChild(analytics);

  return card;
}

function pathOverlaps(issuePath, elementPath) {
  if (!issuePath || !elementPath) return false;
  if (issuePath === elementPath) return true;
  if (issuePath.startsWith(`${elementPath}.`) || issuePath.startsWith(`${elementPath}[`)) {
    return true;
  }
  if (elementPath.startsWith(`${issuePath}.`) || elementPath.startsWith(`${issuePath}[`)) {
    return true;
  }
  return false;
}

// Core reports limit violations against the whole range; narrow them to the bound
// the message names so only the offending input is ringed.
function issueHighlightPath(issue) {
  const path = issue && issue.path ? issue.path : "";
  const message = issue && issue.message ? issue.message : "";
  if (/\.(target|cadence)$/.test(path) && /must not exceed [\d.]+$/.test(message) && !/\bmin\b/.test(message)) {
    return `${path}.max`;
  }
  return path;
}

// Scroll to and focus the editor control behind an issue path; the same bound
// narrowing as the red ring is reused so the focused field is the ringed one.
function focusDraftPath(path) {
  const editor = document.getElementById("draft-editor");
  if (!editor || !path) return false;
  const highlight = issueHighlightPath({ path });
  const nodes = Array.from(editor.querySelectorAll("[data-path]")).filter(
    (node) => !node.classList.contains("timeline-segment")
  );
  const pathsOf = (node) =>
    (node.getAttribute("data-paths") || node.getAttribute("data-path") || "").split(" ").filter(Boolean);
  let target = nodes.find((node) =>
    pathsOf(node).some(
      (elementPath) =>
        elementPath === highlight ||
        elementPath.startsWith(`${highlight}.`) ||
        elementPath.startsWith(`${highlight}[`)
    )
  );
  if (!target) {
    // Structural issues (e.g. a whole repeat) fall back to the nearest enclosing card.
    let prefix = highlight;
    while (!target) {
      const next = prefix.replace(/(\.[A-Za-z_][A-Za-z0-9_]*|\[\d+\])$/, "");
      if (next === prefix) break;
      prefix = next;
      target = nodes.find((node) => pathsOf(node).includes(prefix));
    }
  }
  if (!target) target = editor.querySelector("input, select, textarea, button");
  if (!target) return false;
  if (!target.matches("input, select, textarea, button")) {
    target =
      target.querySelector("input, select, textarea") ||
      target.querySelector("button") ||
      target;
  }
  if (typeof target.focus !== "function") return false;
  if (!target.matches("input, select, textarea, button") && !target.hasAttribute("tabindex")) {
    target.setAttribute("tabindex", "-1");
  }
  target.scrollIntoView({ block: "center", behavior: "auto" });
  target.focus({ preventScroll: true });
  return true;
}

function applyIssueHighlights() {
  const editor = document.getElementById("draft-editor");
  if (!editor) return;
  const nodes = editor.querySelectorAll("[data-path]");
  for (const node of nodes) {
    node.classList.remove("issue", "issue-within");
    if (node.matches("input, select, textarea")) {
      node.removeAttribute("aria-invalid");
      node.removeAttribute("aria-describedby");
    }
  }
  // Keep the last result's highlights while the debounced recheck is running so
  // rings do not blink on every keystroke; after a structural edit the old paths
  // no longer describe the draft, so drop them until the new result lands.
  const issues =
    state.analysis && !analysisPathsStale && Array.isArray(state.analysis.issues)
      ? state.analysis.issues
      : [];
  const highlighted = issues.map((issue, index) => ({
    path: issueHighlightPath(issue),
    id: `analysis-issue-${index}`
  }));
  const paths = highlighted.map((item) => item.path);
  for (const node of nodes) {
    const elementPaths = (node.getAttribute("data-paths") || node.getAttribute("data-path") || "")
      .split(" ")
      .filter(Boolean);
    if (!paths.some((issuePath) => elementPaths.some((elementPath) => pathOverlaps(issuePath, elementPath)))) continue;
    // Cards ring only when the issue is on them or above them; a card that merely
    // contains the offending field gets a quiet marker so one ring points at the cause.
    const isCard = node.classList.contains("block") || node.classList.contains("step");
    const direct = paths.some((issuePath) =>
      elementPaths.some(
        (elementPath) =>
          elementPath === issuePath ||
          elementPath.startsWith(`${issuePath}.`) ||
          elementPath.startsWith(`${issuePath}[`)
      )
    );
    node.classList.add(isCard && !direct ? "issue-within" : "issue");
    if (node.matches("input, select, textarea")) {
      const describedBy = highlighted
        .filter((item) => elementPaths.some((elementPath) => pathOverlaps(item.path, elementPath)))
        .map((item) => item.id);
      node.setAttribute("aria-invalid", "true");
      if (describedBy.length) node.setAttribute("aria-describedby", describedBy.join(" "));
    }
  }
  const issueKey = editor.querySelector(".timeline-legend-issue");
  if (issueKey) {
    issueKey.classList.toggle("is-off", !editor.querySelector(".timeline-segment.issue"));
    // Keep the issue count visible next to the timeline key.
    const label = issues.length > 0 ? `${plural(issues.length, "Validation issue", "Validation issues")} (${issues.length})` : "Validation issue";
    const textNode = issueKey.lastChild;
    if (textNode && textNode.nodeType === 3 && textNode.textContent !== label) {
      textNode.textContent = label;
    }
  }
  for (const node of editor.querySelectorAll(".timeline-segment")) {
    if (node.outlineRect) node.outlineRect.classList.toggle("issue", node.classList.contains("issue"));
    const base = node.getAttribute("data-label");
    node.setAttribute("aria-label", node.classList.contains("issue") ? `${base}, has a validation issue` : base);
    if (typeof node.updateDescription === "function") node.updateDescription();
  }
  if (timelineRefreshTooltip) timelineRefreshTooltip();
}

/* ---------- Analysis rendering ---------- */

function metricCard(title, metric, formatter) {
  const card = h("div", { class: "metric-card" });
  card.appendChild(h("h3", { text: title }));
  if (metric && metric.status === "available" && metric.value) {
    const min = Number(metric.value.min);
    const max = Number(metric.value.max);
    let valueText = "—";
    if (Number.isFinite(min) && Number.isFinite(max)) {
      valueText = formatter(min, max);
    }
    const valueRow = h("div", { class: "metric-value-row" });
    valueRow.appendChild(h("span", { class: "metric-value", text: valueText }));
    if (metric.estimated) {
      valueRow.appendChild(h("span", { class: "badge badge-est", text: "Estimated" }));
    }
    card.appendChild(valueRow);
    if (title === "Density") {
      card.appendChild(h("p", { class: "hint", text: "Lower is denser." }));
    }
  } else {
    card.appendChild(h("p", { class: "metric-unavailable", text: "Unavailable" }));
    const reasons = metric && Array.isArray(metric.reasons) ? metric.reasons : [];
    if (reasons.length) {
      const list = h("ul", { class: "reasons" });
      for (const reason of reasons) {
        list.appendChild(h("li", { text: String(reason) }));
      }
      card.appendChild(list);
    }
  }
  return card;
}

function metricInfoDetails() {
  const details = h("details", { class: "metric-info" });
  details.appendChild(h("summary", { text: "Metric formulas" }));
  details.appendChild(
    h("p", {
      text:
        "Density = recovery seconds ÷ work seconds. For a lone Repeat block with exactly one non-Rest step and one Rest step, the uniform-session formula is rest ÷ work, including the conceptual final recovery. For every other layout, recovery is all Rest-step seconds except the final expanded Rest step. Warm-up, active, cool-down and other steps are work. Lower is denser."
    })
  );
  details.appendChild(
    h("p", {
      text:
        "ECO = Σ (step minutes × zone score × sport factor). Passive Rest steps are skipped; active recovery and every non-Rest step count with their own explicit ECO zone. Missing zones, an unknown recovery kind, missing distance time or an unsupported sport make ECO unavailable rather than showing a partial total."
    })
  );
  details.appendChild(
    h("p", {
      text:
        "Zone scores: A0 1 · A1 2 · A2 3 · ANT 4 · Above ANT 6 · MAP 9 · LAC CAP 15 · LAC POW 50."
    })
  );
  details.appendChild(
    h("p", { text: "Sport factors: Run 1.0 · Swim 0.75 · Bike/MTB 0.5." })
  );
  return details;
}

function issueFieldName(path) {
  const clean = String(path || "");
  if (/\.target$/.test(clean)) return "Target";
  if (/\.cadence$/.test(clean)) return "Cadence";
  if (/\.(length_value|length_unit)$/.test(clean)) return "Length";
  if (/\.repetitions$/.test(clean)) return "Repetitions";
  if (/\.steps$/.test(clean)) return "Steps";
  if (/\.name$/.test(clean)) return "Name";
  return "";
}

// Human name for an issue path, matching the timeline tooltip naming and adding
// the field, so raw data paths never reach the coach.
function issueSubject(draft, path) {
  const clean = String(path || "");
  const topLabels = {
    title: "Title",
    sport: "Sport",
    primary_length: "Primary length",
    primary_intensity: "Primary intensity",
    description: "Description",
    blocks: "Whole workout"
  };
  if (Object.prototype.hasOwnProperty.call(topLabels, clean)) return topLabels[clean];
  const base = timelineIssueSubject(draft, clean);
  const field = issueFieldName(clean);
  return field && base !== clean ? `${base} · ${field}` : base || "(draft)";
}

function issueList(draft, issues, kind) {
  const list = h("ul", { class: "issues-list" });
  issues.forEach((issue, index) => {
    const item = h("li", { id: `analysis-${kind}-${index}` });
    const button = h("button", { type: "button", class: "issue-link" });
    button.appendChild(
      h("span", { class: "issue-path", text: issueSubject(draft, issue && issue.path ? issue.path : "") })
    );
    button.appendChild(document.createTextNode(" "));
    button.appendChild(
      h("span", {
        class: "issue-message",
        text:
          issue && issue.message
            ? issue.message
            : kind === "warning"
              ? "review before upload"
              : "invalid"
      })
    );
    button.addEventListener("click", () => focusDraftPath(issueHighlightPath(issue || {})));
    item.appendChild(button);
    list.appendChild(item);
  });
  return list;
}

function plural(count, singular, pluralForm) {
  return count === 1 ? singular : pluralForm;
}

// Retry keeps its button mounted and disabled while a recheck is in flight so
// focus stays put; the last error text stays visible until the new result lands.
let analysisRetryPending = false;
let analysisLastError = "";
let analysisRetryFocus = false;

function renderAnalysis() {
  const container = document.getElementById("analysis");
  if (!state.draft) {
    container.classList.add("hidden");
    const live = document.getElementById("analysis-live");
    if (live && live.textContent) live.textContent = "";
    return;
  }
  container.classList.remove("hidden");
  const draft = state.draft;
  const analysis = state.analysis;
  const fresh = Boolean(analysis && state.analysisFresh);
  const stale = Boolean(analysis && !fresh);
  const wasRetrying = analysisRetryPending;
  if (fresh) {
    analysisRetryPending = false;
    analysisLastError = "";
    analysisPathsStale = false;
  } else if (state.analysisError) {
    analysisLastError = state.analysisError;
    analysisRetryPending = false;
  }
  // Dim only during the short analyzing pass; in the persistent error state the
  // "Previous…" title and the error line already mark the rows as stale.
  const dimStale = stale && !state.analysisError;
  const isDistance = draft.primary_length === "distance";
  let totalText = "—";
  if (analysis && typeof analysis.total_length === "number") {
    totalText = isDistance ? formatDistance(analysis.total_length) : formatHms(analysis.total_length);
  }
  const count = expandedCount();

  const summary = document.getElementById("analysis-summary");
  summary.replaceChildren(
    statBlock("Total length", totalText, null, stale),
    statBlock(
      "Steps incl. repeats",
      count === null ? "—" : String(count),
      "Counts each repetition of a repeat block as a step."
    )
  );

  const status = document.getElementById("analysis-status");
  const statusError = document.getElementById("analysis-error");
  const retryButton = document.getElementById("analysis-retry");
  const statusAnalyzing = document.getElementById("analysis-analyzing");
  const showError = Boolean(state.analysisError) || analysisRetryPending;
  const showAnalyzing = !fresh && !showError;
  status.classList.toggle("hidden", !showError && !showAnalyzing);
  statusError.classList.toggle("hidden", !showError);
  if (showError) setText("analysis-error-detail", ` ${state.analysisError || analysisLastError}`);
  retryButton.classList.toggle("hidden", !showError);
  retryButton.disabled = analysisRetryPending;
  statusAnalyzing.classList.toggle("hidden", !showAnalyzing);
  if (!retryButton.dataset.bound) {
    retryButton.dataset.bound = "1";
    retryButton.addEventListener("click", () => {
      if (!state.draft || analysisRetryPending) return;
      analysisRetryFocus = document.activeElement === retryButton;
      analysisRetryPending = true;
      state.analysisError = null;
      state.analysisFresh = false;
      const live = document.getElementById("analysis-live");
      // Clear so an identical failure message is announced again.
      if (live) live.textContent = "";
      renderAnalysis();
      updateUploadState();
      scheduleAnalyze();
    });
  }

  const issuesHost = document.getElementById("analysis-issues");
  const warningsHost = document.getElementById("analysis-warnings");
  const metricsHost = document.getElementById("analysis-metrics");
  const infoHost = document.getElementById("analysis-info");
  const issues = analysis && Array.isArray(analysis.issues) ? analysis.issues : [];
  const warnings = analysis && Array.isArray(analysis.warnings) ? analysis.warnings : [];

  issuesHost.replaceChildren();
  if (issues.length > 0) {
    if (!analysisPathsStale) {
      const box = h("div", { class: dimStale ? "issues-box is-stale" : "issues-box" });
      let titleText = `${plural(issues.length, "Validation issue", "Validation issues")} (${issues.length}) — upload is blocked until fixed`;
      if (state.analysisError) {
        titleText = `Previous validation ${plural(issues.length, "issue", "issues")} (${issues.length})`;
      }
      box.appendChild(h("p", { class: "issues-title", text: titleText }));
      box.appendChild(issueList(draft, issues, "issue"));
      issuesHost.appendChild(box);
    }
  } else if (analysis && !state.analysisError) {
    issuesHost.appendChild(
      h(
        "div",
        { class: dimStale ? "issues-box is-stale" : "issues-box" },
        h("p", { class: "ok-text", text: "No validation issues." })
      )
    );
  }

  warningsHost.replaceChildren();
  if (warnings.length > 0 && !analysisPathsStale) {
    const box = h("div", { class: dimStale ? "warnings-box is-stale" : "warnings-box" });
    const head = h("div", { class: "warnings-head" });
    head.appendChild(h("span", { class: "badge badge-default", text: "Default recovery" }));
    head.appendChild(
      h("p", {
        class: "warnings-title",
        text: state.analysisError
          ? `Previous review ${plural(warnings.length, "warning", "warnings")} (${warnings.length})`
          : `Review ${plural(warnings.length, "warning", "warnings")} (${warnings.length}) — upload is still allowed`
      })
    );
    box.appendChild(head);
    box.appendChild(issueList(draft, warnings, "warning"));
    warningsHost.appendChild(box);
  }

  metricsHost.replaceChildren();
  infoHost.replaceChildren();
  metricsHost.classList.toggle("is-stale", dimStale);
  const metrics = analysis && analysis.metrics && !state.analysisError ? analysis.metrics : null;
  if (metrics) {
    const grid = h("div", { class: "metrics-grid" });
    grid.appendChild(metricCard("Density", metrics.density, formatDensityRange));
    grid.appendChild(metricCard("ECO", metrics.eco, formatEcoRange));
    metricsHost.appendChild(grid);
    infoHost.appendChild(metricInfoDetails());
  }

  const live = document.getElementById("analysis-live");
  let announcement = "";
  if (state.analysisError) {
    announcement = `Validation failed. ${state.analysisError}`;
  } else if (fresh) {
    if (issues.length > 0) {
      announcement = `${plural(issues.length, "Validation issue", "Validation issues")} (${issues.length}) — upload is blocked until fixed`;
    } else if (warnings.length > 0) {
      announcement = `No validation issues. Review ${plural(warnings.length, "warning", "warnings")} (${warnings.length}).`;
    } else {
      announcement = "No validation issues.";
    }
  }
  // Only update when the outcome changes: not on every keystroke's Validating pass.
  if (announcement && live.textContent !== announcement) live.textContent = announcement;

  if (wasRetrying && !analysisRetryPending && analysisRetryFocus) {
    analysisRetryFocus = false;
    const active = document.activeElement;
    const focusStayed =
      !active || active === document.body || active === retryButton || status.contains(active);
    if (focusStayed) {
      if (state.analysisError) {
        retryButton.focus();
      } else {
        const nextIssue =
          issuesHost.querySelector(".issue-link") || warningsHost.querySelector(".issue-link");
        if (nextIssue) nextIssue.focus();
        else container.focus();
      }
    }
  }

  applyIssueHighlights();
}

function statBlock(label, value, title, staleValue) {
  return h(
    "div",
    { class: "stat", title: title || null },
    h("span", { class: "stat-label", text: label }),
    h("span", { class: staleValue ? "stat-value is-stale-value" : "stat-value", text: value })
  );
}

/* ---------- Upload ---------- */

function uploadReady() {
  const issues =
    state.analysis && Array.isArray(state.analysis.issues) ? state.analysis.issues : null;
  return (
    state.tp.signedIn &&
    state.athlete.id !== null &&
    Boolean(state.athlete.date) &&
    Boolean(state.draft) &&
    Boolean(state.analysis) &&
    state.analysisFresh &&
    issues !== null &&
    issues.length === 0 &&
    !state.upload.running &&
    !state.build.running &&
    !state.speech.recording &&
    !state.speech.transcribing &&
    !state.speech.busy
  );
}

function isCreateWorkoutTransport(error) {
  return Boolean(
    error &&
      error.kind === "transport" &&
      error.detail &&
      error.detail.endpoint === "create-workout"
  );
}

function isCreateWorkoutServerError(error) {
  if (!error || error.kind !== "request") return false;
  const detail = error.detail && typeof error.detail === "object" ? error.detail : {};
  return detail.endpoint === "create-workout" && Number(detail.status) >= 500;
}

function isCreateWorkoutUncertainTransport(error) {
  if (!isCreateWorkoutTransport(error)) return false;
  return String(error.detail.reason || "").toLowerCase() !== "connect";
}

function maybeCreatedUploadError(error) {
  if (!error) return false;
  return (
    error.kind === "readback_mismatch" ||
    error.kind === "created_unverified" ||
    isCreateWorkoutUncertainTransport(error) ||
    isCreateWorkoutServerError(error)
  );
}

function definitelyCreatedUploadError(error) {
  return Boolean(error && (error.kind === "readback_mismatch" || error.kind === "created_unverified"));
}

function transportCause(error, options) {
  const detail = error && error.detail && typeof error.detail === "object" ? error.detail : {};
  if (options && options.outcomeUnknown) {
    const reason = describeTransportFailure(detail.reason);
    return `${reason.charAt(0).toUpperCase()}${reason.slice(1)}.`;
  }
  const source = errorSourceLabel(detail.endpoint);
  return `${source} could not be reached: ${describeTransportFailure(detail.reason)}.`;
}

function describeReadbackFailure(reason) {
  const text = String(reason == null ? "" : reason).trim();
  let match = /^readback returned HTTP (\d+)$/.exec(text);
  if (match) {
    return `TrainingPeaks returned HTTP ${match[1]} when the workout was checked.`;
  }
  match = /^readback network failure \((.+)\)$/.exec(text);
  if (match) {
    return `Checking the workout failed: ${describeTransportFailure(match[1])}.`;
  }
  match = /^readback response unreadable \((.+)\)$/.exec(text);
  if (match) {
    return `TrainingPeaks returned a response OpenPeaks could not read when the workout was checked (${match[1]}).`;
  }
  switch (text) {
    case "create response was not valid JSON":
      return "The response from TrainingPeaks was not valid JSON.";
    case "create response carried no workoutId":
      return "The response from TrainingPeaks did not include a workout ID.";
    case "TrainingPeaks sign-in expired during readback":
      return "TrainingPeaks sign-in expired while the workout was checked.";
    case "readback was rate limited":
      return "TrainingPeaks limited requests while the workout was checked.";
    case "readback failed":
      return "The workout could not be checked in TrainingPeaks.";
    default: {
      if (!text) return "";
      const sentence = ensureSentence(text);
      return `${sentence.charAt(0).toUpperCase()}${sentence.slice(1)}`;
    }
  }
}

function ensureSentence(text) {
  const value = String(text == null ? "" : text).trim();
  if (!value) return value;
  return /[.!?]$/.test(value) ? value : `${value}.`;
}

function updateUploadState() {
  const button = document.getElementById("upload-button");
  const hint = document.getElementById("upload-hint");
  const issues =
    state.analysis && Array.isArray(state.analysis.issues) ? state.analysis.issues : [];
  let reason = "";
  if (!state.tp.signedIn) {
    reason = "Sign in to TrainingPeaks in Settings to upload.";
  } else if (state.athlete.id === null) {
    reason = "Choose an athlete.";
  } else if (!state.athlete.date) {
    reason = "Choose a date.";
  } else if (state.analysisError) {
    reason = "Validation failed. Choose Retry validation or edit the draft.";
  } else if (!state.analysis || !state.analysisFresh) {
    reason = "Validating draft…";
  } else if (issues.length > 0) {
    reason = "Resolve validation issues before uploading.";
  } else if (state.build.running) {
    reason = "Finish building the current draft before uploading.";
  } else if (state.speech.recording || state.speech.transcribing || state.speech.busy) {
    reason = "Finish dictation before uploading.";
  }
  const ready =
    reason === "" &&
    !state.upload.running &&
    !state.confirmOpen &&
    !state.build.running &&
    !state.speech.recording &&
    !state.speech.transcribing &&
    !state.speech.busy;
  button.disabled = !ready;
  let hintText = reason;
  if (!hintText && !state.upload.running && !state.confirmOpen) {
    if (definitelyCreatedUploadError(state.upload.error)) {
      hintText =
        "The previous upload created this workout in TrainingPeaks. Check it there before uploading again.";
    } else if (maybeCreatedUploadError(state.upload.error)) {
      hintText =
        "The previous upload may have created this workout in TrainingPeaks. Check it there before uploading again.";
    } else {
      hintText =
        "Upload opens a confirmation before anything is sent to TrainingPeaks.";
    }
  }
  if (hint.textContent !== hintText) hint.textContent = hintText;
  renderDraftDiscard();
  const hasTarget = state.draft && state.athlete.id !== null && state.athlete.date;
  setText(
    "upload-target",
    hasTarget
      ? `Uploads to ${athleteDisplayName(state.athlete.id)} on ${formatSummaryDay(state.athlete.date)}.`
      : ""
  );
  setText("upload-warning", draftAthleteWarning());
  applyTargetLock();
}

function draftAthleteWarning() {
  const built = state.draftAthleteId;
  const target = state.athlete.id;
  if (!state.draft || built === null || target === null || built === target) return "";
  return `Built with ${athleteDisplayName(built)}’s zones. It will upload to ${athleteDisplayName(target)}.`;
}

function snapshotMeta() {
  return {
    athleteName: athleteDisplayName(state.athlete.id),
    day: state.athlete.date,
    startTime: state.athlete.startTime || null,
    title: state.draft ? state.draft.title || "" : "",
    expandedSteps: expandedCount()
  };
}

function formatSummaryDay(day) {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day || "");
  if (!match) return day || "—";
  const date = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  if (Number.isNaN(date.getTime())) return day;
  return date.toLocaleDateString(undefined, {
    weekday: "short",
    year: "numeric",
    month: "short",
    day: "numeric"
  });
}

function formatSummaryTime(time) {
  if (!time) return "Not set";
  const match = /^(\d{2}):(\d{2})$/.exec(time);
  if (!match) return time;
  return window.OpenPeaksTime.formatClock(Number(match[1]), Number(match[2]));
}

function summaryList(meta) {
  const list = h("dl", { class: "summary-list" });
  const rows = [
    ["Athlete", meta.athleteName || "—"],
    ["Date", formatSummaryDay(meta.day)],
    ["Start time", formatSummaryTime(meta.startTime)],
    ["Title", meta.title || "(untitled)"],
    ["Steps", meta.expandedSteps == null ? "—" : String(meta.expandedSteps)]
  ];
  for (const row of rows) {
    list.appendChild(h("dt", { text: row[0] }));
    list.appendChild(h("dd", { text: row[1] }));
  }
  return list;
}

function renderReceipt(receipt, meta) {
  const box = h("div", { class: "result success-box" });
  box.appendChild(h("h3", { text: "Uploaded to TrainingPeaks" }));
  box.appendChild(
    h("p", {
      text: `TrainingPeaks workout ID ${receipt.workout_id} was added to the athlete's calendar.`
    })
  );
  const merged = {
    athleteName: meta ? meta.athleteName : athleteDisplayName(receipt.athlete_id),
    day: receipt.day || (meta ? meta.day : ""),
    startTime:
      receipt.start_time !== undefined && receipt.start_time !== null
        ? receipt.start_time
        : meta
          ? meta.startTime
          : null,
    title: receipt.title || (meta ? meta.title : ""),
    expandedSteps:
      typeof receipt.expanded_step_count === "number"
        ? receipt.expanded_step_count
        : meta
          ? meta.expandedSteps
          : null
  };
  box.appendChild(summaryList(merged));
  if (isValidIsoDay(merged.day)) {
    const view = h("button", { class: "btn small", type: "button", text: "View in calendar" });
    view.addEventListener("click", () => {
      if (mondayOfIso(merged.day) !== displayedWeekStart()) {
        setCalendarWeekStart(mondayOfIso(merged.day));
      }
      switchTab("calendar");
      document.getElementById("tab-calendar").focus();
    });
    box.appendChild(view);
  }
  return box;
}

const READBACK_HEADER_DIFFS = {
  athleteId: "Athlete differs",
  workoutDay: "Date differs",
  title: "Title differs",
  workoutTypeValueId: "Sport differs",
  startTimePlanned: "Start time differs",
  structure: "Workout structure differs"
};

function humanizeReadbackDiff(diff) {
  const text = String(diff);
  if (Object.prototype.hasOwnProperty.call(READBACK_HEADER_DIFFS, text)) {
    return READBACK_HEADER_DIFFS[text];
  }
  let match = /^step (\d+): (target|cadence) (min|max) (.+) != (.+)$/.exec(text);
  if (match) {
    return `Step ${match[1]} ${match[2]} ${match[3]}: TrainingPeaks has ${match[4]}, draft has ${match[5]}`;
  }
  match = /^step (\d+): (target|cadence) (min|max) missing on server$/.exec(text);
  if (match) {
    return `Step ${match[1]} ${match[2]} ${match[3]} is missing in TrainingPeaks`;
  }
  match = /^step (\d+): (intensity class|length value|length unit) (.+) != (.+)$/.exec(text);
  if (match) {
    return `Step ${match[1]} ${match[2]}: TrainingPeaks has ${match[3]}, draft has ${match[4]}`;
  }
  match = /^step (\d+): openDuration (.+) != (.+)$/.exec(text);
  if (match) {
    return `Step ${match[1]} open duration: TrainingPeaks has ${match[2]}, draft has ${match[3]}`;
  }
  match = /^step (\d+): (.+) missing on server$/.exec(text);
  if (match) {
    return `Step ${match[1]} ${match[2]} is missing in TrainingPeaks`;
  }
  match = /^step (\d+): (.+) unexpected on server$/.exec(text);
  if (match) {
    return `Step ${match[1]} ${match[2]}: TrainingPeaks has a value the draft does not`;
  }
  match = /^primaryLengthMetric (.+) != (.+)$/.exec(text);
  if (match) {
    return `Primary length: TrainingPeaks has ${match[1]}, draft has ${match[2]}`;
  }
  match = /^primaryLengthMetric missing on server \(expected (.+)\)$/.exec(text);
  if (match) {
    return `Primary length is missing in TrainingPeaks (draft has ${match[1]})`;
  }
  match = /^primaryIntensityMetric (.+) != (.+)$/.exec(text);
  if (match) {
    return `Primary intensity: TrainingPeaks has ${match[1]}, draft has ${match[2]}`;
  }
  match = /^primaryIntensityMetric missing on server \(expected (.+)\)$/.exec(text);
  if (match) {
    return `Primary intensity is missing in TrainingPeaks (draft has ${match[1]})`;
  }
  match = /^server has (\d+) expanded steps, draft has (\d+)$/.exec(text);
  if (match) {
    return `TrainingPeaks has ${match[1]} steps, draft has ${match[2]}`;
  }
  if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(text)) {
    return `${humanize(text)} differs`;
  }
  return text;
}

function renderUploadFailure(failure) {
  const error = failure.err;
  const meta = failure.meta;
  const box = h("div", {
    class: "result error-box",
    tabindex: "-1"
  });
  if (error && error.kind === "readback_mismatch") {
    const detail = error.detail && typeof error.detail === "object" ? error.detail : {};
    const id =
      detail.workout_id == null ? "the workout" : `workout ID ${detail.workout_id}`;
    box.appendChild(h("h3", { text: "Uploaded — details differ" }));
    box.appendChild(
      h("p", {
        text: `TrainingPeaks created ${id}, but its stored details differ from your draft. The workout is on the athlete's calendar; check it in TrainingPeaks before uploading again.`
      })
    );
    const diffs = Array.isArray(detail.differences) ? detail.differences : [];
    if (diffs.length) {
      box.appendChild(h("p", { class: "field-label", text: "Differences" }));
      const list = h("ul", { class: "diff-list" });
      for (const diff of diffs) {
        list.appendChild(h("li", { text: humanizeReadbackDiff(diff) }));
      }
      box.appendChild(list);
    }
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  if (error && error.kind === "created_unverified") {
    const detail = error.detail && typeof error.detail === "object" ? error.detail : {};
    const hasId = detail.workout_id != null;
    box.appendChild(h("h3", { text: "Uploaded — not verified" }));
    box.appendChild(
      h("p", {
        text: hasId
          ? `TrainingPeaks created workout ID ${detail.workout_id}, but the saved workout could not be confirmed. It is on the athlete's calendar; check it in TrainingPeaks before uploading again.`
          : "TrainingPeaks created the workout, but its ID could not be confirmed. It is on the athlete's calendar; check it in TrainingPeaks before uploading again."
      })
    );
    const reasonText = describeReadbackFailure(detail.reason);
    if (reasonText) {
      box.appendChild(h("p", { class: "muted", text: reasonText }));
    }
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  if (error && error.kind === "transport") {
    const uncertain = isCreateWorkoutUncertainTransport(error);
    if (uncertain) {
      box.appendChild(h("h3", { text: "Upload outcome unknown" }));
      box.appendChild(
        h("p", {
          text: "The workout may or may not have been created. Check your connection and TrainingPeaks before trying again."
        })
      );
    } else {
      box.appendChild(h("h3", { text: "Upload failed" }));
      box.appendChild(
        h("p", {
          text: "Nothing was uploaded. Check your connection and try again."
        })
      );
    }
    box.appendChild(
      h("p", { class: "muted", text: transportCause(error, { outcomeUnknown: uncertain }) })
    );
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  if (error && isCreateWorkoutServerError(error)) {
    box.appendChild(h("h3", { text: "Upload outcome unknown" }));
    box.appendChild(
      h("p", {
        text: "The workout may or may not have been created. Check TrainingPeaks before trying again."
      })
    );
    box.appendChild(
      h("p", { class: "muted", text: `TrainingPeaks returned HTTP ${error.detail.status}.` })
    );
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  if (error && error.kind === "rate_limited") {
    const retry = error.detail && error.detail.retry_after_seconds;
    const wait = formatWait(retry);
    box.appendChild(h("h3", { text: "Upload failed — rate limited" }));
    box.appendChild(
      h("p", {
        text: wait
          ? `Nothing was uploaded. TrainingPeaks is limiting requests; wait ${wait}, then upload again.`
          : "Nothing was uploaded. TrainingPeaks is limiting requests; wait a moment, then upload again."
      })
    );
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  box.appendChild(h("h3", { text: "Upload failed" }));
  if (error && error.kind === "validation" && Array.isArray(error.detail) && error.detail.length) {
    box.appendChild(
      h("p", { text: "Nothing was uploaded. Fix these draft issues before uploading:" })
    );
    const list = h("ul", { class: "issues-list" });
    for (const issue of error.detail) {
      const subject = issueSubject(
        state.draft || {},
        issue && issue.path ? issue.path : ""
      );
      const message = issue && issue.message ? issue.message : "invalid";
      list.appendChild(h("li", { text: `${subject}: ${message}` }));
    }
    box.appendChild(list);
  } else if (
    error &&
    (error.kind === "credential_expired" || error.kind === "training_peaks_signed_out")
  ) {
    box.appendChild(
      h("p", {
        text:
          error.kind === "credential_expired"
            ? "Nothing was uploaded. TrainingPeaks sign-in expired. Sign in to TrainingPeaks again in Settings."
            : "Nothing was uploaded. Sign in to TrainingPeaks in Settings, then upload again."
      })
    );
  } else {
    box.appendChild(h("p", { text: `Nothing was uploaded. ${ensureSentence(formatError(error))}` }));
  }
  if (meta) box.appendChild(summaryList(meta));
  return box;
}

// One entry per executed recovery: a flagged step inside a repeat counts once
// per repetition, matching what TrainingPeaks will receive.
function defaultRecoveriesInDraft(draft) {
  const occurrences = [];
  for (const block of draft.blocks || []) {
    if (block.type === "repeat") {
      const reps = Math.max(1, Number(block.repetitions) || 1);
      for (const step of block.steps || []) {
        if (step && step.is_default_recovery) {
          for (let i = 0; i < reps; i += 1) occurrences.push(step);
        }
      }
    } else if (block && block.is_default_recovery) {
      occurrences.push(block);
    }
  }
  return occurrences;
}

function defaultRecoveryNotice(rests) {
  const count = rests.length;
  const durations = rests.map((step) => formatMmSs(step.length_value || 0));
  const unique = Array.from(new Set(durations));
  const noun = count === 1 ? "default recovery" : "default recoveries";
  const verb = count === 1 ? "was" : "were";
  const review = count === 1 ? "Review it" : "Review them";
  const durationText =
    unique.length === 1
      ? `of ${unique[0]}`
      : `(${unique.join(", ")})`;
  return `${count} ${noun} ${durationText} ${verb} added between efforts. ${review} before confirming.`;
}

function closeConfirm() {
  if (state.upload.running) return;
  state.confirmOpen = false;
  state.confirmMeta = null;
  renderUpload();
  updateUploadState();
  renderPromptState();
  const uploadBtn = document.getElementById("upload-button");
  if (uploadBtn && !uploadBtn.disabled) uploadBtn.focus();
}

function clearUploadNotice() {
  if (!state.upload.receipt && !state.upload.receiptMeta) return;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  renderUpload();
}

function focusUploadOutcome() {
  if (state.upload.receipt) {
    const prompt = document.getElementById("prompt-input");
    if (prompt) prompt.focus();
    return;
  }
  if (state.upload.error) {
    const target = document.querySelector("#upload-result .error-box");
    if (target) target.focus();
  }
}

/** Keeps Tab among `container`'s buttons. */
function trapTab(event, container) {
  const focusables = Array.from(container.querySelectorAll("button:not(:disabled)"));
  if (!focusables.length) return;
  const first = focusables[0];
  const last = focusables[focusables.length - 1];
  const index = focusables.indexOf(document.activeElement);
  if (event.shiftKey) {
    if (index <= 0) {
      event.preventDefault();
      last.focus();
    }
  } else if (index === -1 || index === focusables.length - 1) {
    event.preventDefault();
    first.focus();
  }
}

function renderUpload() {
  const confirm = document.getElementById("confirm-panel");
  if (!confirm.dataset.escapeBound) {
    confirm.dataset.escapeBound = "true";
    confirm.addEventListener("keydown", (event) => {
      if (!state.confirmOpen) return;
      if (event.key === "Escape" && !state.upload.running) {
        event.preventDefault();
        closeConfirm();
        return;
      }
      if (event.key === "Tab") trapTab(event, confirm);
    });
  }
  confirm.replaceChildren();
  if (state.confirmOpen && state.draft && !state.upload.running) {
    confirm.classList.remove("hidden");
    const meta = state.confirmMeta || snapshotMeta();
    const priorCertain = definitelyCreatedUploadError(state.upload.error);
    const priorMaybeCreated = maybeCreatedUploadError(state.upload.error);
    confirm.appendChild(
      h("h3", { id: "confirm-heading", text: "Confirm upload to TrainingPeaks" })
    );
    confirm.appendChild(
      h("p", {
        text: priorCertain
          ? "A previous upload already created this workout in TrainingPeaks. Check it there before confirming another upload."
          : priorMaybeCreated
            ? "A previous upload may already have created this workout in TrainingPeaks. Check it there before confirming another upload."
            : "Review the athlete, date, start time, title and steps below. No workout has been sent to TrainingPeaks yet."
      })
    );
    const flaggedRests = defaultRecoveriesInDraft(state.draft);
    if (flaggedRests.length > 0) {
      const notice = h("div", { class: "confirm-notice" });
      notice.appendChild(h("span", { class: "badge badge-default", text: "Default recovery" }));
      notice.appendChild(
        h("span", { class: "confirm-notice-text", text: defaultRecoveryNotice(flaggedRests) })
      );
      confirm.appendChild(notice);
    }
    const mismatch = draftAthleteWarning();
    if (mismatch) confirm.appendChild(h("p", { class: "upload-warning", text: mismatch }));
    confirm.appendChild(summaryList(meta));
    confirm.appendChild(h("p", { class: "muted", text: UPLOAD_WATERMARK_NOTICE }));
    const actions = h("div", { class: "row compact" });
    const confirmBtn = h("button", {
      id: "confirm-upload-button",
      type: "button",
      class: "btn primary",
      text: "Confirm upload"
    });
    confirmBtn.addEventListener("click", onConfirmUpload);
    const cancelBtn = h("button", {
      id: "confirm-cancel-button",
      type: "button",
      class: "btn",
      text: "Cancel"
    });
    cancelBtn.addEventListener("click", closeConfirm);
    actions.appendChild(confirmBtn);
    actions.appendChild(cancelBtn);
    confirm.appendChild(actions);
  } else {
    confirm.classList.add("hidden");
  }

  const result = document.getElementById("upload-result");
  if (state.upload.running) {
    result.replaceChildren(h("p", { class: "muted", text: "Uploading to TrainingPeaks…" }));
    result.dataset.mode = "running";
    result._error = null;
    result._meta = null;
  } else if (state.upload.error) {
    if (
      result.dataset.mode !== "error" ||
      result._error !== state.upload.error ||
      result._meta !== state.upload.failureMeta
    ) {
      result.replaceChildren(
        renderUploadFailure({ err: state.upload.error, meta: state.upload.failureMeta })
      );
      result.dataset.mode = "error";
      result._error = state.upload.error;
      result._meta = state.upload.failureMeta;
    }
  } else {
    if (result.dataset.mode !== "") {
      result.replaceChildren();
      result.dataset.mode = "";
    }
    result._error = null;
    result._meta = null;
  }

  const notice = document.getElementById("upload-notice");
  if (notice) {
    if (!state.upload.running && state.upload.receipt) {
      if (
        notice.dataset.mode !== "receipt" ||
        notice._receipt !== state.upload.receipt ||
        notice._meta !== state.upload.receiptMeta
      ) {
        notice.replaceChildren(renderReceipt(state.upload.receipt, state.upload.receiptMeta));
        notice.dataset.mode = "receipt";
        notice._receipt = state.upload.receipt;
        notice._meta = state.upload.receiptMeta;
      }
    } else {
      if (notice.dataset.mode !== "") {
        notice.replaceChildren();
        notice.dataset.mode = "";
      }
      notice._receipt = null;
      notice._meta = null;
    }
  }
}

function resetBuilderForNewWorkout(options) {
  const opts = options && typeof options === "object" ? options : {};
  const keepPrompt = Boolean(opts.keepPrompt);
  if (state.analyzeTimer !== null) {
    clearTimeout(state.analyzeTimer);
    state.analyzeTimer = null;
  }
  state.analyzeSeq += 1;
  if (!keepPrompt) state.prompt = "";
  state.build.error = null;
  state.draftEpoch += 1;
  state.draft = null;
  state.draftAthleteId = null;
  state.draftApprovalId = null;
  state.analysis = null;
  state.analysisFresh = false;
  state.analysisError = null;
  state.confirmOpen = false;
  state.confirmMeta = null;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  state.upload.error = null;
  state.upload.failureMeta = null;
  if (!keepPrompt) state.athlete.startTime = "";
  const promptInput = document.getElementById("prompt-input");
  if (promptInput && !keepPrompt) promptInput.value = "";
  renderAthlete();
  renderPromptState();
  renderEditor();
  renderAnalysis();
  renderUpload();
  updateUploadState();
}

async function onDiscardDraft() {
  if (!state.draft || draftDiscardBlocked()) return;
  const button = document.getElementById("draft-discard");
  if (!window.OpenPeaksDialog || typeof window.OpenPeaksDialog.confirm !== "function") return;
  const confirmed = await window.OpenPeaksDialog.confirm({
    title: "Discard draft?",
    message: "This removes the draft and its analysis. Nothing was uploaded to TrainingPeaks.",
    confirmLabel: "Discard",
    danger: true,
    opener: button
  });
  if (!confirmed) return;
  if (!state.draft || draftDiscardBlocked()) return;
  resetBuilderForNewWorkout({ keepPrompt: true });
  const promptInput = document.getElementById("prompt-input");
  if (promptInput && typeof promptInput.focus === "function") promptInput.focus();
}

/** Opens a draft from outside the builder without running a model build. */
function switchToLockedBuilder() {
  switchTab("builder");
  return false;
}

async function openBuilderWithDraft(options) {
  const opts = options && typeof options === "object" ? options : {};
  const rawDraft = opts.draft;
  if (!rawDraft) return false;
  if (targetLockReason()) return switchToLockedBuilder();
  const sourceApprovalId =
    typeof opts.sourceApprovalId === "string" && opts.sourceApprovalId
      ? opts.sourceApprovalId
      : null;
  if (hasUnsavedDraft() || Boolean(state.draft)) {
    if (window.OpenPeaksDialog && typeof window.OpenPeaksDialog.confirm === "function") {
      const replace = await window.OpenPeaksDialog.confirm({
        title: "Replace the current draft?",
        message: "The workout currently in Workout Builder will be replaced by this proposal.",
        confirmLabel: "Replace",
        danger: false,
        opener: document.activeElement
      });
      if (!replace) return false;
      if (targetLockReason()) return switchToLockedBuilder();
    }
  }
  const rawId = opts.athleteId === null || opts.athleteId === undefined ? null : Number(opts.athleteId);
  const athleteId = rawId !== null && Number.isFinite(rawId) ? rawId : null;
  if (athleteId !== null && (athleteId !== state.athlete.id || !state.athlete.contextLoaded)) {
    await setAthlete(athleteId);
    if (targetLockReason()) return switchToLockedBuilder();
  }
  const day = typeof opts.day === "string" && isValidIsoDay(opts.day) ? opts.day : "";
  if (day) selectAthleteDate(day);
  state.athlete.startTime = typeof opts.startTime === "string" ? opts.startTime : "";
  const startInput = document.getElementById("athlete-start-time");
  if (startInput) startInput.value = state.athlete.startTime;
  if (state.analyzeTimer !== null) {
    clearTimeout(state.analyzeTimer);
    state.analyzeTimer = null;
  }
  state.analyzeSeq += 1;
  state.build.error = null;
  state.draftEpoch += 1;
  state.draft = normalizeDraft(rawDraft);
  state.draftAthleteId = state.athlete.contextLoaded ? state.athlete.id : null;
  state.draftApprovalId = sourceApprovalId;
  state.analysis = null;
  state.analysisFresh = false;
  state.analysisError = null;
  state.confirmOpen = false;
  state.confirmMeta = null;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  state.upload.error = null;
  state.upload.failureMeta = null;
  renderAthlete();
  renderPromptState();
  switchTab("builder");
  renderEditor();
  renderAnalysis();
  renderUpload();
  updateUploadState();
  scheduleAnalyze();
  return true;
}

function onUploadClick() {
  if (!uploadReady() || state.confirmOpen) return;
  state.confirmOpen = true;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  if (!maybeCreatedUploadError(state.upload.error)) {
    state.upload.error = null;
    state.upload.failureMeta = null;
  }
  state.confirmMeta = snapshotMeta();
  renderUpload();
  updateUploadState();
  renderPromptState();
  const cancelBtn = document.getElementById("confirm-cancel-button");
  if (cancelBtn) cancelBtn.focus();
}

function notifyApprovalUploaded(approvalId) {
  if (!approvalId) return;
  if (
    window.OpenPeaksChat &&
    typeof window.OpenPeaksChat.notifyApprovalUploadedFromBuilder === "function"
  ) {
    window.OpenPeaksChat.notifyApprovalUploadedFromBuilder(approvalId);
  }
}

async function onConfirmUpload() {
  if (state.upload.running || !uploadReady()) return;
  const meta = state.confirmMeta || snapshotMeta();
  const sourceApprovalId = state.draftApprovalId;
  const uploadEpoch = state.draftEpoch;
  const args = {
    athleteId: state.athlete.id,
    day: state.athlete.date,
    startTime: state.athlete.startTime ? state.athlete.startTime : null,
    draft: state.draft,
    approvalId: sourceApprovalId || null
  };
  state.upload.running = true;
  state.upload.error = null;
  state.upload.failureMeta = null;
  renderUpload();
  updateUploadState();
  renderPromptState();
  const progress = document.getElementById("upload-result");
  if (progress) progress.focus();
  try {
    const receipt = await invokeCore("upload_workout", args);
    const stillCurrent =
      state.draftEpoch === uploadEpoch && state.draftApprovalId === sourceApprovalId;
    if (stillCurrent) {
      resetBuilderForNewWorkout();
      state.upload.receipt = receipt;
      state.upload.receiptMeta = meta;
      notifyApprovalUploaded(sourceApprovalId);
    }
  } catch (error) {
    await resyncAuthAfter(error);
    const stillCurrent =
      state.draftEpoch === uploadEpoch && state.draftApprovalId === sourceApprovalId;
    if (stillCurrent) {
      state.upload.error = error;
      state.upload.failureMeta = meta;
      // The draft stays in the Builder on failure, and state.draftApprovalId is
      // kept so a retry carries the same approval id to the Rust guard.
      if (definitelyCreatedUploadError(error)) {
        notifyApprovalUploaded(sourceApprovalId);
      }
    }
  } finally {
    state.upload.running = false;
    state.confirmOpen = false;
    state.confirmMeta = null;
    renderUpload();
    updateUploadState();
    renderPromptState();
    if (state.upload.receipt || maybeCreatedUploadError(state.upload.error)) {
      state.calendar.requestedKey = null;
      state.dayContext.requestedKey = null;
      ensureCalendarWeek();
      ensureDayContext();
    }
    focusUploadOutcome();
  }
}

/* ---------- Plan & Calendar ---------- */

function parseIsoDateParts(day) {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day || "");
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const date = Number(match[3]);
  const value = new Date(Date.UTC(year, month - 1, date));
  if (
    value.getUTCFullYear() !== year ||
    value.getUTCMonth() !== month - 1 ||
    value.getUTCDate() !== date
  ) {
    return null;
  }
  return value;
}

function isoFromUtcDate(date) {
  const year = String(date.getUTCFullYear()).padStart(4, "0");
  const month = String(date.getUTCMonth() + 1).padStart(2, "0");
  const day = String(date.getUTCDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

function addDaysIso(day, delta) {
  const date = parseIsoDateParts(day);
  if (!date) return "";
  date.setUTCDate(date.getUTCDate() + delta);
  return isoFromUtcDate(date);
}

function isValidIsoDay(day) {
  return parseIsoDateParts(day) !== null;
}

function isUsableDayContextDate(day) {
  const date = parseIsoDateParts(day);
  return date !== null && date.getUTCFullYear() >= 2000;
}

function mondayOfIso(day) {
  const date = parseIsoDateParts(day);
  if (!date) return "";
  const weekday = date.getUTCDay() || 7;
  date.setUTCDate(date.getUTCDate() - (weekday - 1));
  return isoFromUtcDate(date);
}

function formatWeekRange(weekStart) {
  const start = parseIsoDateParts(weekStart);
  const end = parseIsoDateParts(addDaysIso(weekStart, 6));
  if (!start || !end) return "";
  const monthDay = (value) =>
    value.toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" });
  const sameYear = start.getUTCFullYear() === end.getUTCFullYear();
  const sameMonth = sameYear && start.getUTCMonth() === end.getUTCMonth();
  if (sameMonth) {
    return `${monthDay(start)} – ${end.getUTCDate()}, ${end.getUTCFullYear()}`;
  }
  if (sameYear) {
    return `${monthDay(start)} – ${monthDay(end)}, ${end.getUTCFullYear()}`;
  }
  return `${monthDay(start)}, ${start.getUTCFullYear()} – ${monthDay(end)}, ${end.getUTCFullYear()}`;
}

function dayGridLabel(day) {
  const date = parseIsoDateParts(day);
  if (!date) return { weekday: day || "", date: "" };
  return {
    weekday: date.toLocaleDateString(undefined, { weekday: "short", timeZone: "UTC" }),
    date: date.toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" })
  };
}

function disciplineLabel(discipline) {
  switch (discipline) {
    case "swim":
      return "Swim";
    case "bike":
      return "Bike";
    case "run":
      return "Run";
    case "brick":
      return "Brick";
    case "strength":
      return "Strength";
    case "day_off":
      return "Day off";
    case "other":
      return "Other";
    default:
      return discipline ? humanize(discipline) : "Other";
  }
}

/** Whole minutes for week views: "45m", "1h", "1h03". */
function formatWeekDuration(seconds) {
  const total = Math.round(seconds / 60);
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  if (hours === 0) return `${minutes}m`;
  return minutes === 0 ? `${hours}h` : `${hours}h${String(minutes).padStart(2, "0")}`;
}

/** Time and TSS are separate items so a narrow card wraps between them. */
function renderDaySide(label, measures, missed) {
  const parts = [];
  if (measures && measures.duration_seconds != null) {
    parts.push(formatWeekDuration(measures.duration_seconds));
  }
  if (measures && measures.tss != null) {
    parts.push(`${Math.round(measures.tss)} TSS`);
  }
  return h(
    "span",
    { class: `day-session-side${missed ? " missed" : ""}` },
    h(
      "span",
      { class: "day-session-side-label" },
      missed
        ? h("span", { class: "day-session-missed-mark", "aria-hidden": "true", text: "!" })
        : null,
      h("span", { text: label })
    ),
    h(
      "span",
      { class: "day-session-values" },
      (parts.length ? parts : ["—"]).map((text) =>
        h("span", { class: "day-session-side-text", text })
      )
    )
  );
}

/**
 * The sides a day card shows: the builder strip (`compact`) shows done, else
 * planned. A planned session before the athlete's today with nothing done is
 * Missed; a completed session with no plan is Unplanned.
 */
function daySides(session, compact, today) {
  if (session.discipline === "day_off") return [];
  const sides = [];
  const hasPlanned = Boolean(session.planned);
  const hasCompleted = Boolean(session.completed);
  const missed = Boolean(
    hasPlanned && !hasCompleted && today && session.day && session.day < today
  );
  if (hasPlanned && !(compact && hasCompleted)) {
    sides.push({ label: missed ? "Missed" : "Planned", measures: session.planned, missed });
  }
  if (hasCompleted) {
    sides.push({
      label: hasPlanned ? "Done" : "Unplanned",
      measures: session.completed,
      missed: false
    });
  }
  return sides;
}

function spokenDuration(seconds) {
  const total = Math.round(seconds / 60);
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  const parts = [];
  if (hours) parts.push(`${hours} ${plural(hours, "hour", "hours")}`);
  if (minutes || !hours) parts.push(`${minutes} ${plural(minutes, "minute", "minutes")}`);
  return parts.join(" ");
}

function sessionSpokenLabel(session, compact, today) {
  const parts = [disciplineLabel(session.discipline)];
  if (session.title && session.title !== parts[0]) parts.push(session.title);
  for (const side of daySides(session, compact, today)) {
    const measures = side.measures;
    parts.push(side.label.toLowerCase());
    if (measures.duration_seconds != null) parts.push(spokenDuration(measures.duration_seconds));
    if (measures.tss != null) parts.push(`${Math.round(measures.tss)} TSS`);
  }
  return parts.join(", ");
}

/** A button, so its content is all phrasing elements. */
function renderDaySession(session, compact, today) {
  const label = disciplineLabel(session.discipline);
  const title = session.title;
  const button = h("button", {
    class: "day-session session-open",
    type: "button",
    tabindex: "-1",
    "aria-haspopup": "dialog",
    "aria-label": sessionSpokenLabel(session, compact, today),
    dataset: { workout: session.workout_id }
  });
  if (session.discipline === "day_off") {
    button.appendChild(h("span", { class: "day-session-title", title, text: title || label }));
    return button;
  }
  const head = h(
    "span",
    { class: "day-session-head" },
    h("span", { class: "day-session-disc", text: label })
  );
  if (title && title !== label) {
    head.appendChild(h("span", { class: "day-session-title", title, text: title }));
  }
  button.appendChild(head);
  for (const side of daySides(session, compact, today)) {
    button.appendChild(renderDaySide(side.label, side.measures, side.missed));
  }
  return button;
}

function fullDayName(day) {
  const date = parseIsoDateParts(day);
  if (!date) return day || "";
  return date.toLocaleDateString(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
    timeZone: "UTC"
  });
}

function sessionsOn(sessions, day) {
  return Array.isArray(sessions)
    ? sessions.filter((session) => session && session.day === day)
    : [];
}

/**
 * One tab stop per grid. Each card is a day button stretched over the card, with
 * session buttons above it. `selectDay` sets the workout date; without it the
 * day button opens the day instead.
 */
function renderDayGrid(days, sessions, options) {
  const opts = options || {};
  const selected = opts.selected || "";
  const today = opts.today || "";
  // WebKit drops list semantics with `list-style: none` unless the role is explicit.
  const grid = h("ul", { class: "day-grid", role: "list" });
  for (const day of days || []) {
    const labels = dayGridLabel(day);
    const classes = ["day-card"];
    if (day === selected) classes.push("selected");
    if (day === today) classes.push("today");
    const card = h("li", { class: classes.join(" "), dataset: { day } });
    const daySessions = sessionsOn(sessions, day);
    const count = daySessions.length
      ? `${daySessions.length} ${plural(daySessions.length, "session", "sessions")}`
      : "no sessions";
    const name = day === today ? `${fullDayName(day)}, today` : fullDayName(day);
    let action = `Open ${name}`;
    if (opts.selectDay) {
      action = day === selected ? `Workout date, ${name}` : `Set workout date to ${name}`;
    }
    const open = h(
      "button",
      {
        class: "day-head day-open",
        type: "button",
        tabindex: "-1",
        "aria-label": `${action}, ${count}`,
        "aria-haspopup": opts.selectDay ? null : "dialog",
        "aria-current": day === selected ? "date" : null
      },
      h("span", { class: "day-weekday", text: labels.weekday }),
      h("span", { class: "day-date", text: labels.date }),
      day === today ? h("span", { class: "day-today", text: "Today" }) : null
    );
    open.addEventListener("click", (event) => {
      if (!opts.selectDay) {
        opts.openDay(day, null);
        return;
      }
      // The cards move after a selection, so a double-click's second hit is stray.
      if (event.detail > 1 || day === state.athlete.date || targetLockReason()) return;
      opts.selectDay(day);
    });
    card.appendChild(open);
    if (daySessions.length === 0) {
      card.appendChild(h("p", { class: "day-empty muted", text: "No sessions" }));
    }
    for (const session of daySessions) {
      const node = renderDaySession(session, opts.compact, opts.today);
      node.addEventListener("click", () => opts.openDay(day, session.workout_id));
      card.appendChild(node);
    }
    grid.appendChild(card);
  }
  const start = grid.querySelector(".day-card.selected .day-open")
    || grid.querySelector(".day-card.today .day-open")
    || grid.querySelector(".day-open");
  if (start) start.tabIndex = 0;
  grid.addEventListener("focusin", (event) => setRovingTarget(grid, event.target));
  grid.addEventListener("keydown", onDayGridKeydown);
  return grid;
}

function setRovingTarget(grid, target) {
  for (const button of grid.querySelectorAll("button")) {
    button.tabIndex = button === target ? 0 : -1;
  }
}

/** ←/→ and Home/End move between days; ↑/↓ between a day and its sessions. */
function onDayGridKeydown(event) {
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  const card = event.target.closest(".day-card");
  if (!card) return;
  const cards = Array.from(event.currentTarget.children);
  const index = cards.indexOf(card);
  const buttons = Array.from(card.querySelectorAll("button"));
  const position = buttons.indexOf(event.target);
  let next;
  if (event.key === "ArrowLeft") next = cards[index - 1]?.querySelector(".day-open");
  else if (event.key === "ArrowRight") next = cards[index + 1]?.querySelector(".day-open");
  else if (event.key === "Home") next = cards[0].querySelector(".day-open");
  else if (event.key === "End") next = cards[cards.length - 1].querySelector(".day-open");
  else if (event.key === "ArrowUp") next = buttons[position - 1];
  else if (event.key === "ArrowDown") next = buttons[position + 1];
  else return;
  event.preventDefault();
  if (next) next.focus();
}

/** The day, and session if any, that holds focus inside `container`. */
function gridFocusTarget(container) {
  const active = document.activeElement;
  if (!active || !container.contains(active)) return null;
  const card = active.closest(".day-card");
  return card ? { day: card.dataset.day, workoutId: active.dataset.workout || "" } : null;
}

function focusGridTarget(container, target) {
  const card = container.querySelector(`.day-card[data-day="${target.day}"]`);
  if (!card) return;
  const node =
    (target.workoutId && card.querySelector(`[data-workout="${target.workoutId}"]`)) ||
    card.querySelector(".day-open");
  if (node) node.focus({ preventScroll: true });
}

/** Rebuilds a grid's container without dropping keyboard focus. */
function replaceKeepingFocus(container, ...children) {
  const held = gridFocusTarget(container);
  container.replaceChildren(...children);
  if (held) focusGridTarget(container, held);
}

/** Selecting a day is blocked while the upload target is locked. */
function applyDayLocks() {
  const reason = targetLockReason();
  for (const button of document.querySelectorAll("#day-context .day-open")) {
    if (reason) button.setAttribute("aria-disabled", "true");
    else button.removeAttribute("aria-disabled");
    button.title = reason;
  }
}

/* ---------- Day dialog ---------- */

function hasCompletedEco(session) {
  return Boolean(
    session &&
      session.completed &&
      (session.discipline === "swim" ||
        session.discipline === "bike" ||
        session.discipline === "run")
  );
}

function openDayDialog(source, day, workoutId) {
  const dialog = document.getElementById("day-dialog");
  if (dialog.open) return;
  const list = source === "calendar" ? state.calendar.sessions : state.dayContext.sessions;
  state.dayDialog = {
    source,
    day,
    workoutId,
    athleteId: state.athlete.id,
    sessions: sessionsOn(list, day),
    ecoFailed: new Set(),
    returnFocus: true,
    signature: ""
  };
  renderDayDialog();
  dialog.show();
  document.getElementById("app").inert = true;
  const target =
    workoutId === null
      ? dialog.querySelector("#day-dialog-primary, #day-dialog-close")
      : dialog.querySelector(`[data-workout="${workoutId}"]`);
  if (target) {
    target.focus();
    target.scrollIntoView({ block: "nearest" });
  }
  // The calendar already loads ECO for its week; the builder asks per day.
  if (source === "builder") loadDialogEco(state.dayDialog);
}

async function loadDialogEco(view) {
  for (const session of view.sessions.filter(hasCompletedEco)) {
    if (state.dayDialog !== view) return;
    const key = `${view.athleteId}|${session.workout_id}`;
    if (state.ecoCache.has(key)) continue;
    try {
      const eco = await invokeCore("completed_session_eco", {
        athleteId: view.athleteId,
        workoutId: session.workout_id,
        discipline: session.discipline
      });
      state.ecoCache.set(key, typeof eco === "number" && Number.isFinite(eco) ? eco : null);
      renderDayDialog();
    } catch (error) {
      view.ecoFailed.add(key);
      renderDayDialog();
      await resyncAuthAfter(error);
    }
  }
}

function roundedOrDash(value) {
  return typeof value === "number" ? String(Math.round(value)) : "—";
}

function completedEcoText(view, session) {
  if (typeof session.completed.eco === "number") return roundedOrDash(session.completed.eco);
  if (!hasCompletedEco(session)) return "—";
  if (view.source === "calendar") {
    if (state.calendar.ecoTargets.indexOf(session) < state.calendar.ecoDone) return "—";
    if (state.calendar.loading) return "…";
    return state.calendar.error ? "Couldn’t load ECO" : "—";
  }
  const key = `${view.athleteId}|${session.workout_id}`;
  if (state.ecoCache.has(key)) return roundedOrDash(state.ecoCache.get(key));
  return view.ecoFailed.has(key) ? "Couldn’t load ECO" : "…";
}

function renderDialogSession(view, session) {
  const label = disciplineLabel(session.discipline);
  const today = state.athlete.today || "";
  const past = Boolean(today && view.day && view.day < today);
  const plannedLabel = past && session.planned && !session.completed ? "Missed" : "Planned";
  const completedLabel = session.planned ? "Done" : "Unplanned";
  const node = h(
    "article",
    { class: "day-dialog-session", tabindex: "-1", dataset: { workout: session.workout_id } },
    h("p", { class: "day-session-disc", text: label }),
    h("h3", { text: session.title || label })
  );
  if (session.start_time) {
    node.appendChild(
      h("p", {
        class: "muted",
        text: `${session.completed ? "Started" : "Planned for"} ${formatSummaryTime(session.start_time)}`
      })
    );
  }
  if (session.discipline === "day_off") return node;
  const row = (side, measures, eco) =>
    h(
      "tr",
      null,
      h("th", { scope: "row", text: side }),
      h("td", {
        text:
          measures.duration_seconds == null ? "—" : formatWeekDuration(measures.duration_seconds)
      }),
      h("td", {
        text: measures.distance_meters == null ? "—" : formatDistance(measures.distance_meters)
      }),
      h("td", { text: roundedOrDash(measures.tss) }),
      h("td", { text: eco })
    );
  node.appendChild(
    h(
      "table",
      { class: "day-dialog-table" },
      h(
        "thead",
        null,
        h(
          "tr",
          null,
          h(
            "th",
            { scope: "col" },
            h("span", { class: "sr-only", text: "Planned, missed, done or unplanned" })
          ),
          ["Time", "Distance", "TSS", "ECO (est.)"].map((text) => h("th", { scope: "col", text }))
        )
      ),
      h(
        "tbody",
        null,
        session.planned
          ? row(plannedLabel, session.planned, roundedOrDash(session.planned.eco))
          : null,
        session.completed
          ? row(completedLabel, session.completed, completedEcoText(view, session))
          : null
      )
    )
  );
  return node;
}

function renderDayDialog() {
  const view = state.dayDialog;
  if (!view) return;
  const dialog = document.getElementById("day-dialog");
  const list = view.source === "calendar" ? state.calendar.sessions : state.dayContext.sessions;
  // While a reload is in flight, keep what was on screen.
  if (list !== null) view.sessions = sessionsOn(list, view.day);
  const reason = targetLockReason();
  const canUse = view.source === "calendar" || view.day !== state.athlete.date;
  const today = state.athlete.today || "";
  const pastDay = Boolean(today && view.day && view.day < today);
  const signature = JSON.stringify([
    reason,
    canUse,
    today,
    view.sessions,
    view.sessions.map((session) => (session.completed ? completedEcoText(view, session) : ""))
  ]);
  if (signature === view.signature) return;
  view.signature = signature;

  const heading = fullDayName(view.day);
  const body = h(
    "div",
    { class: "day-dialog-body" },
    h("h2", {
      id: "day-dialog-title",
      text: view.day === state.athlete.today ? `${heading} · Today` : heading
    }),
    view.sessions.length
      ? view.sessions.map((session) => renderDialogSession(view, session))
      : h("p", { class: "muted", text: "No sessions" })
  );
  const actions = h("div", { class: "row compact day-dialog-actions" });
  if (canUse) {
    const primary = h("button", {
      id: "day-dialog-primary",
      class: pastDay ? "btn" : "btn primary",
      type: "button",
      "aria-disabled": reason ? "true" : null,
      text: view.source === "calendar" ? "Build workout for this day" : "Use this day"
    });
    primary.addEventListener("click", onDayDialogPrimary);
    actions.appendChild(primary);
  }
  const close = h("button", { id: "day-dialog-close", class: "btn", type: "button", text: "Close" });
  close.addEventListener("click", () => closeDayDialog(true));
  actions.appendChild(close);
  body.appendChild(actions);
  if (canUse && reason) body.appendChild(h("p", { class: "muted", text: reason }));

  const focused = dialog.contains(document.activeElement) ? document.activeElement : null;
  const focusedId = focused ? focused.id : "";
  const focusedWorkout = focused ? focused.dataset.workout : "";
  const scrolled = dialog.querySelector(".day-dialog-body")?.scrollTop || 0;
  dialog.replaceChildren(body);
  body.scrollTop = scrolled;
  const again =
    (focusedId && dialog.querySelector(`#${focusedId}`)) ||
    (focusedWorkout && dialog.querySelector(`[data-workout="${focusedWorkout}"]`));
  if (again) again.focus({ preventScroll: true });
}

function onDayDialogPrimary() {
  const view = state.dayDialog;
  if (!view || targetLockReason()) return;
  if (view.source === "calendar") {
    closeDayDialog(false);
    switchTab("builder");
    selectAthleteDate(view.day);
    document.getElementById("prompt-input").focus();
    return;
  }
  selectAthleteDate(view.day);
  closeDayDialog(true);
}

function closeDayDialog(returnFocus) {
  const dialog = document.getElementById("day-dialog");
  if (!dialog.open) return;
  if (state.dayDialog) state.dayDialog.returnFocus = returnFocus;
  dialog.close();
  onDayDialogClosed();
}

function onDayDialogClosed() {
  const view = state.dayDialog;
  if (!view) return;
  state.dayDialog = null;
  // Before returning focus: nothing inside an inert tree can take it.
  document.getElementById("app").inert = false;
  if (!view.returnFocus) return;
  const container = document.getElementById(
    view.source === "calendar" ? "calendar-days" : "day-context"
  );
  // The opener may have been rebuilt, so find it by day and workout.
  focusGridTarget(container, {
    day: view.day,
    workoutId: view.workoutId === null ? "" : String(view.workoutId)
  });
}

function resetCalendarForSignOut() {
  state.ecoCache.clear();
  state.calendar.seq += 1;
  state.calendar.weekStart = "";
  state.calendar.requestedKey = null;
  state.calendar.sessions = null;
  state.calendar.summary = null;
  state.calendar.loading = false;
  state.calendar.ecoDone = 0;
  state.calendar.ecoTargets = [];
  state.calendar.error = "";
}

function resetCalendarForAthleteChange() {
  state.calendar.seq += 1;
  state.calendar.requestedKey = null;
  state.calendar.sessions = null;
  state.calendar.summary = null;
  state.calendar.loading = false;
  state.calendar.ecoDone = 0;
  state.calendar.ecoTargets = [];
  state.calendar.error = "";
}

function resetDayContext() {
  if (state.dayContext.timer !== null) {
    clearTimeout(state.dayContext.timer);
    state.dayContext.timer = null;
  }
  state.dayContext.seq += 1;
  state.dayContext.requestedKey = null;
  state.dayContext.days = [];
  state.dayContext.sessions = null;
  state.dayContext.loading = false;
  state.dayContext.error = "";
}

function displayedWeekStart() {
  if (state.calendar.weekStart) return state.calendar.weekStart;
  return state.athlete.today ? mondayOfIso(state.athlete.today) : "";
}

/** Opens Plan & Calendar on the week containing `day`. */
async function openCalendarDay(athleteId, day) {
  const rawId = athleteId === null || athleteId === undefined ? null : Number(athleteId);
  const id = rawId !== null && Number.isFinite(rawId) ? rawId : null;
  if (id !== null && (id !== state.athlete.id || !state.athlete.contextLoaded)) {
    await setAthlete(id);
  }
  const selectedDay = typeof day === "string" && isValidIsoDay(day) ? day : "";
  if (selectedDay) selectAthleteDate(selectedDay);
  switchTab("calendar");
  renderCalendar();
  ensureCalendarWeek();
}

function ensureCalendarWeek() {
  if (state.activeTab !== "calendar") return;
  if (!state.athlete.contextLoaded || state.athlete.id === null) return;
  if (!state.calendar.weekStart && state.athlete.today) {
    state.calendar.weekStart = mondayOfIso(state.athlete.today);
  }
  const weekStart = state.calendar.weekStart;
  if (!weekStart) return;
  const athleteId = state.athlete.id;
  const key = `${athleteId}|${weekStart}`;
  if (state.calendar.requestedKey === key) return;
  state.calendar.requestedKey = key;
  renderCalendar();
  loadCalendarWeek(athleteId, weekStart, key);
}

async function loadCalendarWeek(athleteId, weekStart, key) {
  const seq = ++state.calendar.seq;
  state.calendar.loading = true;
  state.calendar.error = "";
  state.calendar.ecoDone = 0;
  state.calendar.ecoTargets = [];
  renderCalendar();
  const end = addDaysIso(weekStart, 6);
  try {
    const sessions = await invokeCore("athlete_calendar", {
      athleteId,
      start: weekStart,
      end,
      athleteZones: state.athlete.zones
    });
    if (state.calendar.seq !== seq) return;
    const list = Array.isArray(sessions) ? sessions : [];
    const summary = await invokeCore("summarize_calendar", { sessions: list });
    if (state.calendar.seq !== seq) return;
    state.calendar.sessions = list;
    state.calendar.summary = summary;
    const targets = list.filter(hasCompletedEco);
    state.calendar.ecoTargets = targets;
    state.calendar.ecoDone = 0;
    renderCalendar();
    for (const session of targets) {
      const eco = await invokeCore("completed_session_eco", {
        athleteId,
        workoutId: session.workout_id,
        discipline: session.discipline
      });
      if (state.calendar.seq !== seq) return;
      session.completed.eco = typeof eco === "number" && Number.isFinite(eco) ? eco : null;
      const updated = await invokeCore("summarize_calendar", { sessions: list });
      if (state.calendar.seq !== seq) return;
      state.calendar.summary = updated;
      state.calendar.ecoDone += 1;
      renderCalendar();
    }
    state.calendar.loading = false;
    renderCalendar();
  } catch (error) {
    if (state.calendar.seq !== seq) return;
    state.calendar.loading = false;
    state.calendar.error =
      state.calendar.ecoDone < state.calendar.ecoTargets.length
        ? `Sessions loaded, but ECO is incomplete. ${formatError(error)}`
        : formatError(error);
    renderCalendar();
    await resyncAuthAfter(error);
  }
}

function setCalendarWeekStart(weekStart) {
  if (!weekStart) return;
  state.calendar.seq += 1;
  state.calendar.weekStart = weekStart;
  state.calendar.requestedKey = null;
  state.calendar.sessions = null;
  state.calendar.summary = null;
  state.calendar.loading = false;
  state.calendar.ecoDone = 0;
  state.calendar.ecoTargets = [];
  state.calendar.error = "";
  renderCalendar();
  ensureCalendarWeek();
}

function onCalendarPreviousWeek() {
  const start = displayedWeekStart();
  if (start) setCalendarWeekStart(addDaysIso(start, -7));
}

function onCalendarThisWeek() {
  const start = state.athlete.today ? mondayOfIso(state.athlete.today) : "";
  if (start && start !== displayedWeekStart()) setCalendarWeekStart(start);
}

function onCalendarNextWeek() {
  const start = displayedWeekStart();
  if (start) setCalendarWeekStart(addDaysIso(start, 7));
}

function onCalendarRefresh() {
  state.ecoCache.clear();
  state.calendar.requestedKey = null;
  state.calendar.error = "";
  ensureCalendarWeek();
}

function onCalendarRetry() {
  if (state.athleteError && state.athlete.id !== null) {
    onAthleteRetry();
    return;
  }
  state.calendar.requestedKey = null;
  state.calendar.error = "";
  renderCalendar();
  ensureCalendarWeek();
}

/** A total that leaves some sessions out is a lower bound, never a plain number. */
function totalText(value, missing) {
  if (typeof value !== "number") return "—";
  return `${Number(missing) > 0 ? "≥ " : ""}${Math.round(value)}`;
}

function includedText(totals, missing) {
  return `${totals.sessions - missing} of ${totals.sessions}`;
}

function appendSideRow(body, side, totals, options) {
  const { maxEco, pending, isAll } = options;
  const row = h("tr", { class: isAll ? "calendar-row-all" : "" });
  if (options.label) {
    row.appendChild(
      h("th", {
        class: "calendar-discipline-cell",
        scope: "rowgroup",
        rowspan: 2,
        text: options.label
      })
    );
  }
  row.appendChild(
    h("th", {
      class: "calendar-side-cell",
      scope: "row",
      text: side === "planned" ? "Planned" : "Done"
    })
  );
  const num = (text) => h("td", { class: "calendar-num", text });
  row.appendChild(num(String(totals.sessions)));
  if (isAll) {
    row.appendChild(h("td"));
    row.appendChild(h("td"));
  } else {
    const time = totals.duration_seconds;
    const distance = totals.distance_meters;
    row.appendChild(num(time == null ? "—" : formatWeekDuration(time)));
    row.appendChild(num(distance == null ? "—" : formatDistance(distance)));
  }
  const tss = num(totalText(totals.tss, totals.missing_tss));
  if (typeof totals.tss === "number" && totals.missing_tss > 0) {
    tss.title = `TSS from ${includedText(totals, totals.missing_tss)} sessions`;
  }
  row.appendChild(tss);

  const value = h("span", {
    class: "eco-number",
    text: pending ? "…" : totalText(totals.eco, totals.missing_eco)
  });
  const slot = h("span", { class: "eco-slot" });
  if (!pending && typeof totals.eco === "number") {
    if (totals.missing_eco > 0) {
      slot.appendChild(
        h("span", { class: "calendar-partial", text: includedText(totals, totals.missing_eco) })
      );
    } else if (!isAll) {
      const fill = h("span");
      fill.style.width = `${maxEco > 0 ? Math.max(0, Math.min(100, (totals.eco / maxEco) * 100)) : 0}%`;
      slot.appendChild(h("span", { class: `eco-bar eco-bar-${side}` }, fill));
    }
  }
  row.appendChild(
    h("td", { class: "calendar-num eco-cell" }, h("div", { class: "eco-value-row" }, value, slot))
  );
  body.appendChild(row);
}

function renderCalendarTable(summary) {
  const container = document.getElementById("calendar-table");
  if (!container) return;
  const note = document.getElementById("calendar-eco-note");
  const empty = Boolean(summary) && summary.disciplines.length === 0;
  if (note) note.classList.toggle("hidden", !summary || empty);
  if (!summary) {
    container.replaceChildren();
    return;
  }
  if (empty) {
    container.replaceChildren(
      h("p", { class: "muted", text: "No sessions planned or completed this week." })
    );
    return;
  }
  // Only complete totals get a bar, so only they set its scale.
  let maxEco = 0;
  for (const entry of summary.disciplines) {
    for (const totals of [entry.planned, entry.completed]) {
      if (typeof totals.eco === "number" && !totals.missing_eco) {
        maxEco = Math.max(maxEco, totals.eco);
      }
    }
  }
  const pending = new Set(
    state.calendar.loading
      ? state.calendar.ecoTargets.slice(state.calendar.ecoDone).map((session) => session.discipline)
      : []
  );
  const table = h(
    "table",
    { class: "calendar-table" },
    h("caption", { class: "sr-only", text: "Planned and completed by discipline" })
  );
  table.appendChild(
    h(
      "thead",
      null,
      h(
        "tr",
        null,
        h("th", { scope: "col", text: "Discipline" }),
        h("th", { scope: "col" }, h("span", { class: "sr-only", text: "Planned or done" })),
        h("th", { scope: "col", text: "Sessions" }),
        h("th", { scope: "col", text: "Time" }),
        h("th", { scope: "col", text: "Distance" }),
        h("th", { scope: "col", text: "TSS" }),
        h("th", { scope: "col", text: "ECO (est.)" })
      )
    )
  );
  const appendGroup = (label, planned, completed, waiting, isAll) => {
    const body = h("tbody");
    appendSideRow(body, "planned", planned, { label, maxEco, isAll, pending: false });
    appendSideRow(body, "completed", completed, { maxEco, isAll, pending: waiting });
    table.appendChild(body);
  };
  appendGroup("All disciplines", summary.planned, summary.completed, pending.size > 0, true);
  for (const entry of summary.disciplines) {
    appendGroup(
      disciplineLabel(entry.discipline),
      entry.planned,
      entry.completed,
      pending.has(entry.discipline),
      false
    );
  }
  container.replaceChildren(h("div", { class: "calendar-table-wrap" }, table));
}

/** One line over the totals: planned sessions done, missed and unplanned for the week. */
function weeklySessionSummary(sessions, today) {
  if (!Array.isArray(sessions)) return "";
  const current = today || "";
  let planned = 0;
  let done = 0;
  let missed = 0;
  let unplanned = 0;
  for (const session of sessions) {
    if (!session || session.discipline === "day_off") continue;
    const hasPlan = Boolean(session.planned);
    const hasDone = Boolean(session.completed);
    if (hasPlan) {
      planned += 1;
      if (hasDone) done += 1;
      else if (current && session.day && session.day < current) missed += 1;
    } else if (hasDone) {
      unplanned += 1;
    }
  }
  const parts = [];
  if (planned > 0) {
    parts.push(
      `${done} of ${planned} planned ${plural(planned, "session", "sessions")} done`
    );
  }
  if (missed > 0) parts.push(`${missed} missed`);
  if (unplanned > 0) parts.push(`${unplanned} unplanned`);
  return parts.join(" · ");
}

function renderCalendarDays(show, weekStart) {
  const container = document.getElementById("calendar-days");
  if (!container) return;
  if (!show || !weekStart || state.calendar.sessions === null) {
    container.replaceChildren();
    return;
  }
  // ECO arrives session by session and the cards don't show it: keep them.
  const shown = [weekStart, state.calendar.sessions, state.athlete.today];
  if (
    container.childElementCount > 0 &&
    shown.every((value, index) => value === state.calendar.rendered[index])
  ) {
    return;
  }
  state.calendar.rendered = shown;
  const days = [];
  for (let offset = 0; offset < 7; offset += 1) days.push(addDaysIso(weekStart, offset));
  replaceKeepingFocus(
    container,
    renderDayGrid(days, state.calendar.sessions, {
      today: state.athlete.today,
      openDay: (day, workoutId) => openDayDialog("calendar", day, workoutId)
    })
  );
}

function renderCalendar() {
  const rangeEl = document.getElementById("calendar-range");
  if (!rangeEl) return;
  const hasAthlete = state.tp.loaded && state.tp.signedIn && state.athlete.id !== null;
  const contextReady = hasAthlete && state.athlete.contextLoaded;
  const weekStart = displayedWeekStart();
  setText("calendar-range", weekStart ? formatWeekRange(weekStart) : "");
  const navEnabled = contextReady && Boolean(weekStart);
  for (const id of ["calendar-prev", "calendar-this", "calendar-next", "calendar-refresh"]) {
    const button = document.getElementById(id);
    if (button) button.disabled = !navEnabled;
  }
  const thisWeek = document.getElementById("calendar-this");
  if (navEnabled && state.athlete.today && weekStart === mondayOfIso(state.athlete.today)) {
    thisWeek.setAttribute("aria-disabled", "true");
  } else {
    thisWeek.removeAttribute("aria-disabled");
  }
  let statusText = "";
  let errorText = "";
  let showRetry = false;
  let showSettings = false;
  let showContent = false;
  if (!hasAthlete) {
    if (!state.tp.loaded) {
      statusText = athleteSelectPlaceholderText();
    } else if (state.tp.failed) {
      statusText = "Couldn’t check TrainingPeaks. See Settings.";
      showSettings = true;
    } else if (!state.tp.signedIn) {
      statusText = "Sign in to TrainingPeaks in Settings to see an athlete’s week.";
      showSettings = true;
    } else if (state.tp.athletes.length === 0) {
      statusText = "No athletes found in this TrainingPeaks account.";
    } else {
      statusText = athleteSelectPlaceholderText();
    }
  } else if (!state.athlete.contextLoaded) {
    if (state.athleteError) {
      errorText = state.athleteError;
      showRetry = true;
    } else if (state.athlete.loadingContext) {
      statusText = "Loading athlete…";
    } else {
      statusText = athleteSelectPlaceholderText();
    }
  } else {
    showContent = state.calendar.sessions !== null;
    if (state.calendar.error) {
      errorText = state.calendar.error;
      showRetry = true;
    } else if (state.calendar.loading) {
      const total = state.calendar.ecoTargets.length;
      if (state.calendar.sessions === null) {
        statusText = "Loading calendar…";
      } else if (state.calendar.ecoDone < total) {
        statusText = `Calculating ECO: ${state.calendar.ecoDone} of ${total} sessions…`;
      } else {
        statusText = "Refreshing…";
      }
    }
  }
  const settingsBtn = document.getElementById("calendar-settings");
  if (settingsBtn) settingsBtn.classList.toggle("hidden", !showSettings);
  setText("calendar-status", statusText);
  setText("calendar-error", errorText);
  const retryBtn = document.getElementById("calendar-retry");
  if (retryBtn) retryBtn.classList.toggle("hidden", !showRetry);
  const content = document.getElementById("calendar-content");
  if (content) content.classList.toggle("hidden", !showContent);
  renderCalendarTable(showContent ? state.calendar.summary : null);
  setText(
    "calendar-summary",
    showContent ? weeklySessionSummary(state.calendar.sessions, state.athlete.today) : ""
  );
  renderCalendarDays(showContent, weekStart);
  renderDayDialog();
}

function ensureDayContext() {
  if (state.dayContext.timer !== null) {
    clearTimeout(state.dayContext.timer);
    state.dayContext.timer = null;
  }
  if (state.activeTab !== "builder") {
    renderDayContext();
    return;
  }
  if (!state.athlete.contextLoaded) {
    renderDayContext();
    return;
  }
  const athleteId = state.athlete.id;
  const date = state.athlete.date;
  if (athleteId === null || !isUsableDayContextDate(date)) {
    renderDayContext();
    return;
  }
  const key = `${athleteId}|${date}`;
  if (state.dayContext.requestedKey === key) {
    renderDayContext();
    return;
  }
  state.dayContext.requestedKey = key;
  loadDayContext(athleteId, date);
}

async function loadDayContext(athleteId, date) {
  const seq = ++state.dayContext.seq;
  state.dayContext.loading = true;
  state.dayContext.error = "";
  renderDayContext();
  const days = [];
  for (let offset = -3; offset <= 3; offset += 1) days.push(addDaysIso(date, offset));
  try {
    const sessions = await invokeCore("athlete_calendar", {
      athleteId,
      start: days[0],
      end: days[days.length - 1],
      athleteZones: state.athlete.zones
    });
    if (state.dayContext.seq !== seq) return;
    state.dayContext.days = days;
    state.dayContext.sessions = Array.isArray(sessions) ? sessions : [];
    state.dayContext.loading = false;
    renderDayContext();
  } catch (error) {
    if (state.dayContext.seq !== seq) return;
    state.dayContext.loading = false;
    state.dayContext.error = formatError(error);
    renderDayContext();
    await resyncAuthAfter(error);
  }
}

function scheduleDayContext() {
  if (state.dayContext.timer !== null) {
    clearTimeout(state.dayContext.timer);
    state.dayContext.timer = null;
  }
  if (state.athlete.id === null || !isUsableDayContextDate(state.athlete.date)) {
    state.dayContext.requestedKey = null;
    state.dayContext.seq += 1;
    state.dayContext.days = [];
    state.dayContext.sessions = null;
    state.dayContext.loading = false;
    state.dayContext.error = "";
    renderDayContext();
    return;
  }
  if (state.activeTab !== "builder" || !state.athlete.contextLoaded) {
    renderDayContext();
    return;
  }
  state.dayContext.timer = setTimeout(() => {
    state.dayContext.timer = null;
    ensureDayContext();
    renderDayContext();
  }, 300);
  renderDayContext();
}

function onDayContextRetry() {
  state.dayContext.requestedKey = null;
  state.dayContext.error = "";
  ensureDayContext();
}

function renderDayContext() {
  const container = document.getElementById("day-context");
  if (!container) return;
  const athleteId = state.athlete.id;
  const date = state.athlete.date;
  // A failed athlete context already has its own message and retry above.
  const contextFailed = !state.athlete.contextLoaded && Boolean(state.athleteError);
  if (athleteId === null || !isUsableDayContextDate(date) || contextFailed) {
    state.dayContext.rendered = [];
    container.classList.add("hidden");
    container.replaceChildren();
    container.removeAttribute("aria-busy");
    return;
  }
  container.classList.remove("hidden");
  const busy = state.dayContext.loading || state.dayContext.timer !== null;
  container.setAttribute("aria-busy", busy ? "true" : "false");
  // Unrelated renders must not rebuild the strip: that drops its focus and scroll.
  const shown = [
    state.dayContext.days,
    state.dayContext.sessions,
    state.dayContext.error,
    date,
    state.athlete.today
  ];
  if (
    container.childElementCount > 0 &&
    shown.every((value, index) => value === state.dayContext.rendered[index])
  ) {
    return;
  }
  state.dayContext.rendered = shown;
  const children = [];
  if (state.dayContext.error) {
    const errorBox = h("div", { class: "day-context-error" });
    errorBox.appendChild(
      h("p", { class: "error", role: "alert", text: state.dayContext.error })
    );
    const retry = h("button", { class: "btn small", type: "button", text: "Try again" });
    retry.addEventListener("click", onDayContextRetry);
    errorBox.appendChild(retry);
    children.push(errorBox);
  }
  if (state.dayContext.days.length > 0) {
    if (state.dayContext.sessions !== null) {
      const grid = renderDayGrid(state.dayContext.days, state.dayContext.sessions, {
        selected: date,
        today: state.athlete.today,
        compact: true,
        selectDay: (day) => selectAthleteDate(day),
        openDay: (day, workoutId) => openDayDialog("builder", day, workoutId)
      });
      children.push(
        h(
          "div",
          { class: "day-strip", role: "region", "aria-label": "Days around the selected date" },
          grid
        )
      );
    }
  } else if (!state.dayContext.error) {
    children.push(
      h("p", { class: "muted day-context-loading", text: "Loading nearby days…" })
    );
  }
  replaceKeepingFocus(container, ...children);
  applyDayLocks();
  centerDayStrip();
}

/** Where the strip scrolls (narrow windows), keep the selected day in view. */
function centerDayStrip() {
  const strip = document.querySelector("#day-context .day-strip");
  if (!strip) return;
  const selected = strip.querySelector(".day-card.selected");
  if (strip.scrollWidth > strip.clientWidth && selected) {
    strip.scrollLeft = selected.offsetLeft - (strip.clientWidth - selected.offsetWidth) / 2;
  }
}

/* ---------- Sidebar and tabs ---------- */

function readSidebarPreference() {
  try {
    return window.localStorage.getItem(SIDEBAR_STORAGE_KEY) === "true";
  } catch (error) {
    return false;
  }
}

function persistSidebarPreference(collapsed) {
  try {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, collapsed ? "true" : "false");
  } catch (error) {
    // Storage unavailable: keep the in-memory state.
  }
}

function applySidebar() {
  const shell = document.getElementById("app");
  if (shell) shell.classList.toggle("sidebar-collapsed", state.sidebarCollapsed);
  for (const tab of document.querySelectorAll(".tab")) {
    if (!state.sidebarCollapsed) {
      tab.removeAttribute("title");
      continue;
    }
    const labelNode = tab.querySelector(".tab-label");
    if (labelNode) tab.title = labelNode.textContent;
  }
  applyUpdateRailTitle();
  const toggle = document.getElementById("sidebar-toggle");
  if (!toggle) return;
  const label = state.sidebarCollapsed ? "Expand navigation" : "Collapse navigation";
  toggle.setAttribute("aria-label", label);
  toggle.title = label;
  setIcon(toggle, state.sidebarCollapsed ? "panel-expand" : "panel-collapse");
}

function switchSidebar() {
  state.sidebarCollapsed = !state.sidebarCollapsed;
  persistSidebarPreference(state.sidebarCollapsed);
  applySidebar();
  centerDayStrip();
}

/* ---------- Artifact pane and Artifacts view ---------- */

function artifactKindOf(artifact) {
  return artifact && artifact.spec && typeof artifact.spec.kind === "string" ? artifact.spec.kind : "";
}

function artifactProjectName(projectId) {
  if (!projectId) return "";
  const project = state.artifactsView.projects.find((item) => item && item.id === projectId);
  return project ? project.name : "";
}

function setArtifactPaneBusy(busy) {
  state.artifactPane.busy = Boolean(busy);
}

function clampPaneWidth(value) {
  const numeric = Number(value);
  const width = Number.isFinite(numeric) ? numeric : PANE_DEFAULT_WIDTH;
  return Math.round(Math.max(PANE_MIN_WIDTH, Math.min(PANE_MAX_WIDTH, width)));
}

function readPaneWidth() {
  try {
    const stored = window.localStorage.getItem(PANE_WIDTH_STORAGE_KEY);
    if (stored !== null && stored !== "") return clampPaneWidth(parseFloat(stored));
  } catch (error) {
    // Storage unavailable: use the default width.
  }
  return PANE_DEFAULT_WIDTH;
}

function persistPaneWidth(width) {
  try {
    window.localStorage.setItem(PANE_WIDTH_STORAGE_KEY, String(width));
  } catch (error) {
    // Storage unavailable: keep the in-memory width.
  }
}

function applyPaneWidth(width) {
  const next = clampPaneWidth(width);
  state.artifactPane.width = next;
  const chatTab = document.getElementById("chat-tab");
  if (chatTab) chatTab.style.setProperty("--pane-width", `${next}px`);
  const divider = document.getElementById("artifact-pane-divider");
  if (divider) {
    divider.setAttribute("aria-valuenow", String(next));
    divider.setAttribute("aria-valuetext", `${next} pixels`);
  }
  return next;
}

function initPaneWidth() {
  applyPaneWidth(readPaneWidth());
}

function bindPaneDivider() {
  const divider = document.getElementById("artifact-pane-divider");
  if (!divider) return;
  divider.setAttribute("role", "separator");
  divider.setAttribute("aria-orientation", "vertical");
  divider.setAttribute("aria-label", "Resize artifact pane");
  divider.setAttribute("aria-valuemin", String(PANE_MIN_WIDTH));
  divider.setAttribute("aria-valuemax", String(PANE_MAX_WIDTH));
  divider.tabIndex = 0;
  applyPaneWidth(state.artifactPane.width === null ? readPaneWidth() : state.artifactPane.width);
  let drag = null;
  divider.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    drag = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startWidth: state.artifactPane.width || readPaneWidth()
    };
    if (typeof divider.setPointerCapture === "function") {
      try {
        divider.setPointerCapture(event.pointerId);
      } catch (error) {
        // Pointer capture is best-effort.
      }
    }
    divider.classList.add("dragging");
    event.preventDefault();
  });
  divider.addEventListener("pointermove", (event) => {
    if (!drag || event.pointerId !== drag.pointerId) return;
    applyPaneWidth(drag.startWidth + (drag.startX - event.clientX));
  });
  const endDrag = (event) => {
    if (!drag) return;
    if (event && event.pointerId !== undefined && event.pointerId !== drag.pointerId) return;
    const pointerId = drag.pointerId;
    drag = null;
    divider.classList.remove("dragging");
    if (typeof divider.releasePointerCapture === "function") {
      try {
        if (!divider.hasPointerCapture || divider.hasPointerCapture(pointerId)) {
          divider.releasePointerCapture(pointerId);
        }
      } catch (error) {
        // Already released.
      }
    }
    persistPaneWidth(state.artifactPane.width || readPaneWidth());
  };
  divider.addEventListener("pointerup", endDrag);
  divider.addEventListener("pointercancel", endDrag);
  divider.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const delta = event.key === "ArrowLeft" ? 20 : -20;
    const next = applyPaneWidth((state.artifactPane.width || readPaneWidth()) + delta);
    persistPaneWidth(next);
  });
}

function canRestoreFocus(node) {
  if (!node || typeof node.focus !== "function" || !node.isConnected) return false;
  if (node.disabled || node.hidden) return false;
  if (node.closest && node.closest("[hidden], [inert]")) return false;
  const rects = node.getClientRects ? node.getClientRects() : null;
  return Boolean(rects && rects.length > 0);
}

function restorePaneFocus(opener) {
  if (!canRestoreFocus(opener)) return false;
  try {
    opener.focus();
    return document.activeElement === opener;
  } catch (error) {
    return false;
  }
}

function renderStatusWithPath(id, text, path) {
  const node = document.getElementById(id);
  if (!node) return;
  const label = text || "";
  if (!label || !path) {
    setText(id, label);
    return;
  }
  node.replaceChildren();
  node.appendChild(document.createTextNode(`${label} `));
  const button = h("button", { class: "btn small", type: "button", text: "Show in Finder" });
  button.addEventListener("click", () => {
    void revealPath(path);
  });
  node.appendChild(button);
}

async function revealPath(path) {
  if (!path) return false;
  try {
    await invokeCore("reveal_path", { path });
    return true;
  } catch (error) {
    const text = formatError(error);
    state.artifactPane.error = text;
    state.artifactsView.error = text;
    setText("artifact-pane-error", text);
    setText("artifacts-error", text);
    if (state.activeTab === "artifacts") renderArtifactsList();
    return false;
  }
}

function showSavedPath(path) {
  const text = path ? `Saved to ${path}` : "Saved.";
  state.artifactPane.status = text;
  state.artifactPane.savedPath = path || "";
  state.artifactsView.status = text;
  state.artifactsView.savedPath = path || "";
  renderStatusWithPath("artifact-pane-status", text, path);
  renderStatusWithPath("artifacts-status", text, path);
}

function notifyChatArtifactUpdated(artifact) {
  if (window.OpenPeaksChat && typeof window.OpenPeaksChat.updateArtifact === "function") {
    window.OpenPeaksChat.updateArtifact(artifact);
  }
}

function updateArtifactCollections(artifact) {
  if (!artifact || !artifact.id) return;
  if (Array.isArray(state.artifactsView.items)) {
    let found = false;
    state.artifactsView.items = state.artifactsView.items.map((item) => {
      if (item && item.id === artifact.id) {
        found = true;
        return artifact;
      }
      return item;
    });
    if (!found) state.artifactsView.items.unshift(artifact);
  }
  notifyChatArtifactUpdated(artifact);
  if (state.activeTab === "artifacts") renderArtifactsList();
}

function noteArtifactUpdated(artifact) {
  if (!artifact || !artifact.id) return;
  updateArtifactCollections(artifact);
  if (state.artifactPane.artifact && state.artifactPane.artifact.id === artifact.id) {
    state.artifactPane.artifact = artifact;
    if (!document.getElementById("artifact-pane").hidden) renderArtifactPane();
  }
}

function artifactPaneFallback(artifact) {
  let text;
  try {
    text = JSON.stringify(
      {
        title: artifact.title,
        version: artifact.version,
        spec: artifact.spec,
        resolved: artifact.resolved
      },
      null,
      2
    );
  } catch (error) {
    text = String(artifact.title || "Artifact");
  }
  return h("pre", { class: "artifact-fallback", text });
}

function applyArtifactPaneLayout() {
  const app = document.getElementById("app");
  const pane = document.getElementById("artifact-pane");
  const backdrop = document.getElementById("artifact-pane-backdrop");
  const open = Boolean(state.artifactPane.artifact) && Boolean(pane) && !pane.hidden;
  const docked = open && Boolean(state.artifactPane.docked);
  if (app) app.classList.toggle("has-docked-pane", docked);
  if (backdrop) backdrop.classList.toggle("hidden", !open || docked);
}

function renderArtifactPaneAthlete(artifact, kind) {
  const row = document.getElementById("artifact-pane-athlete");
  const select = document.getElementById("artifact-pane-athlete-select");
  if (!row || !select) return;
  const show = kind === "athlete_dashboard";
  row.hidden = !show;
  if (!show) {
    select.replaceChildren();
    return;
  }
  const roster = state.tp && Array.isArray(state.tp.athletes) ? state.tp.athletes : [];
  const stored = artifact && artifact.spec && artifact.spec.athlete ? artifact.spec.athlete : null;
  const storedId = stored && stored.athlete_id != null ? String(stored.athlete_id) : "";
  const options = [];
  let found = false;
  for (const athlete of roster) {
    if (!athlete || athlete.id === undefined || athlete.id === null) continue;
    const option = document.createElement("option");
    option.value = String(athlete.id);
    option.textContent = athlete.display_name || `Athlete ${athlete.id}`;
    if (storedId && option.value === storedId) found = true;
    options.push(option);
  }
  if (storedId && !found) {
    const option = document.createElement("option");
    option.value = storedId;
    option.textContent = stored && stored.display_name ? stored.display_name : `Athlete ${storedId}`;
    options.push(option);
  }
  select.replaceChildren(...options);
  select.value = storedId;
}

function applyArtifactPaneControls() {
  const pending = Boolean(state.artifactPane.refreshPending || state.artifactPane.switchPending);
  const body = document.getElementById("artifact-pane-body");
  const refreshBtn = body ? body.querySelector('[data-artifact-action="onRefresh"]') : null;
  if (refreshBtn) refreshBtn.disabled = pending;
  const select = document.getElementById("artifact-pane-athlete-select");
  if (select) select.disabled = pending;
}

function renderArtifactPane() {
  const pane = document.getElementById("artifact-pane");
  const artifact = state.artifactPane.artifact;
  if (!pane) return;
  if (!artifact) {
    pane.hidden = true;
    state.artifactPane.docked = false;
    applyArtifactPaneLayout();
    return;
  }
  pane.hidden = false;
  applyArtifactPaneLayout();
  setText("artifact-pane-title", artifact.title || "Untitled artifact");
  const meta = [];
  const kind = artifactKindOf(artifact);
  if (kind) meta.push(uiKindLabel(kind));
  if (artifact.version != null) meta.push(`v${artifact.version}`);
  if (artifact.updated_at) meta.push(`Updated ${uiFormatDateTime(artifact.updated_at)}`);
  setText("artifact-pane-meta", meta.join(" · "));
  const statusText = state.artifactPane.status || "";
  renderStatusWithPath(
    "artifact-pane-status",
    statusText,
    statusText ? state.artifactPane.savedPath : ""
  );
  setText("artifact-pane-error", state.artifactPane.error || "");
  setArtifactPaneBusy(state.artifactPane.busy);
  renderArtifactPaneAthlete(artifact, kind);

  const body = document.getElementById("artifact-pane-body");
  if (!body) return;
  const id = artifact.id;
  const callbacks = {
    onRefresh: async () => {
      try {
        setArtifactPaneBusy(true);
        return await refreshArtifactById(id);
      } catch (error) {
        return null;
      } finally {
        setArtifactPaneBusy(false);
      }
    },
    onExport: async () => {
      const opener = document.activeElement;
      try {
        setArtifactPaneBusy(true);
        return await exportArtifactById(id, { body, opener });
      } catch (error) {
        return null;
      } finally {
        setArtifactPaneBusy(false);
      }
    },
    onDelete: async () => {
      try {
        setArtifactPaneBusy(true);
        return await deleteArtifactById(id);
      } catch (error) {
        return null;
      } finally {
        setArtifactPaneBusy(false);
      }
    }
  };
  let rendered = false;
  if (window.OpenPeaksArtifacts && typeof window.OpenPeaksArtifacts.render === "function") {
    try {
      window.OpenPeaksArtifacts.render(body, artifact, callbacks);
      rendered = true;
    } catch (error) {
      state.artifactPane.error = "The artifact could not be displayed. Showing its raw data instead.";
      setText("artifact-pane-error", state.artifactPane.error);
      body.replaceChildren();
    }
  } else {
    body.replaceChildren();
  }
  if (!rendered) body.appendChild(artifactPaneFallback(artifact));
  applyArtifactPaneControls();
}

function openArtifactPane(artifact, options) {
  if (!artifact) return;
  const opts = options && typeof options === "object" ? options : {};
  const wasOpen = Boolean(state.artifactPane.artifact);
  if (opts.opener) {
    state.artifactPane.opener = opts.opener;
  } else if (!wasOpen) {
    const active = document.activeElement;
    state.artifactPane.opener = active && active !== document.body ? active : null;
  }
  state.artifactPane.docked = state.activeTab === "chat";
  state.artifactPane.artifact = artifact;
  state.artifactPane.status = "";
  state.artifactPane.error = "";
  state.artifactPane.savedPath = "";
  state.artifactPane.busy = false;
  state.artifactPane.epoch += 1;
  state.artifactPane.refreshPending = false;
  state.artifactPane.switchPending = false;
  renderArtifactPane();
  if (!state.artifactPane.docked) {
    const closeBtn = document.getElementById("artifact-pane-close");
    if (closeBtn) closeBtn.focus();
  }
}

function closeArtifactPane(options) {
  const opts = options && typeof options === "object" && !(options instanceof Event) ? options : {};
  const restore = opts.restoreFocus !== false;
  const opener = state.artifactPane.opener;
  state.artifactPane.artifact = null;
  state.artifactPane.status = "";
  state.artifactPane.error = "";
  state.artifactPane.savedPath = "";
  state.artifactPane.busy = false;
  state.artifactPane.opener = null;
  state.artifactPane.docked = false;
  state.artifactPane.epoch += 1;
  state.artifactPane.refreshPending = false;
  state.artifactPane.switchPending = false;
  const pane = document.getElementById("artifact-pane");
  if (pane) pane.hidden = true;
  const athleteRow = document.getElementById("artifact-pane-athlete");
  if (athleteRow) athleteRow.hidden = true;
  applyArtifactPaneLayout();
  if (restore) restorePaneFocus(opener);
}

function findArtifactById(id) {
  if (state.artifactPane.artifact && state.artifactPane.artifact.id === id) {
    return state.artifactPane.artifact;
  }
  if (Array.isArray(state.artifactsView.items)) {
    const found = state.artifactsView.items.find((item) => item && item.id === id);
    if (found) return found;
  }
  return null;
}

function focusArtifactsAfterDelete() {
  const list = document.getElementById("artifacts-list");
  const target =
    (list && list.querySelector("button:not(:disabled)")) ||
    document.getElementById("artifacts-refresh");
  if (target && typeof target.focus === "function") target.focus();
}

async function refreshArtifactById(id) {
  const pane = state.artifactPane;
  const paneEl = document.getElementById("artifact-pane");
  const epoch = pane.epoch;
  const showedAtStart = Boolean(pane.artifact && pane.artifact.id === id);
  const isCurrent = () => pane.epoch === epoch && Boolean(pane.artifact) && pane.artifact.id === id;
  if (showedAtStart) pane.error = "";
  state.artifactsView.error = "";
  if (showedAtStart) {
    pane.refreshPending = true;
    pane.status = "Refreshing…";
    pane.savedPath = "";
    renderStatusWithPath("artifact-pane-status", "Refreshing…", "");
    applyArtifactPaneControls();
  }
  try {
    const updated = await invokeCore("artifact_refresh", { id });
    if (pane.epoch === epoch && showedAtStart) pane.refreshPending = false;
    updateArtifactCollections(updated);
    if (isCurrent()) {
      pane.artifact = updated;
      pane.status = "Updated just now";
      pane.savedPath = "";
      pane.error = "";
      if (paneEl && !paneEl.hidden) renderArtifactPane();
      else applyArtifactPaneControls();
    } else if (pane.epoch === epoch) {
      applyArtifactPaneControls();
    }
    return updated;
  } catch (error) {
    const text = formatError(error);
    if (pane.epoch === epoch && showedAtStart) pane.refreshPending = false;
    if (isCurrent()) {
      pane.status = "";
      pane.savedPath = "";
      pane.error = text;
      renderStatusWithPath("artifact-pane-status", "", "");
      setText("artifact-pane-error", text);
      applyArtifactPaneControls();
    } else if (pane.epoch === epoch) {
      applyArtifactPaneControls();
    }
    state.artifactsView.error = text;
    if (state.activeTab === "artifacts") renderArtifactsList();
    throw error;
  }
}

async function switchArtifactAthlete(id, athleteId, athleteName) {
  const pane = state.artifactPane;
  const artifact = pane.artifact;
  if (!artifact || artifact.id !== id) return null;
  const epoch = pane.epoch;
  const isCurrent = () => pane.epoch === epoch && Boolean(pane.artifact) && pane.artifact.id === id;
  const name = athleteName || "athlete";
  pane.switchPending = true;
  pane.error = "";
  pane.status = `Loading ${name}…`;
  pane.savedPath = "";
  renderStatusWithPath("artifact-pane-status", pane.status, "");
  setText("artifact-pane-error", "");
  applyArtifactPaneControls();
  try {
    const updated = await invokeCore("artifact_set_athlete", { id, athleteId });
    if (pane.epoch === epoch) pane.switchPending = false;
    updateArtifactCollections(updated);
    if (isCurrent()) {
      pane.artifact = updated;
      pane.status = "";
      pane.savedPath = "";
      pane.error = "";
      if (!document.getElementById("artifact-pane").hidden) renderArtifactPane();
      else applyArtifactPaneControls();
    } else if (pane.epoch === epoch) {
      applyArtifactPaneControls();
    }
    return updated;
  } catch (error) {
    const text = formatError(error);
    if (isCurrent()) {
      pane.switchPending = false;
      pane.status = "";
      pane.savedPath = "";
      pane.error = text;
      renderStatusWithPath("artifact-pane-status", "", "");
      setText("artifact-pane-error", text);
      const select = document.getElementById("artifact-pane-athlete-select");
      if (select) {
        const stored = artifact.spec && artifact.spec.athlete ? artifact.spec.athlete.athlete_id : null;
        select.value = stored !== null && stored !== undefined ? String(stored) : "";
      }
      applyArtifactPaneControls();
    } else if (pane.epoch === epoch) {
      pane.switchPending = false;
      applyArtifactPaneControls();
    }
    throw error;
  }
}

async function onArtifactPaneAthleteChange() {
  const select = document.getElementById("artifact-pane-athlete-select");
  const artifact = state.artifactPane.artifact;
  if (!select || !artifact) return;
  if (state.artifactPane.switchPending || state.artifactPane.refreshPending) return;
  const athleteId = Number(select.value);
  if (!Number.isFinite(athleteId)) return;
  const stored =
    artifact.spec && artifact.spec.athlete ? artifact.spec.athlete.athlete_id : null;
  if (stored !== null && stored !== undefined && String(stored) === String(athleteId)) return;
  const option = select.options[select.selectedIndex];
  const name = option ? option.textContent : `Athlete ${athleteId}`;
  try {
    await switchArtifactAthlete(artifact.id, athleteId, name);
  } catch (error) {
    // The error is shown in the pane and the select was restored.
  }
}

let exportFormatDialog = null;

function readExportFormatPreference() {
  try {
    const stored = window.localStorage.getItem(EXPORT_FORMAT_STORAGE_KEY);
    if (typeof stored === "string" && stored) return stored;
  } catch (error) {
    // Storage unavailable: default to HTML.
  }
  return "";
}

function persistExportFormatPreference(format) {
  if (!format) return;
  try {
    window.localStorage.setItem(EXPORT_FORMAT_STORAGE_KEY, format);
  } catch (error) {
    // Storage unavailable: the choice is not remembered.
  }
}

function exportFormatsForArtifact(artifact) {
  const kind = artifactKindOf(artifact);
  if (kind === "chart") {
    return [
      { key: "html", label: "HTML (with chart)" },
      { key: "csv", label: "CSV" }
    ];
  }
  if (kind === "dashboard" || kind === "athlete_dashboard" || kind === "report") {
    return [
      { key: "html", label: "HTML (with charts)" },
      { key: "markdown", label: "Markdown" }
    ];
  }
  return [{ key: "html", label: "HTML" }];
}

function exportFormatChooserActive() {
  return Boolean(exportFormatDialog && exportFormatDialog.active);
}

function ensureExportFormatDialog() {
  if (exportFormatDialog) return exportFormatDialog;
  // The shared confirm dialog carries the .confirm-dialog actions-row styling
  // (16px gap, 14px top margin, right-aligned) in shared.css.
  const dialog = document.getElementById("confirm-dialog");
  if (dialog) {
    const backdrop = document.getElementById("restart-backdrop");
    if (backdrop) {
      backdrop.addEventListener("click", () => {
        if (exportFormatChooserActive()) finishExportFormatChoice(null);
      });
    }
    exportFormatDialog = { dialog, backdrop, active: null };
    return exportFormatDialog;
  }
  const fallback = document.createElement("dialog");
  fallback.id = "export-format-dialog";
  fallback.className = "day-dialog confirm-dialog";
  fallback.setAttribute("aria-modal", "true");
  fallback.setAttribute("aria-labelledby", "export-format-title");
  const fallbackBackdrop = document.createElement("div");
  fallbackBackdrop.id = "export-format-backdrop";
  fallbackBackdrop.className = "day-backdrop";
  document.body.appendChild(fallback);
  document.body.appendChild(fallbackBackdrop);
  exportFormatDialog = { dialog: fallback, backdrop: fallbackBackdrop, active: null };
  fallbackBackdrop.addEventListener("click", () => finishExportFormatChoice(null));
  return exportFormatDialog;
}

function restoreFocusTo(opener) {
  if (!opener || typeof opener.focus !== "function" || !opener.isConnected) return;
  if (opener.disabled) return;
  try {
    opener.focus();
  } catch (error) {
    // The opener may be gone after a re-render.
  }
}

function finishExportFormatChoice(format) {
  const chooser = exportFormatDialog;
  if (!chooser || !chooser.active) return;
  const { resolve, opener } = chooser.active;
  chooser.active = null;
  if (chooser.dialog.open) chooser.dialog.close();
  const app = document.getElementById("app");
  if (app) app.inert = false;
  if (resolve) resolve(format);
  restoreFocusTo(opener);
}

function openExportFormatChooser(artifact, opener) {
  const formats = exportFormatsForArtifact(artifact);
  if (formats.length <= 1) return Promise.resolve(formats[0].key);
  const stored = readExportFormatPreference();
  const preferred = formats.find((entry) => entry.key === stored) || formats[0];
  const ordered = [preferred, ...formats.filter((entry) => entry !== preferred)];
  const chooser = ensureExportFormatDialog();
  if (chooser.active) finishExportFormatChoice(null);
  const dialog = chooser.dialog;
  const title = artifact && artifact.title ? artifact.title : "this artifact";
  const buttons = new Map();
  for (const entry of ordered) {
    const button = h("button", {
      type: "button",
      class: entry === preferred ? "btn primary" : "btn",
      text: entry.label,
      dataset: { format: entry.key }
    });
    button.addEventListener("click", () => {
      persistExportFormatPreference(entry.key);
      finishExportFormatChoice(entry.key);
    });
    buttons.set(entry.key, button);
  }
  const cancelBtn = h("button", {
    id: "export-format-cancel",
    type: "button",
    class: "btn",
    text: "Cancel"
  });
  cancelBtn.addEventListener("click", () => finishExportFormatChoice(null));
  const actions = h("div", { class: "row compact day-dialog-actions confirm-dialog-actions" });
  for (const entry of ordered) actions.appendChild(buttons.get(entry.key));
  actions.appendChild(cancelBtn);
  // The shared confirm dialog is labelled by confirm-dialog-title; the fallback
  // dialog by export-format-title. Use whichever the dialog points at.
  const titleId = dialog.getAttribute("aria-labelledby") || "export-format-title";
  dialog.replaceChildren(
    h(
      "div",
      { class: "day-dialog-body" },
      h("h2", { id: titleId, text: "Export format" }),
      h("p", { class: "confirm-dialog-message", text: `Choose a format for “${title}”.` }),
      actions
    )
  );
  const promise = new Promise((resolve) => {
    chooser.active = { resolve, opener: opener || null };
  });
  const app = document.getElementById("app");
  if (app) app.inert = true;
  dialog.show();
  const preferredBtn = buttons.get(preferred.key);
  if (preferredBtn) preferredBtn.focus();
  return promise;
}

async function exportArtifactById(id, options) {
  const opts = options && typeof options === "object" ? options : {};
  state.artifactPane.error = "";
  state.artifactsView.error = "";
  try {
    const artifact = findArtifactById(id);
    let format = typeof opts.format === "string" && opts.format ? opts.format : "";
    if (!format) {
      if (artifact) {
        format = await openExportFormatChooser(artifact, opts.opener || document.activeElement);
        if (!format) return null;
      } else {
        format = "html";
      }
    }
    const api = window.OpenPeaksArtifacts;
    let path;
    if (format === "html" && artifact && api && typeof api.exportable === "function") {
      let body = opts.body || null;
      if (!body && state.artifactPane.artifact && state.artifactPane.artifact.id === id) {
        body = document.getElementById("artifact-pane-body");
      }
      if (!body) {
        const temp = document.createElement("div");
        if (typeof api.render === "function") {
          try {
            api.render(temp, artifact, {});
          } catch (error) {
            // Export the artifact data even if a visual cannot be rendered.
          }
        }
        body = temp;
      }
      const html = api.exportable(artifact, body);
      if (typeof html === "string") {
        path = await invokeCore("artifact_export_html", {
          title: artifact.title || "Artifact",
          html
        });
      } else {
        path = await invokeCore("artifact_export", { id });
      }
    } else {
      path = await invokeCore("artifact_export", { id });
    }
    showSavedPath(path);
    return path;
  } catch (error) {
    const text = formatError(error);
    state.artifactPane.error = text;
    state.artifactsView.error = text;
    setText("artifact-pane-error", text);
    if (state.activeTab === "artifacts") renderArtifactsList();
    throw error;
  }
}

async function deleteArtifactById(id) {
  if (!id) return false;
  let artifact = state.artifactPane.artifact && state.artifactPane.artifact.id === id
    ? state.artifactPane.artifact
    : findArtifactById(id);
  const title = artifact && artifact.title ? artifact.title : "this artifact";
  if (!window.OpenPeaksDialog || typeof window.OpenPeaksDialog.confirm !== "function") {
    return false;
  }
  const confirmed = await window.OpenPeaksDialog.confirm({
    title: `Delete “${title}”?`,
    message: "This cannot be undone.",
    confirmLabel: "Delete",
    opener: document.activeElement
  });
  if (!confirmed) return false;
  state.artifactPane.error = "";
  state.artifactsView.error = "";
  try {
    await invokeCore("artifact_delete", { id });
    if (Array.isArray(state.artifactsView.items)) {
      state.artifactsView.items = state.artifactsView.items.filter((item) => item && item.id !== id);
    }
    if (state.artifactPane.artifact && state.artifactPane.artifact.id === id) {
      closeArtifactPane();
    }
    if (window.OpenPeaksChat && typeof window.OpenPeaksChat.removeArtifact === "function") {
      window.OpenPeaksChat.removeArtifact(id);
    }
    state.artifactsView.status = "Artifact deleted.";
    state.artifactsView.savedPath = "";
    if (state.activeTab === "artifacts") {
      renderArtifactsList();
      focusArtifactsAfterDelete();
    }
    return true;
  } catch (error) {
    const text = formatError(error);
    state.artifactPane.error = text;
    state.artifactsView.error = text;
    setText("artifact-pane-error", text);
    if (state.activeTab === "artifacts") renderArtifactsList();
    return false;
  }
}

let composeDashboard = null;

function composeRosterState() {
  if (!state.tp || !state.tp.loaded) {
    return { available: false, message: "Checking the TrainingPeaks roster…" };
  }
  if (state.tp.failed) {
    return {
      available: false,
      message: state.tpError
        ? `The TrainingPeaks roster is unavailable: ${state.tpError}`
        : "The TrainingPeaks roster is unavailable. Retry from Settings."
    };
  }
  if (!state.tp.signedIn) {
    return { available: false, message: "Sign in to TrainingPeaks in Settings to choose an athlete." };
  }
  const roster = Array.isArray(state.tp.athletes) ? state.tp.athletes : [];
  if (roster.length === 0) {
    return { available: false, message: "No athletes were found on your TrainingPeaks account." };
  }
  return { available: true, roster };
}

function composeBlockerReason(view, id) {
  if (!view || !view.blockers || id === null || id === undefined) return null;
  const key = String(id);
  if (!Object.prototype.hasOwnProperty.call(view.blockers, key)) return null;
  const raw = view.blockers[key];
  return typeof raw === "string" ? raw.trim() : String(raw == null ? "" : raw).trim();
}

async function loadComposeBlockers(view) {
  let blockers = {};
  try {
    const result = await invokeCore("artifact_compose_blockers");
    if (result && typeof result === "object" && !Array.isArray(result)) blockers = result;
  } catch (error) {
    blockers = {};
  }
  if (composeDashboard !== view || !view.active) return;
  view.blockers = blockers;
  for (const id of Array.from(view.selectedIds)) {
    if (composeBlockerReason(view, id) !== null) view.selectedIds.delete(id);
  }
  renderComposeDashboardDialog();
}

function syncComposeDashboardControls(view) {
  if (!view || !view.dialog) return;
  const busy = Boolean(view.busy);
  for (const control of view.dialog.querySelectorAll("input, select, button")) {
    control.disabled = busy || control.dataset.blocked === "true";
  }
  const titleInput = document.getElementById("artifact-compose-title-input");
  const athleteSelect = document.getElementById("artifact-compose-athlete");
  const createBtn = document.getElementById("artifact-compose-create");
  if (createBtn) {
    const ready = Boolean(
      titleInput &&
        titleInput.value.trim() &&
        athleteSelect &&
        athleteSelect.value &&
        view.selectedIds.size > 0
    );
    createBtn.disabled = busy || !ready;
    createBtn.textContent = busy ? "Creating…" : "Create";
  }
  const progress = document.getElementById("artifact-compose-progress");
  if (progress) progress.classList.toggle("hidden", !busy);
  const progressBar = document.getElementById("artifact-compose-progress-bar");
  if (progressBar) progressBar.classList.toggle("hidden", !busy);
}

function renderComposeDashboardDialog() {
  const view = composeDashboard;
  if (!view || !view.dialog) return;
  const dialog = view.dialog;
  const active = document.activeElement;
  const focusId = active && dialog.contains(active) ? active.id : "";
  const body = h("div", { class: "day-dialog-body artifact-compose-body" });
  body.appendChild(h("h2", { id: "artifact-compose-heading", text: "New dashboard" }));

  const titleInput = h("input", {
    id: "artifact-compose-title-input",
    type: "text",
    value: view.title,
    maxlength: 200,
    autocomplete: "off"
  });
  titleInput.addEventListener("input", () => {
    view.title = titleInput.value;
    syncComposeDashboardControls(view);
  });
  body.appendChild(
    h(
      "label",
      { class: "field", for: "artifact-compose-title-input" },
      h("span", { class: "field-label", text: "Title" }),
      titleInput
    )
  );

  const artifactsSection = h("div", { class: "field-stack" });
  artifactsSection.appendChild(h("span", { class: "field-label", text: "Artifacts" }));
  artifactsSection.appendChild(
    h("p", {
      class: "muted artifact-compose-note artifact-compose-limit",
      text: "Choose 1 to 6 charts."
    })
  );
  const library = state.artifactsView;
  const items = Array.isArray(library.items) ? library.items.filter(Boolean) : [];
  if (Array.isArray(library.items)) {
    const availableIds = new Set(items.map((item) => item.id));
    for (const id of Array.from(view.selectedIds)) {
      if (!availableIds.has(id) || composeBlockerReason(view, id) !== null) {
        view.selectedIds.delete(id);
      }
    }
  }
  if (!library.loaded && library.loading) {
    artifactsSection.appendChild(h("p", { class: "muted", text: "Loading artifacts…" }));
  } else if (library.error && items.length === 0) {
    artifactsSection.appendChild(h("p", { class: "error", role: "alert", text: library.error }));
  } else if (items.length === 0) {
    artifactsSection.appendChild(
      h("p", {
        class: "muted",
        text: "No artifacts yet. Ask the assistant to build a chart, dashboard or report first."
      })
    );
  } else {
    const list = h("div", {
      id: "artifact-compose-artifacts",
      class: "artifact-compose-list",
      role: "group",
      "aria-label": "Artifacts"
    });
    items.forEach((artifact, index) => {
      const checkboxId = `artifact-compose-artifact-${index}`;
      const blockedReason = composeBlockerReason(view, artifact.id);
      const blocked = blockedReason !== null;
      if (blocked) view.selectedIds.delete(artifact.id);
      const checkbox = h("input", {
        id: checkboxId,
        type: "checkbox",
        value: artifact.id,
        disabled: blocked,
        dataset: { blocked: blocked ? "true" : "false" }
      });
      checkbox.checked = !blocked && view.selectedIds.has(artifact.id);
      checkbox.addEventListener("change", () => {
        if (checkbox.checked) view.selectedIds.add(artifact.id);
        else view.selectedIds.delete(artifact.id);
        syncComposeDashboardControls(view);
      });
      const body = h(
        "span",
        { class: "artifact-compose-item-body" },
        h(
          "span",
          { class: "artifact-compose-item-line" },
          h("span", {
            class: "artifact-compose-item-title",
            text: artifact.title || "Untitled artifact"
          }),
          h("span", {
            class: "artifact-compose-item-kind muted",
            text: uiKindLabel(artifactKindOf(artifact))
          })
        )
      );
      if (blocked) {
        body.appendChild(
          h("span", {
            class: "artifact-compose-item-reason",
            text: blockedReason ? `Not available — ${blockedReason}` : "Not available"
          })
        );
      }
      list.appendChild(
        h(
          "label",
          {
            class: `artifact-compose-item${blocked ? " unavailable" : ""}`,
            for: checkboxId
          },
          checkbox,
          body
        )
      );
    });
    artifactsSection.appendChild(list);
  }
  body.appendChild(artifactsSection);

  const rosterState = composeRosterState();
  const athleteSection = h("div", { class: "field-stack" });
  athleteSection.appendChild(
    rosterState.available
      ? h("label", { class: "field-label", for: "artifact-compose-athlete", text: "Athlete" })
      : h("span", { class: "field-label", text: "Athlete" })
  );
  if (!rosterState.available) {
    view.athleteId = "";
    athleteSection.appendChild(
      h("p", {
        id: "artifact-compose-athlete-unavailable",
        class: "muted artifact-compose-note",
        text: rosterState.message
      })
    );
  } else {
    const select = h("select", { id: "artifact-compose-athlete", "aria-label": "Athlete" });
    select.appendChild(h("option", { value: "", text: "Select an athlete" }));
    const valid = rosterState.roster.some(
      (athlete) => athlete && athlete.id != null && String(athlete.id) === String(view.athleteId)
    );
    if (!valid) view.athleteId = "";
    for (const athlete of rosterState.roster) {
      if (!athlete || athlete.id === undefined || athlete.id === null) continue;
      select.appendChild(
        h("option", {
          value: String(athlete.id),
          text: athlete.display_name || `Athlete ${athlete.id}`
        })
      );
    }
    select.value = view.athleteId;
    select.addEventListener("change", () => {
      view.athleteId = select.value;
      syncComposeDashboardControls(view);
    });
    athleteSection.appendChild(select);
  }
  body.appendChild(athleteSection);

  body.appendChild(
    h("p", {
      class: "muted artifact-compose-note",
      text: "Every chart is recalculated for the selected athlete. Fixed reference lines are left out because they may belong to one athlete."
    })
  );
  body.appendChild(
    h("p", {
      id: "artifact-compose-error",
      class: "error",
      role: "alert",
      text: view.error || ""
    })
  );
  body.appendChild(
    h("p", {
      id: "artifact-compose-progress",
      class: "muted artifact-compose-progress hidden",
      role: "status",
      text: "Creating dashboard…"
    })
  );
  body.appendChild(
    h("progress", {
      id: "artifact-compose-progress-bar",
      class: "artifact-compose-progress-bar hidden",
      "aria-label": "Creating dashboard"
    })
  );

  const actions = h("div", { class: "row compact artifact-compose-actions" });
  const createBtn = h("button", {
    id: "artifact-compose-create",
    class: "btn primary",
    type: "button",
    text: "Create"
  });
  createBtn.addEventListener("click", () => {
    void submitComposeDashboard();
  });
  const cancelBtn = h("button", {
    id: "artifact-compose-cancel",
    class: "btn",
    type: "button",
    text: "Cancel"
  });
  cancelBtn.addEventListener("click", () => closeComposeDashboardDialog());
  actions.appendChild(createBtn);
  actions.appendChild(cancelBtn);
  body.appendChild(actions);

  dialog.replaceChildren(body);
  syncComposeDashboardControls(view);
  if (focusId) {
    const node = document.getElementById(focusId);
    if (node && dialog.contains(node) && !node.disabled) node.focus();
  }
}

function hideComposeDashboardDialog(view, restoreFocus) {
  if (!view) return;
  view.active = false;
  if (view.dialog && view.dialog.open) view.dialog.close();
  const app = document.getElementById("app");
  if (app) app.inert = false;
  if (composeDashboard === view) composeDashboard = null;
  if (
    restoreFocus &&
    view.opener &&
    typeof view.opener.focus === "function" &&
    view.opener.isConnected &&
    !view.opener.disabled
  ) {
    try {
      view.opener.focus();
    } catch (error) {
      // The opener may be gone after a re-render.
    }
  }
}

function closeComposeDashboardDialog() {
  const view = composeDashboard;
  if (!view || view.busy) return;
  hideComposeDashboardDialog(view, true);
}

function openComposeDashboardDialog(opener) {
  const dialog = document.getElementById("artifact-compose-dialog");
  if (!dialog || dialog.open) return;
  composeDashboard = {
    dialog,
    active: true,
    busy: false,
    opener: opener || document.activeElement || null,
    title: "Athlete dashboard",
    selectedIds: new Set(),
    blockers: {},
    athleteId: "",
    error: ""
  };
  if (!state.artifactsView.loaded && !state.artifactsView.loading) {
    void loadArtifacts();
  }
  void loadComposeBlockers(composeDashboard);
  renderComposeDashboardDialog();
  dialog.show();
  const app = document.getElementById("app");
  if (app) app.inert = true;
  const titleInput = document.getElementById("artifact-compose-title-input");
  if (titleInput) {
    titleInput.focus();
    if (typeof titleInput.select === "function") titleInput.select();
  } else {
    const first = dialog.querySelector("button:not(:disabled), input:not(:disabled), select:not(:disabled)");
    if (first) first.focus();
  }
}

function trapComposeDashboardTab(event, dialog) {
  if (!dialog) return;
  const controls = Array.from(
    dialog.querySelectorAll(
      'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href]'
    )
  );
  if (!controls.length) {
    event.preventDefault();
    return;
  }
  const first = controls[0];
  const last = controls[controls.length - 1];
  const active = document.activeElement;
  if (event.shiftKey && (active === first || !dialog.contains(active))) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && (active === last || !dialog.contains(active))) {
    event.preventDefault();
    first.focus();
  }
}

async function submitComposeDashboard() {
  const view = composeDashboard;
  if (!view || view.busy) return;
  const titleInput = document.getElementById("artifact-compose-title-input");
  const athleteSelect = document.getElementById("artifact-compose-athlete");
  const title = titleInput ? titleInput.value.trim() : "";
  const athleteId = athleteSelect ? Number(athleteSelect.value) : NaN;
  const artifactIds = Array.from(view.selectedIds);
  if (!title || !artifactIds.length || !Number.isFinite(athleteId)) return;
  view.busy = true;
  view.error = "";
  setText("artifact-compose-error", "");
  syncComposeDashboardControls(view);
  try {
    const created = await invokeCore("artifact_compose_dashboard", {
      title,
      artifactIds,
      athleteId
    });
    if (composeDashboard !== view) return;
    hideComposeDashboardDialog(view, true);
    noteArtifactUpdated(created);
    openArtifactPane(created);
  } catch (error) {
    if (composeDashboard !== view) return;
    view.busy = false;
    view.error = formatError(error);
    setText("artifact-compose-error", view.error);
    syncComposeDashboardControls(view);
  }
}

function renderArtifactsStatus() {
  const view = state.artifactsView;
  const text = view.loading && !view.items ? "Loading artifacts…" : view.status || "";
  const path = text && view.status ? view.savedPath || "" : "";
  renderStatusWithPath("artifacts-status", text, path);
  setText("artifacts-error", view.error || "");
}

function artifactRowMenuButton(id) {
  const list = document.getElementById("artifacts-list");
  if (!list) return null;
  for (const row of list.querySelectorAll(".artifact-row")) {
    if (row.dataset.artifactId === String(id)) {
      return row.querySelector(".artifact-row-menu-btn");
    }
  }
  return null;
}

function focusArtifactMenu(id) {
  const list = document.getElementById("artifacts-list");
  if (!list) return;
  for (const row of list.querySelectorAll(".artifact-row")) {
    if (row.dataset.artifactId === String(id)) {
      const first = row.querySelector(".artifact-row-menu-item");
      if (first) first.focus();
      return;
    }
  }
}

function closeArtifactMenu(id, restoreFocus) {
  const closed = state.artifactsView.menuId;
  state.artifactsView.menuId = null;
  renderArtifactsList();
  const target = id !== null && id !== undefined ? id : closed;
  if (restoreFocus && target !== null && target !== undefined) {
    return artifactRowMenuButton(target);
  }
  return null;
}

function renderArtifactsList() {
  const view = state.artifactsView;
  renderArtifactsStatus();
  const container = document.getElementById("artifacts-list");
  if (!container) return;
  container.replaceChildren();
  const hasMenuTarget =
    Array.isArray(view.items) &&
    view.items.some(
      (item) => item && view.menuId != null && String(item.id) === String(view.menuId)
    );
  if (!hasMenuTarget) view.menuId = null;
  if (view.loading && !view.items) {
    container.appendChild(h("p", { class: "muted empty-state", text: "Loading artifacts…" }));
    return;
  }
  if (view.error && (!view.items || view.items.length === 0)) {
    const retry = h("button", { class: "btn small", type: "button", text: "Try again" });
    retry.addEventListener("click", () => {
      view.loaded = false;
      view.error = "";
      void loadArtifacts();
    });
    container.appendChild(
      h("div", { class: "empty-state" }, h("p", { class: "error", text: view.error }), retry)
    );
    return;
  }
  if (!Array.isArray(view.items) || view.items.length === 0) {
    container.appendChild(
      h("p", {
        class: "muted empty-state",
        text: "No artifacts yet. Ask the assistant to build a chart, dashboard or report."
      })
    );
    return;
  }
  for (const artifact of view.items) {
    if (!artifact) continue;
    const title = artifact.title || "Untitled artifact";
    const kind = artifactKindOf(artifact);
    const projectName = artifact.project_id ? artifactProjectName(artifact.project_id) : "";
    const metaParts = [uiKindLabel(kind), `v${artifact.version != null ? artifact.version : "—"}`];
    if (artifact.project_id) metaParts.push(projectName || "Project");
    if (artifact.updated_at) metaParts.push(`Updated ${uiFormatDateTime(artifact.updated_at)}`);

    const titleBtn = h("button", {
      class: "artifact-row-title-btn",
      type: "button",
      text: title
    });
    titleBtn.addEventListener("click", () => openArtifactPane(artifact));

    const menuOpen =
      view.menuId !== null && view.menuId !== undefined && String(view.menuId) === String(artifact.id);
    const menuBtn = h(
      "button",
      {
        class: "icon-btn artifact-row-menu-btn",
        type: "button",
        "aria-label": `Actions for ${title}`,
        title: "Actions",
        "aria-haspopup": "menu",
        "aria-expanded": menuOpen ? "true" : "false"
      },
      h("span", { class: "artifact-row-menu-glyph", "aria-hidden": "true", text: "⋯" })
    );
    menuBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      const opening = !menuOpen;
      view.menuId = opening ? artifact.id : null;
      renderArtifactsList();
      if (opening) {
        focusArtifactMenu(artifact.id);
      } else {
        const trigger = artifactRowMenuButton(artifact.id);
        if (trigger) trigger.focus();
      }
    });

    const actions = h("div", { class: "artifact-row-actions" }, menuBtn);
    if (menuOpen) {
      const menu = h("div", {
        class: "artifact-row-menu",
        role: "menu",
        "aria-label": `Actions for ${title}`
      });
      const addMenuItem = (label, danger, run) => {
        const itemBtn = h("button", {
          class: `artifact-row-menu-item${danger ? " danger" : ""}`,
          type: "button",
          role: "menuitem",
          text: label
        });
        itemBtn.addEventListener("click", async () => {
          const trigger = closeArtifactMenu(artifact.id, true);
          if (trigger) trigger.focus();
          try {
            await run(trigger);
          } catch (error) {
            // Error is shown in the view.
          }
        });
        menu.appendChild(itemBtn);
      };
      addMenuItem("Refresh", false, () => refreshArtifactById(artifact.id));
      addMenuItem("Export", false, (trigger) =>
        exportArtifactById(artifact.id, { opener: trigger || menuBtn })
      );
      addMenuItem("Delete", true, () => deleteArtifactById(artifact.id));
      menu.addEventListener("keydown", (event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          const trigger = closeArtifactMenu(artifact.id, true);
          if (trigger) trigger.focus();
        } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          const buttons = Array.from(menu.querySelectorAll(".artifact-row-menu-item"));
          if (!buttons.length) return;
          const current = buttons.indexOf(document.activeElement);
          const next =
            event.key === "ArrowDown"
              ? (current + 1) % buttons.length
              : (current - 1 + buttons.length) % buttons.length;
          buttons[next].focus();
        }
      });
      actions.appendChild(menu);
    }

    container.appendChild(
      h(
        "article",
        { class: "artifact-row", dataset: { artifactId: artifact.id } },
        h(
          "div",
          { class: "artifact-row-main" },
          h("h3", { class: "artifact-row-title" }, titleBtn),
          h("p", { class: "muted artifact-row-meta", text: metaParts.join(" · ") })
        ),
        actions
      )
    );
  }
}

async function loadArtifacts() {
  const view = state.artifactsView;
  if (view.loading) return;
  view.loading = true;
  view.error = "";
  renderArtifactsList();
  try {
    const results = await Promise.all([
      invokeCore("artifact_list", { projectId: null }),
      invokeCore("project_list", {}).catch(() => view.projects || [])
    ]);
    view.items = Array.isArray(results[0]) ? results[0] : [];
    view.projects = Array.isArray(results[1]) ? results[1] : view.projects || [];
    view.loaded = true;
  } catch (error) {
    view.error = formatError(error);
    if (!view.items) view.items = [];
    view.loaded = true;
  } finally {
    view.loading = false;
    renderArtifactsList();
    if (composeDashboard && composeDashboard.active && !composeDashboard.busy) {
      renderComposeDashboardDialog();
    }
  }
}

function renderArtifactsView() {
  renderArtifactsStatus();
  if (!state.artifactsView.loaded && !state.artifactsView.loading) {
    void loadArtifacts();
    return;
  }
  renderArtifactsList();
}

/** The page title already says Artifacts; drop the duplicate panel heading. */
function removeDuplicateArtifactsHeading() {
  const heading = document.getElementById("artifacts-heading");
  if (!heading || heading.textContent.trim() !== "Artifacts") return;
  const section = heading.closest("section");
  const head = heading.closest(".section-head");
  heading.remove();
  if (section && section.getAttribute("aria-labelledby") === "artifacts-heading") {
    section.removeAttribute("aria-labelledby");
    section.setAttribute("aria-label", "Artifacts");
  }
  if (head) head.style.justifyContent = "flex-end";
}

/* ---------- Search view ---------- */

function renderSearchState() {
  const search = state.search;
  setText(
    "search-status",
    search.loading
      ? "Searching…"
      : !search.searched && !search.query
        ? "Search projects, chats, artifacts and scheduled tasks."
        : ""
  );
  setText("search-error", search.error || "");
  const container = document.getElementById("search-results");
  if (!container) return;
  container.replaceChildren();
  if (search.loading) return;
  if (search.error && (!search.results || search.results.length === 0)) {
    const btn = h("button", { class: "btn small", type: "button", text: "Try again" });
    btn.addEventListener("click", () => void runSearch());
    container.appendChild(h("div", { class: "empty-state" }, btn));
    return;
  }
  if (!Array.isArray(search.results) || !search.searched) return;
  if (search.results.length === 0) {
    container.appendChild(
      h("p", { class: "muted empty-state", text: `No results for “${search.query}”.` })
    );
    return;
  }
  const groups = [
    ["project", "Projects"],
    ["conversation", "Chats"],
    ["artifact", "Artifacts"],
    ["task", "Scheduled tasks"]
  ];
  for (const [kind, label] of groups) {
    const hits = search.results.filter((hit) => hit && hit.kind === kind);
    if (!hits.length) continue;
    const section = h("section", { class: "search-group", "aria-label": label });
    section.appendChild(h("h3", { text: label }));
    for (const hit of hits) {
      const btn = h(
        "button",
        { class: "search-result", type: "button", dataset: { kind: hit.kind, id: hit.id } },
        h("span", { class: "search-result-title", text: hit.title || "Untitled" }),
        hit.snippet
          ? h("span", { class: "search-result-snippet", text: hit.snippet })
          : null,
        h("span", {
          class: "search-result-meta",
          text: hit.updated_at ? `Updated ${uiFormatDateTime(hit.updated_at)}` : ""
        })
      );
      btn.addEventListener("click", () => void onSearchResultClick(hit));
      section.appendChild(btn);
    }
    container.appendChild(section);
  }
}

function renderSearchView() {
  const input = document.getElementById("search-input");
  if (input && document.activeElement !== input) input.value = state.search.query;
  renderSearchState();
}

let searchDebounceTimer = null;

function onSearchInput() {
  const input = document.getElementById("search-input");
  state.search.query = input ? input.value.trim() : "";
  state.search.seq += 1;
  if (searchDebounceTimer !== null) {
    clearTimeout(searchDebounceTimer);
    searchDebounceTimer = null;
  }
  searchDebounceTimer = setTimeout(() => {
    searchDebounceTimer = null;
    void runSearch();
  }, 250);
}

async function runSearch(event) {
  if (event) event.preventDefault();
  if (searchDebounceTimer !== null) {
    clearTimeout(searchDebounceTimer);
    searchDebounceTimer = null;
  }
  const input = document.getElementById("search-input");
  const query = input ? input.value.trim() : "";
  state.search.query = query;
  const seq = ++state.search.seq;
  state.search.error = "";
  if (!query) {
    state.search.loading = false;
    state.search.results = null;
    state.search.searched = false;
    renderSearchState();
    return;
  }
  state.search.loading = true;
  state.search.searched = true;
  state.search.results = null;
  renderSearchState();
  try {
    const results = await invokeCore("search", { query });
    if (seq !== state.search.seq) return;
    state.search.results = Array.isArray(results) ? results : [];
  } catch (error) {
    if (seq !== state.search.seq) return;
    state.search.error = formatError(error);
    state.search.results = [];
  } finally {
    if (seq === state.search.seq) {
      state.search.loading = false;
      renderSearchState();
    }
  }
}

async function onSearchResultClick(hit) {
  if (!hit) return;
  if (hit.kind === "project") {
    if (window.OpenPeaksProjects) window.OpenPeaksProjects.openProject(hit.id);
    switchTab("projects");
    return;
  }
  if (hit.kind === "conversation") {
    switchTab("chat");
    if (window.OpenPeaksChat) await window.OpenPeaksChat.openConversation(hit.id);
    return;
  }
  if (hit.kind === "task") {
    if (window.OpenPeaksScheduled) window.OpenPeaksScheduled.openTask(hit.id);
    switchTab("scheduled");
    return;
  }
  if (hit.kind === "artifact") {
    try {
      let artifact = null;
      const scoped = await invokeCore("artifact_list", { projectId: hit.project_id || null });
      if (Array.isArray(scoped)) artifact = scoped.find((item) => item && item.id === hit.id) || null;
      if (!artifact) {
        const all = await invokeCore("artifact_list", { projectId: null });
        if (Array.isArray(all)) artifact = all.find((item) => item && item.id === hit.id) || null;
      }
      if (artifact) {
        openArtifactPane(artifact);
      } else {
        state.search.error = "That artifact no longer exists.";
        renderSearchState();
      }
    } catch (error) {
      state.search.error = formatError(error);
      renderSearchState();
    }
  }
}

const TABS = [
  { id: "chat", label: "Chat" },
  { id: "projects", label: "Projects" },
  { id: "scheduled", label: "Scheduled" },
  { id: "artifacts", label: "Artifacts" },
  { id: "search", label: "Search" },
  { id: "builder", label: "Workout Builder" },
  { id: "calendar", label: "Plan & Calendar" },
  { id: "settings", label: "Settings" }
];

const tabScrollPositions = {
  chat: 0,
  projects: 0,
  scheduled: 0,
  artifacts: 0,
  search: 0,
  builder: 0,
  calendar: 0,
  settings: 0
};

function switchTab(tab) {
  const target = TABS.find((entry) => entry.id === tab);
  if (!target) return;
  const changed = state.activeTab !== tab;
  if (changed) tabScrollPositions[state.activeTab] = window.scrollY;
  state.activeTab = tab;
  if (state.artifactPane.artifact && state.artifactPane.docked && tab !== "chat") {
    closeArtifactPane({ restoreFocus: false });
  }
  const pageTitle = document.getElementById("page-title");
  if (pageTitle) pageTitle.textContent = target.label;
  for (const entry of TABS) {
    const button = document.getElementById(`tab-${entry.id}`);
    const panel = document.getElementById(`${entry.id}-tab`);
    const active = entry.id === tab;
    if (button) {
      button.setAttribute("aria-selected", active ? "true" : "false");
      button.tabIndex = active ? 0 : -1;
    }
    if (panel) panel.hidden = !active;
  }
  if (changed) window.scrollTo(0, tabScrollPositions[tab]);
  if (changed && tab === "calendar" && state.telemetry.enabled) {
    invokeCore("record_usage", { event: "calendar_viewed" }).catch(() => {});
  }
  renderCalendar();
  renderDayContext();
  ensureCalendarWeek();
  ensureDayContext();
  // The strip has no width while its tab is hidden, so centre it on arrival.
  if (changed) centerDayStrip();
  if (tab === "chat" && window.OpenPeaksChat) {
    window.OpenPeaksChat.render();
  }
  if (changed) {
    if (tab === "projects" && window.OpenPeaksProjects) window.OpenPeaksProjects.render();
    if (tab === "scheduled" && window.OpenPeaksScheduled) window.OpenPeaksScheduled.render();
    if (tab === "artifacts") renderArtifactsView();
    if (tab === "search") {
      renderSearchView();
      const input = document.getElementById("search-input");
      if (input && !input.value) input.focus();
    }
  }
  if (changed && tab === "settings") {
    maybeAutoRefreshModelsOnSettings();
  }
}

/* ---------- Speech: dictation model and recording ---------- */

function speechErrorMessage(error) {
  if (error && typeof error === "object") {
    const code = typeof error.code === "string" ? error.code : "";
    if (code === "download") {
      return "The dictation model download could not finish. Check your internet connection and try again.";
    }
    if (typeof error.message === "string" && error.message) return ensureSentence(error.message);
    if (code) return ensureSentence(code);
  }
  if (typeof error === "string" && error) return ensureSentence(error);
  return ensureSentence(String(error));
}

function applySpeechStatus(status) {
  if (!status || typeof status !== "object") return;
  const speech = state.speech;
  speech.loaded = true;
  if (status.model_name) speech.modelName = status.model_name;
  speech.downloaded = Boolean(status.downloaded);
  speech.downloading = Boolean(status.downloading);
  speech.downloadedBytes = Number(status.downloaded_bytes) || 0;
  speech.totalBytes = Number(status.total_bytes) || 0;
  if (!speech.busy) {
    speech.recording = Boolean(status.recording);
    speech.transcribing = Boolean(status.transcribing);
  }
}

function formatMiB(bytes) {
  return `${Math.round((Number(bytes) || 0) / 1_000_000)} MB`;
}

function isSpeechCancelError(error) {
  if (!error || typeof error !== "object") return false;
  return /cancelled|canceled/i.test(String(error.message || ""));
}

const SPEECH_DOWNLOAD_HINT = "Download the dictation model in Settings to dictate.";

function clearDictationStatus() {
  const speech = state.speech;
  if (speech.statusTimer) {
    clearTimeout(speech.statusTimer);
    speech.statusTimer = null;
  }
  speech.statusText = "";
  speech.statusError = false;
}

function setDictationStatus(text, isError, sticky) {
  const speech = state.speech;
  if (speech.statusTimer) {
    clearTimeout(speech.statusTimer);
    speech.statusTimer = null;
  }
  speech.statusText = text || "";
  speech.statusError = Boolean(isError && text);
  if (speech.statusText && !speech.statusError && !sticky) {
    const shown = speech.statusText;
    speech.statusTimer = setTimeout(() => {
      speech.statusTimer = null;
      if (state.speech.statusText === shown) {
        state.speech.statusText = "";
        state.speech.statusError = false;
        renderSpeech();
      }
    }, 12000);
  }
  renderSpeech();
}

function clearDictationNotice() {
  const speech = state.speech;
  if (!speech.statusText || speech.transcribing || speech.recording) return;
  clearDictationStatus();
  renderSpeech();
}

function renderSpeech() {
  const speech = state.speech;
  const downloadBtn = document.getElementById("dictation-model-download");
  const cancelDownloadBtn = document.getElementById("dictation-model-cancel-download");
  const progress = document.getElementById("dictation-model-progress");
  const progressLabel = document.getElementById("dictation-model-progress-label");
  const badge = document.getElementById("dictation-model-badge");
  const dictateBtn = document.getElementById("dictation-button");
  const cancelDictationBtn = document.getElementById("dictation-cancel");
  const indicator = document.getElementById("recording-indicator");
  const dictationStatus = document.getElementById("dictation-status");

  const downloadActive = speech.downloading || speech.downloadPending;
  if (downloadBtn) {
    downloadBtn.classList.toggle("hidden", speech.downloaded);
    downloadBtn.disabled = downloadActive || speech.busy;
    setButtonLabel(downloadBtn, downloadActive ? "Downloading…" : "Download dictation model");
  }
  const modelActions = document.getElementById("dictation-model-actions");
  if (modelActions) {
    modelActions.classList.toggle("hidden", speech.downloaded && !downloadActive);
  }
  if (cancelDownloadBtn) {
    cancelDownloadBtn.classList.toggle("hidden", !downloadActive);
    cancelDownloadBtn.disabled = speech.cancelBusy;
  }
  if (progress) {
    progress.classList.toggle("hidden", !downloadActive);
    const total = speech.totalBytes > 0 ? speech.totalBytes : 0;
    const ratio = total > 0 ? Math.min(1, speech.downloadedBytes / total) : 0;
    progress.value = Math.round(ratio * 100);
  }
  if (progressLabel) {
    if (downloadActive) {
      const total = speech.totalBytes > 0 ? speech.totalBytes : 0;
      const percent = total > 0 ? Math.min(100, Math.floor((speech.downloadedBytes / total) * 100)) : 0;
      progressLabel.textContent = total > 0
        ? `${percent}% · ${formatMiB(speech.downloadedBytes)} of ${formatMiB(speech.totalBytes)}`
        : "Starting download…";
    } else {
      progressLabel.textContent = "";
    }
  }
  if (badge) {
    const badgeText = downloadActive
      ? "Downloading…"
      : speech.downloaded
        ? "Ready"
        : "Not downloaded";
    const badgeClass = !downloadActive && speech.downloaded ? "badge badge-ok" : "badge";
    if (badge.textContent !== badgeText) badge.textContent = badgeText;
    if (badge.className !== badgeClass) badge.className = badgeClass;
  }
  const errorText =
    speech.error && !isSpeechCancelError({ message: speech.error }) ? speech.error : "";
  setText("dictation-model-error", errorText);

  if (dictateBtn) {
    const dictateLabel = speech.recording
      ? "Stop dictation"
      : speech.transcribing
        ? "Transcribing"
        : "Dictate workout";
    setIcon(dictateBtn, speech.recording ? "stop" : "microphone");
    dictateBtn.setAttribute("aria-label", dictateLabel);
    dictateBtn.title = dictateLabel;
    dictateBtn.classList.toggle("recording", speech.recording);
    dictateBtn.disabled =
      speech.busy ||
      speech.transcribing ||
      speech.cancelBusy ||
      state.build.running ||
      state.confirmOpen ||
      state.upload.running;
  }
  if (cancelDictationBtn) {
    cancelDictationBtn.classList.toggle("hidden", !speech.recording);
    cancelDictationBtn.disabled = speech.busy;
  }
  if (indicator) {
    indicator.classList.toggle("hidden", !speech.recording);
  }
  if (dictationStatus) {
    if (speech.downloaded && speech.statusText === SPEECH_DOWNLOAD_HINT) {
      clearDictationStatus();
    }
    const text = speech.statusText || "";
    if (dictationStatus.textContent !== text) dictationStatus.textContent = text;
    dictationStatus.className = speech.statusError
      ? "error prompt-status"
      : "muted prompt-status";
  }
}

function ensureSpeechPoll() {
  const speech = state.speech;
  const shouldPoll = speech.downloading || speech.downloadPending || (speech.transcribing && !speech.busy);
  if (shouldPoll) {
    if (!speech.pollTimer) {
      speech.pollTimer = setInterval(pollSpeechStatus, 500);
    }
  } else if (speech.pollTimer) {
    clearInterval(speech.pollTimer);
    speech.pollTimer = null;
  }
}

async function pollSpeechStatus() {
  const speech = state.speech;
  if (speech.pollBusy) return;
  speech.pollBusy = true;
  try {
    const status = await invokeCore("speech_model_status");
    applySpeechStatus(status);
    renderSpeech();
    renderPromptState();
  } catch (error) {
    // Polling is progress-only; a transient failure leaves the last state intact.
  } finally {
    speech.pollBusy = false;
    ensureSpeechPoll();
  }
}

async function loadSpeechModelStatus() {
  try {
    applySpeechStatus(await invokeCore("speech_model_status"));
    state.speech.error = "";
  } catch (error) {
    state.speech.error = isSpeechCancelError(error) ? "" : speechErrorMessage(error);
  }
  renderSpeech();
  ensureSpeechPoll();
  notifyChatStatus();
}

async function onSpeechModelDownload() {
  const speech = state.speech;
  if (speech.busy || speech.downloadPending || speech.downloading) return;
  const downloadBtn = document.getElementById("dictation-model-download");
  const cancelBtn = document.getElementById("dictation-model-cancel-download");
  const fromButton = document.activeElement === downloadBtn;
  speech.downloadPending = true;
  speech.error = "";
  renderSpeech();
  if (fromButton && cancelBtn) cancelBtn.focus();
  ensureSpeechPoll();
  try {
    applySpeechStatus(await invokeCore("speech_model_download"));
  } catch (error) {
    if (!isSpeechCancelError(error)) {
      speech.error = speechErrorMessage(error);
    }
    try {
      applySpeechStatus(await invokeCore("speech_model_status"));
    } catch (ignored) {
      // Keep the download error visible.
    }
  } finally {
    speech.downloadPending = false;
    renderSpeech();
    ensureSpeechPoll();
    const activeEl = document.activeElement;
    const focusLost = !activeEl || activeEl === document.body || activeEl === cancelBtn;
    if (fromButton && focusLost) {
      const target = speech.downloaded
        ? document.getElementById("dictation-model-badge")
        : downloadBtn;
      if (target && !target.classList.contains("hidden")) target.focus();
    }
  }
}

async function onSpeechModelCancelDownload() {
  const speech = state.speech;
  if (speech.cancelBusy || !(speech.downloading || speech.downloadPending)) return;
  const cancelBtn = document.getElementById("dictation-model-cancel-download");
  const fromButton = document.activeElement === cancelBtn;
  speech.cancelBusy = true;
  speech.error = "";
  renderSpeech();
  try {
    applySpeechStatus(await invokeCore("speech_model_cancel_download"));
  } catch (error) {
    if (!isSpeechCancelError(error)) speech.error = speechErrorMessage(error);
  } finally {
    speech.cancelBusy = false;
    renderSpeech();
    ensureSpeechPoll();
    const activeEl = document.activeElement;
    const focusLost = !activeEl || activeEl === document.body || activeEl === cancelBtn;
    if (fromButton && focusLost) {
      const target = speech.downloaded
        ? document.getElementById("dictation-model-badge")
        : document.getElementById("dictation-model-download");
      if (target && !target.classList.contains("hidden")) target.focus();
    }
  }
}

function appendDictatedText(text) {
  const promptInput = document.getElementById("prompt-input");
  const current = promptInput.value;
  let next;
  if (current.trim() === "") {
    next = text;
  } else if (/\s$/.test(current)) {
    next = current + text;
  } else {
    next = `${current} ${text}`;
  }
  promptInput.value = next;
  state.prompt = next;
  clearUploadNotice();
  if (state.build.error) state.build.error = null;
  promptInput.focus();
  promptInput.setSelectionRange(next.length, next.length);
  renderPromptState();
}

async function onDictationButtonClick() {
  if (state.confirmOpen || state.upload.running || state.build.running) return;
  const speech = state.speech;
  if (speech.busy) return;
  if (speech.recording) {
    await stopDictation();
    return;
  }
  if (speech.transcribing) return;
  if (!speech.loaded) {
    try {
      applySpeechStatus(await invokeCore("speech_model_status"));
    } catch (error) {
      setDictationStatus(speechErrorMessage(error), true);
      return;
    }
  }
  if (!speech.downloaded) {
    if (speech.downloading || speech.downloadPending) {
      setDictationStatus(
        "The dictation model is still downloading. Wait for it to finish, then dictate.",
        false
      );
    } else {
      setDictationStatus(SPEECH_DOWNLOAD_HINT, false);
    }
    return;
  }
  speech.busy = true;
  clearDictationStatus();
  renderSpeech();
  try {
    applySpeechStatus(await invokeCore("dictation_start"));
    speech.recording = true;
  } catch (error) {
    speech.recording = false;
    setDictationStatus(speechErrorMessage(error), true);
  } finally {
    speech.busy = false;
    renderSpeech();
    renderPromptState();
    ensureSpeechPoll();
  }
}

async function stopDictation() {
  const speech = state.speech;
  if (speech.busy) return;
  speech.busy = true;
  speech.recording = false;
  speech.transcribing = true;
  setDictationStatus("Transcribing…", false, true);
  renderPromptState();
  ensureSpeechPoll();
  try {
    const result = await invokeCore("dictation_stop");
    const text = result && typeof result.text === "string" ? result.text.trim() : "";
    if (text) {
      clearDictationStatus();
      appendDictatedText(text);
    } else {
      setDictationStatus("No speech detected. Try again.", false);
    }
  } catch (error) {
    setDictationStatus(speechErrorMessage(error), true);
  } finally {
    speech.transcribing = false;
    speech.recording = false;
    speech.busy = false;
    try {
      applySpeechStatus(await invokeCore("speech_model_status"));
    } catch (ignored) {
      // Keep the dictation result or error already shown.
    }
    renderSpeech();
    renderPromptState();
    ensureSpeechPoll();
  }
}

async function onDictationCancel() {
  const speech = state.speech;
  if (speech.busy || !speech.recording) return;
  speech.busy = true;
  renderSpeech();
  try {
    applySpeechStatus(await invokeCore("dictation_cancel"));
    speech.recording = false;
    speech.transcribing = false;
    clearDictationStatus();
  } catch (error) {
    setDictationStatus(speechErrorMessage(error), true);
  } finally {
    speech.busy = false;
    renderSpeech();
    renderPromptState();
    ensureSpeechPoll();
  }
}

/* ---------- Telemetry settings ---------- */

function applyTelemetryStatus(status) {
  if (!status || typeof status !== "object") return;
  state.telemetry.available = Boolean(status.available);
  state.telemetry.enabled = Boolean(status.enabled);
}

function renderTelemetry() {
  const telemetry = state.telemetry;
  const section = document.getElementById("usage-section");
  const checkbox = document.getElementById("usage-sharing");
  if (section) section.classList.toggle("hidden", !telemetry.available);
  if (checkbox) {
    checkbox.checked = telemetry.enabled;
    checkbox.disabled = telemetry.saving;
  }
  setText("usage-error", telemetry.error);
}

async function loadTelemetryStatus() {
  try {
    applyTelemetryStatus(await invokeCore("telemetry_status", {}));
  } catch (error) {
    // Status is optional; an unavailable or failed check keeps the setting hidden.
  }
  renderTelemetry();
}

async function onUsageSharingChange() {
  const telemetry = state.telemetry;
  const checkbox = document.getElementById("usage-sharing");
  if (!checkbox || telemetry.saving) return;
  const enabled = checkbox.checked;
  telemetry.saving = true;
  telemetry.error = "";
  renderTelemetry();
  try {
    applyTelemetryStatus(await invokeCore("set_telemetry_enabled", { enabled }));
  } catch (error) {
    telemetry.error = "Your setting could not be saved. Try again.";
    try {
      applyTelemetryStatus(await invokeCore("telemetry_status", {}));
    } catch (ignored) {
      // Keep the last known state.
    }
  } finally {
    telemetry.saving = false;
    renderTelemetry();
    const activeEl = document.activeElement;
    if (checkbox && (!activeEl || activeEl === document.body)) checkbox.focus();
  }
}

/* ---------- Updates ---------- */

function updateInstalling() {
  return state.update.installing || state.update.state === "installing";
}

function applyUpdateStatus(status) {
  if (!status || typeof status !== "object") return;
  const update = state.update;
  update.loaded = true;
  if (typeof status.state === "string") update.state = status.state;
  update.currentVersion = typeof status.currentVersion === "string" ? status.currentVersion : "";
  update.version = typeof status.version === "string" && status.version ? status.version : null;
  update.progress =
    typeof status.progress === "number" && Number.isFinite(status.progress)
      ? status.progress
      : null;
  update.error = typeof status.error === "string" && status.error ? status.error : null;
  update.automatic = Boolean(status.automatic);
  if (
    update.state === "checking" ||
    update.state === "downloading" ||
    update.state === "ready" ||
    update.state === "installing"
  ) {
    update.manualUpToDate = false;
    update.localError = "";
  }
  if (update.state === "installing") update.installing = true;
}

function applyUpdateRailTitle() {
  const rail = document.getElementById("update-restart");
  if (!rail) return;
  if (!state.sidebarCollapsed) {
    rail.removeAttribute("title");
    return;
  }
  const installing = updateInstalling();
  const base = installing ? "Updating…" : "Restart to update";
  rail.title = !installing && state.update.version ? `${base} to version ${state.update.version}` : base;
}

function renderUpdate() {
  const update = state.update;
  const visible = update.loaded && update.state !== "disabled";
  const installing = updateInstalling();
  const ready = update.state === "ready" || installing;
  const section = document.getElementById("updates-section");
  if (section) section.classList.toggle("hidden", !visible);

  const label = installing ? "Updating…" : "Restart to update";
  const rail = document.getElementById("update-restart");
  if (rail) {
    rail.classList.toggle("hidden", !visible || !ready);
    const railLabel = rail.querySelector(".update-restart-label");
    if (railLabel && railLabel.textContent !== label) railLabel.textContent = label;
    rail.setAttribute("aria-label", label);
    if (installing) rail.setAttribute("aria-disabled", "true");
    else rail.removeAttribute("aria-disabled");
    applyUpdateRailTitle();
  }

  setText("update-version", update.currentVersion ? `Version ${update.currentVersion}` : "");

  const checkBtn = document.getElementById("update-check");
  if (checkBtn) {
    if (update.checking || installing || update.state === "checking") {
      checkBtn.setAttribute("aria-disabled", "true");
    } else {
      checkBtn.removeAttribute("aria-disabled");
    }
  }
  const settingsRestart = document.getElementById("update-settings-restart");
  if (settingsRestart) {
    settingsRestart.classList.toggle("hidden", !visible || !ready);
    if (settingsRestart.textContent !== label) settingsRestart.textContent = label;
    if (installing) settingsRestart.setAttribute("aria-disabled", "true");
    else settingsRestart.removeAttribute("aria-disabled");
  }

  const errorText = update.localError || update.error || "";
  let statusText = "";
  let progressText = "";
  if (!visible) {
    statusText = "";
  } else if (installing) {
    statusText = "Updating…";
  } else if (update.state === "checking") {
    statusText = "Checking for updates…";
  } else if (update.state === "downloading") {
    statusText = "Downloading update…";
    if (update.version && update.progress != null) {
      progressText = `Version ${update.version} · ${update.progress}%`;
    } else if (update.version) {
      progressText = `Version ${update.version}`;
    } else if (update.progress != null) {
      progressText = `${update.progress}%`;
    }
  } else if (update.state === "ready") {
    statusText = update.version
      ? `Version ${update.version} is ready to install.`
      : "An update is ready to install.";
  } else if (update.state === "idle" && update.manualUpToDate && !errorText) {
    statusText = "OpenPeaks Coach is up to date.";
  }
  setText("update-status-text", statusText);
  setText("update-progress-text", progressText);
  const progressEl = document.getElementById("update-progress");
  if (progressEl) {
    const showProgress = visible && update.state === "downloading" && update.progress != null;
    progressEl.classList.toggle("hidden", !showProgress);
    if (update.progress != null) progressEl.value = update.progress;
  }
  setText("update-error", errorText);
  renderUpdateNotice(visible && (ready || update.state === "downloading"), label, errorText);
  setText("update-rail-hint", update.hint);
  setText("update-settings-hint", update.hint);
  const railHint = document.getElementById("update-rail-hint");
  if (railHint) railHint.classList.toggle("hidden", !update.hint);
  const settingsHint = document.getElementById("update-settings-hint");
  if (settingsHint) settingsHint.classList.toggle("hidden", !update.hint);

  const checkbox = document.getElementById("update-automatic");
  if (checkbox) {
    checkbox.checked = update.automatic;
    checkbox.disabled = update.saving || !visible;
  }
}

/** The banner can be dismissed per version; the Settings dot stays until the update is installed. */
function renderUpdateNotice(available, restartLabel, errorText) {
  const update = state.update;
  const installing = updateInstalling();
  const downloading = update.state === "downloading" && !installing;
  document.getElementById("settings-update-dot").classList.toggle("hidden", !available);
  document
    .getElementById("update-banner")
    .classList.toggle(
      "hidden",
      !available || (update.version !== null && update.dismissedVersion === update.version)
    );
  if (!available) return;

  let detail = "Restart to install it.";
  if (installing) detail = "";
  else if (downloading) detail = "Downloading…";
  else if (update.hint || errorText) detail = update.hint || errorText;
  setText("update-banner-title", `OpenPeaks Coach ${update.version} is available.`);
  setText("update-banner-detail", detail);
  setText("update-banner-action", downloading ? "View in Settings" : restartLabel);
  const action = document.getElementById("update-banner-action");
  if (installing) action.setAttribute("aria-disabled", "true");
  else action.removeAttribute("aria-disabled");
}

function onUpdateBannerAction(event) {
  if (state.update.state === "downloading") showUpdatesSection();
  else onRestartToUpdate(event.currentTarget);
}

function onUpdateBannerDismiss() {
  state.update.dismissedVersion = state.update.version;
  renderUpdate();
  document.getElementById(`tab-${state.activeTab}`).focus();
}

function updateErrorDetail(error, fallback) {
  if (error && typeof error === "object") {
    if (typeof error.detail === "string" && error.detail) return error.detail;
    if (typeof error.message === "string" && error.message) return error.message;
  }
  if (typeof error === "string" && error) return error;
  return fallback;
}

async function loadUpdateStatus() {
  try {
    applyUpdateStatus(await invokeCore("update_status", {}));
  } catch (error) {
    // A missing bridge or failed status read keeps the panel hidden.
  }
  renderUpdate();
}

function subscribeUpdates() {
  const tauri = window.__TAURI__;
  const listen = tauri && tauri.event && tauri.event.listen;
  if (typeof listen !== "function") return Promise.resolve();
  const listenSafe = (name, handler) => {
    try {
      const pending = listen(name, handler);
      return pending && typeof pending.then === "function"
        ? pending.catch(() => {})
        : Promise.resolve();
    } catch (error) {
      return Promise.resolve();
    }
  };
  return Promise.all([
    listenSafe("update-status", (event) => {
      applyUpdateStatus(event && event.payload);
      renderUpdate();
    }),
    listenSafe("update-check-requested", () => onUpdateCheckRequested())
  ]);
}

async function startUpdates() {
  await subscribeUpdates();
  await loadUpdateStatus();
}

function showUpdatesSection() {
  switchTab("settings");
  const heading = document.getElementById("updates-heading");
  if (heading) heading.focus({ preventScroll: true });
  const section = document.getElementById("updates-section");
  if (section) section.scrollIntoView({ block: "nearest" });
}

function onUpdateCheckRequested() {
  if (state.dayDialog) closeDayDialog(true);
  showUpdatesSection();
  void onUpdateCheckClick();
}

async function onUpdateCheckClick() {
  const update = state.update;
  if (
    update.checking ||
    update.installing ||
    update.state === "checking" ||
    update.state === "installing"
  ) {
    return;
  }
  update.checking = true;
  update.manualUpToDate = false;
  update.localError = "";
  update.error = null;
  renderUpdate();
  try {
    applyUpdateStatus(await invokeCore("check_for_updates", {}));
    if (state.update.state === "idle" && !state.update.version && !state.update.error) {
      state.update.manualUpToDate = true;
    }
  } catch (error) {
    state.update.localError = updateErrorDetail(
      error,
      "Couldn't check for updates. Check your connection and try again."
    );
    state.update.manualUpToDate = false;
    state.update.error = null;
  } finally {
    update.checking = false;
    renderUpdate();
  }
}

async function onAutomaticUpdatesChange() {
  const update = state.update;
  const checkbox = document.getElementById("update-automatic");
  if (!checkbox || update.saving) return;
  const enabled = checkbox.checked;
  update.saving = true;
  update.localError = "";
  renderUpdate();
  try {
    applyUpdateStatus(await invokeCore("set_automatic_updates", { enabled }));
  } catch (error) {
    const detail = updateErrorDetail(error, "Your setting could not be saved. Try again.");
    try {
      applyUpdateStatus(await invokeCore("update_status", {}));
    } catch (ignored) {
      // Keep the last known state.
    }
    update.localError = detail;
  } finally {
    update.saving = false;
    renderUpdate();
  }
}

function updateRestartBlockedReason() {
  if (state.upload.running) return "Wait for the upload to finish before restarting.";
  if (state.build.running) return "Wait for the draft to finish building before restarting.";
  if (state.speech.recording || state.speech.transcribing || state.speech.busy) {
    return "Finish dictation before restarting.";
  }
  if (state.speech.downloading || state.speech.downloadPending) {
    return "Wait for the dictation model download to finish before restarting.";
  }
  if (state.models.pending) return "Finish signing in before restarting.";
  if (state.tp.busy) return "Finish signing in to TrainingPeaks before restarting.";
  return "";
}

function clearUpdateHint() {
  const update = state.update;
  if (update.hintTimer) {
    window.clearInterval(update.hintTimer);
    update.hintTimer = null;
  }
  if (update.hint) update.hint = "";
}

function showUpdateHint(reason) {
  const update = state.update;
  update.hint = reason;
  renderUpdate();
  if (update.hintTimer) return;
  update.hintTimer = window.setInterval(() => {
    if (updateRestartBlockedReason()) return;
    update.hint = "";
    window.clearInterval(update.hintTimer);
    update.hintTimer = null;
    renderUpdate();
  }, 250);
}

function hasUnsavedDraft() {
  return Boolean(state.draft && !state.upload.receipt);
}

function openRestartDialog(opener) {
  const dialog = document.getElementById("restart-dialog");
  if (dialog.open) return;
  state.update.confirm = { opener: opener || null };
  const actions = h("div", { class: "row compact day-dialog-actions" });
  const confirmBtn = h("button", {
    id: "restart-dialog-confirm",
    class: "btn primary",
    type: "button",
    text: "Restart"
  });
  confirmBtn.addEventListener("click", onRestartDialogConfirm);
  const cancelBtn = h("button", {
    id: "restart-dialog-cancel",
    class: "btn",
    type: "button",
    text: "Cancel"
  });
  cancelBtn.addEventListener("click", () => closeRestartDialog(true));
  actions.appendChild(confirmBtn);
  actions.appendChild(cancelBtn);
  const body = h(
    "div",
    { class: "day-dialog-body" },
    h("h2", { id: "restart-dialog-title", text: "Restart and discard your draft?" }),
    actions
  );
  dialog.replaceChildren(body);
  dialog.show();
  document.getElementById("app").inert = true;
  cancelBtn.focus();
}

function closeRestartDialog(restoreFocus) {
  const dialog = document.getElementById("restart-dialog");
  const view = state.update.confirm;
  if (!dialog.open) return;
  state.update.confirm = null;
  dialog.close();
  document.getElementById("app").inert = false;
  if (!restoreFocus || !view || !view.opener) return;
  if (document.contains(view.opener) && !view.opener.hidden) view.opener.focus();
}

function onRestartDialogConfirm() {
  closeRestartDialog(false);
  void installUpdate();
}

function onRestartToUpdate(opener) {
  const update = state.update;
  if (updateInstalling()) return;
  const reason = updateRestartBlockedReason();
  if (reason) {
    showUpdateHint(reason);
    return;
  }
  clearUpdateHint();
  renderUpdate();
  if (hasUnsavedDraft() || state.prompt.trim().length > 0) {
    openRestartDialog(opener);
    return;
  }
  void installUpdate();
}

async function installUpdate() {
  const update = state.update;
  if (updateInstalling()) return;
  const reason = updateRestartBlockedReason();
  if (reason) {
    showUpdateHint(reason);
    return;
  }
  update.installing = true;
  update.localError = "";
  update.error = null;
  update.hint = "";
  renderUpdate();
  try {
    await invokeCore("install_update", {});
  } catch (error) {
    const detail = updateErrorDetail(error, "Couldn't install the update. Try again.");
    update.installing = false;
    try {
      applyUpdateStatus(await invokeCore("update_status", {}));
    } catch (ignored) {
      // Keep the staged state visible.
    }
    update.localError = detail;
    update.error = null;
    renderUpdate();
  }
}

/* ---------- Wiring ---------- */

/** The dialogs' Escape and Tab; otherwise ⌘1–8 for tabs, ⌘N/⌘K and ⌘[ ⌘] for weeks. */
function onShortcutKeydown(event) {
  if (composeDashboard && composeDashboard.active) {
    if (event.key === "Escape") {
      event.preventDefault();
      if (!composeDashboard.busy) closeComposeDashboardDialog();
    } else if (event.key === "Tab") {
      trapComposeDashboardTab(event, composeDashboard.dialog);
    }
    return;
  }
  if (exportFormatChooserActive()) {
    if (event.key === "Escape") {
      event.preventDefault();
      finishExportFormatChoice(null);
    } else if (event.key === "Tab") {
      trapTab(event, exportFormatDialog.dialog);
    }
    return;
  }
  if (state.update.confirm) {
    const dialog = document.getElementById("restart-dialog");
    if (event.key === "Escape") {
      event.preventDefault();
      closeRestartDialog(true);
    } else if (event.key === "Tab") {
      trapTab(event, dialog);
    }
    return;
  }
  if (state.dayDialog) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeDayDialog(true);
    } else if (event.key === "Tab") {
      trapTab(event, document.getElementById("day-dialog"));
    }
    return;
  }
  const confirmDialog = document.getElementById("confirm-dialog");
  if (confirmDialog && confirmDialog.open) return;
  if (event.key === "Escape" && state.artifactPane.artifact) {
    const pane = document.getElementById("artifact-pane");
    const chatTab = document.getElementById("chat-tab");
    const focusInScope =
      Boolean(pane && pane.contains(document.activeElement)) ||
      Boolean(chatTab && chatTab.contains(document.activeElement));
    if (!state.artifactPane.docked || focusInScope) {
      event.preventDefault();
      closeArtifactPane();
      return;
    }
  }
  if (!event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
  const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
  const shortcutTabs = {
    "1": "chat",
    "2": "projects",
    "3": "scheduled",
    "4": "artifacts",
    "5": "search",
    "6": "builder",
    "7": "calendar",
    "8": "settings"
  };
  const shortcutTab = shortcutTabs[key];
  if (shortcutTab) {
    event.preventDefault();
    switchTab(shortcutTab);
    const button = document.getElementById(`tab-${shortcutTab}`);
    if (button) button.focus();
    return;
  }
  if (key === "n") {
    event.preventDefault();
    switchTab("chat");
    const newChatBtn = document.getElementById("new-chat");
    if (newChatBtn) {
      newChatBtn.click();
    } else if (window.OpenPeaksChat && typeof window.OpenPeaksChat.newChat === "function") {
      window.OpenPeaksChat.newChat();
    }
    return;
  }
  if (key === "k") {
    event.preventDefault();
    switchTab("search");
    const searchInput = document.getElementById("search-input");
    if (searchInput) searchInput.focus();
    return;
  }
  if (state.activeTab !== "calendar") return;
  // `code` covers layouts where brackets need another modifier.
  const previous = event.key === "[" || event.code === "BracketLeft";
  if (!previous && event.key !== "]" && event.code !== "BracketRight") return;
  event.preventDefault();
  if (document.getElementById("calendar-prev").disabled) return;
  if (previous) onCalendarPreviousWeek();
  else onCalendarNextWeek();
}

function bindStaticControls() {
  hydrateStaticIcons();
  document.addEventListener("keydown", onShortcutKeydown);
  document.getElementById("day-backdrop").addEventListener("click", () => closeDayDialog(true));
  document
    .getElementById("restart-backdrop")
    .addEventListener("click", () => closeRestartDialog(true));
  document
    .getElementById("update-restart")
    .addEventListener("click", (event) => onRestartToUpdate(event.currentTarget));
  document
    .getElementById("update-settings-restart")
    .addEventListener("click", (event) => onRestartToUpdate(event.currentTarget));
  document.getElementById("update-banner-action").addEventListener("click", onUpdateBannerAction);
  document.getElementById("update-banner-dismiss").addEventListener("click", onUpdateBannerDismiss);
  document.getElementById("update-check").addEventListener("click", () => {
    void onUpdateCheckClick();
  });
  document
    .getElementById("update-automatic")
    .addEventListener("change", () => {
      void onAutomaticUpdatesChange();
    });
  document.getElementById("sidebar-toggle").addEventListener("click", switchSidebar);
  document.getElementById("artifacts-refresh").addEventListener("click", () => {
    state.artifactsView.status = "";
    state.artifactsView.savedPath = "";
    state.artifactsView.error = "";
    void loadArtifacts();
  });
  const newDashboardButton = document.getElementById("artifacts-new-dashboard");
  if (newDashboardButton) {
    newDashboardButton.addEventListener("click", () => {
      openComposeDashboardDialog(newDashboardButton);
    });
  }
  document.addEventListener("click", (event) => {
    if (state.artifactsView.menuId == null) return;
    const target = event.target;
    if (target && typeof target.closest === "function" && target.closest(".artifact-row-actions")) {
      return;
    }
    state.artifactsView.menuId = null;
    renderArtifactsList();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || state.artifactsView.menuId == null) return;
    event.preventDefault();
    const id = state.artifactsView.menuId;
    const trigger = closeArtifactMenu(id, true);
    if (trigger) trigger.focus();
  });
  const composeDialog = document.getElementById("artifact-compose-dialog");
  if (composeDialog) {
    composeDialog.addEventListener("cancel", (event) => {
      event.preventDefault();
      closeComposeDashboardDialog();
    });
  }
  const composeBackdrop = document.getElementById("artifact-compose-backdrop");
  if (composeBackdrop) {
    composeBackdrop.addEventListener("click", () => closeComposeDashboardDialog());
  }
  const paneAthleteSelect = document.getElementById("artifact-pane-athlete-select");
  if (paneAthleteSelect) {
    paneAthleteSelect.addEventListener("change", () => {
      void onArtifactPaneAthleteChange();
    });
  }
  document.getElementById("search-form").addEventListener("submit", runSearch);
  const searchInput = document.getElementById("search-input");
  if (searchInput) {
    searchInput.addEventListener("input", onSearchInput);
    searchInput.setAttribute("aria-keyshortcuts", "Meta+K");
  }
  const newChatButton = document.getElementById("new-chat");
  if (newChatButton) newChatButton.setAttribute("aria-keyshortcuts", "Meta+N");
  document.getElementById("artifact-pane-close").addEventListener("click", closeArtifactPane);
  document.getElementById("artifact-pane-backdrop").addEventListener("click", closeArtifactPane);
  const artifactBack = document.getElementById("artifact-pane-back");
  if (artifactBack) artifactBack.addEventListener("click", () => closeArtifactPane());
  bindPaneDivider();
  for (const [index, entry] of TABS.entries()) {
    const button = document.getElementById(`tab-${entry.id}`);
    if (button) button.setAttribute("aria-keyshortcuts", `Meta+${index + 1}`);
    button.addEventListener("click", () => switchTab(entry.id));
    button.addEventListener("keydown", (event) => {
      const currentIndex = TABS.findIndex((item) => item.id === state.activeTab);
      let nextIndex;
      if (event.key === "ArrowDown") {
        nextIndex = (currentIndex + 1) % TABS.length;
      } else if (event.key === "ArrowUp") {
        nextIndex = (currentIndex - 1 + TABS.length) % TABS.length;
      } else if (event.key === "Home") {
        nextIndex = 0;
      } else if (event.key === "End") {
        nextIndex = TABS.length - 1;
      } else {
        return;
      }
      event.preventDefault();
      const next = TABS[nextIndex].id;
      switchTab(next);
      const nextTab = document.getElementById(`tab-${next}`);
      if (nextTab) nextTab.focus();
    });
  }
  document.getElementById("tp-sign-in").addEventListener("click", onTpSignIn);
  document.getElementById("tp-sign-out").addEventListener("click", onTpSignOut);
  document.getElementById("tp-retry").addEventListener("click", onTpRetry);
  for (const provider of PROVIDERS) {
    const info = PROVIDER_INFO[provider];
    document
      .getElementById(`model-${info.rowId}-sign-in`)
      .addEventListener("click", () => onModelSignIn(provider));
  }
  document
    .getElementById("model-cancel-sign-in")
    .addEventListener("click", onCancelModelSignIn);
  document.getElementById("model-retry").addEventListener("click", onModelRetry);
  document
    .getElementById("athlete-select")
    .addEventListener("change", onAthleteSelectChange);
  document
    .getElementById("calendar-athlete")
    .addEventListener("change", onCalendarAthleteSelectChange);
  document.getElementById("calendar-prev").addEventListener("click", onCalendarPreviousWeek);
  document.getElementById("calendar-this").addEventListener("click", onCalendarThisWeek);
  document.getElementById("calendar-next").addEventListener("click", onCalendarNextWeek);
  document.getElementById("calendar-refresh").addEventListener("click", onCalendarRefresh);
  document.getElementById("calendar-retry").addEventListener("click", onCalendarRetry);
  document.getElementById("calendar-settings").addEventListener("click", () => {
    switchTab("settings");
    document.getElementById("tab-settings").focus();
  });
  window.addEventListener("resize", centerDayStrip);
  document.getElementById("athlete-date").addEventListener("change", onDateChange);
  document
    .getElementById("athlete-start-time")
    .addEventListener("change", onStartTimeChange);
  document.getElementById("athlete-retry").addEventListener("click", onAthleteRetry);
  const promptInput = document.getElementById("prompt-input");
  promptInput.addEventListener("input", () => {
    state.prompt = promptInput.value;
    clearUploadNotice();
    if (state.build.error) state.build.error = null;
    clearDictationNotice();
    renderPromptState();
  });
  promptInput.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || !(event.metaKey || event.ctrlKey)) return;
    event.preventDefault();
    onBuildDraft();
  });
  document.getElementById("build-provider").addEventListener("change", (event) => {
    const value = event.target.value;
    const match = enabledModels().find(
      (model) => modelKey(model.provider, model.id) === value
    );
    if (!match) return;
    state.models.selected = { provider: match.provider, id: match.id };
    if (state.build.error) state.build.error = null;
    renderPromptState();
  });
  document.getElementById("build-settings").addEventListener("click", () => {
    switchTab("settings");
    const tab = document.getElementById("tab-settings");
    if (tab) tab.focus();
  });
  document.getElementById("dictation-button").addEventListener("click", onDictationButtonClick);
  document.getElementById("dictation-cancel").addEventListener("click", onDictationCancel);
  document.getElementById("dictation-model-download").addEventListener("click", onSpeechModelDownload);
  document
    .getElementById("dictation-model-cancel-download")
    .addEventListener("click", onSpeechModelCancelDownload);
  document.getElementById("usage-sharing").addEventListener("change", onUsageSharingChange);
  document.getElementById("build-draft").addEventListener("click", onBuildDraft);
  document.getElementById("draft-discard").addEventListener("click", onDiscardDraft);
  document.getElementById("upload-button").addEventListener("click", onUploadClick);
}

async function init() {
  bindStaticControls();
  initPaneWidth();
  removeDuplicateArtifactsHeading();
  watchTimelineWidth();
  watchPromptWidth();
  state.sidebarCollapsed = readSidebarPreference();
  applySidebar();
  if (window.OpenPeaksChat) window.OpenPeaksChat.init();
  if (window.OpenPeaksProjects) window.OpenPeaksProjects.init();
  if (window.OpenPeaksScheduled) window.OpenPeaksScheduled.init();
  switchTab(state.activeTab);
  renderTp();
  renderModel();
  renderAthlete();
  renderPromptState();
  renderEditor();
  renderAnalysis();
  renderUpload();
  renderSpeech();
  renderTelemetry();
  renderUpdate();
  updateUploadState();
  void loadTelemetryStatus();
  void startUpdates();
  await Promise.all([loadTpStatus(), refreshModelStatus(), loadSpeechModelStatus()]);
  notifyChatStatus();
  if (window.OpenPeaksProjects && typeof window.OpenPeaksProjects.onStatusChanged === "function") {
    window.OpenPeaksProjects.onStatusChanged();
  }
  if (window.OpenPeaksScheduled && typeof window.OpenPeaksScheduled.onStatusChanged === "function") {
    window.OpenPeaksScheduled.onStatusChanged();
  }
}

window.OpenPeaksApp = {
  uploadWatermarkNotice: UPLOAD_WATERMARK_NOTICE,
  openArtifactPane,
  closeArtifactPane,
  openCalendarDay,
  openBuilderWithDraft,
  revealPath
};

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", () => {
    init();
  });
} else {
  init();
}
