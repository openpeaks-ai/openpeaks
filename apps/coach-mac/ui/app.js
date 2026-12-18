"use strict";

const PROVIDERS = ["anthropic", "openai-codex"];
const PROVIDER_INFO = {
  anthropic: { label: "Claude Opus 5.5", signInLabel: "Claude", rowId: "anthropic" },
  "openai-codex": { label: "GPT-6.2 Sol", signInLabel: "ChatGPT", rowId: "codex" }
};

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

const state = {
  activeTab: "builder",
  sidebarCollapsed: false,
  tp: { loaded: false, signedIn: false, athletes: [], busy: false },
  tpError: null,
  models: {
    statuses: [],
    pending: null,
    cancelling: false,
    selected: "anthropic",
    error: null
  },
  athlete: {
    id: null,
    date: "",
    startTime: "",
    timeZone: "",
    zones: [],
    ftpWatts: null,
    pickedDates: {},
    loadingContext: false
  },
  athleteError: null,
  prompt: "",
  build: { running: false, error: null },
  draft: null,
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
    modelName: "Whisper Small (multilingual)",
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
  if (node) node.textContent = text == null ? "" : String(text);
}

const ICON_PATHS = {
  workout: ["M3 12h4l3-7 4 14 3-7h4"],
  settings: ["M4 7h9M17 7h3M4 17h3M11 17h9M13 4v6M7 14v6"],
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
  check: ["M5 12l5 5 9-10"]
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
  if (provider === "anthropic") return PROVIDER_INFO.anthropic.label;
  if (provider === "openai-codex" || provider === "openai_codex") {
    return PROVIDER_INFO["openai-codex"].label;
  }
  return provider ? humanize(provider) : "provider";
}

function formatIssue(issue) {
  if (!issue || typeof issue !== "object") return String(issue);
  const path = issue.path ? `${issue.path}: ` : "";
  return `${path}${issue.message || "invalid"}`;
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
      .map((key) => `${humanize(key)}=${formatPrimitive(value[key])}`)
      .join(", ");
  }
  return String(value);
}

function describeReason(reason) {
  if (reason === null || reason === undefined) return "unknown reason";
  if (typeof reason === "string") return humanize(reason);
  if (typeof reason === "object") {
    const label = humanize(reason.type || reason.kind || "failure");
    if (reason.detail !== undefined && reason.detail !== null) {
      const detail = formatPrimitive(reason.detail);
      return detail ? `${label}: ${detail}` : label;
    }
    return label;
  }
  return String(reason);
}

function formatError(error) {
  if (error === null || error === undefined) return "Unknown error.";
  if (typeof error === "string") return error;
  if (typeof error !== "object") return String(error);
  const kind = error.kind || "";
  const detail = error.detail;
  switch (kind) {
    case "validation": {
      const issues = Array.isArray(detail) ? detail : [];
      if (!issues.length) return "Draft validation failed.";
      return `Draft validation failed: ${issues.map(formatIssue).join("; ")}`;
    }
    case "config":
      return `Invalid configuration: ${formatPrimitive(detail)}`;
    case "credential_expired":
      return "TrainingPeaks sign-in expired. Please sign in again.";
    case "training_peaks_signed_out":
      return "Not signed in to TrainingPeaks.";
    case "login_refused": {
      if (detail && typeof detail === "object") {
        return `TrainingPeaks login refused ${detail.scheme || "?"}://${detail.host || "?"}: ${detail.reason || "refused"}`;
      }
      return "TrainingPeaks login was refused.";
    }
    case "login_cancelled":
      return "TrainingPeaks sign-in cancelled.";
    case "rate_limited": {
      const retry = detail && detail.retry_after_seconds;
      if (retry !== undefined && retry !== null) {
        return `TrainingPeaks rate limited the request; retry after ${retry} seconds.`;
      }
      return "TrainingPeaks rate limited the request.";
    }
    case "request": {
      if (detail && typeof detail === "object") {
        return `${detail.endpoint || "request"} returned HTTP ${detail.status}`;
      }
      return `Request failed: ${formatPrimitive(detail)}`;
    }
    case "schema": {
      if (detail && typeof detail === "object") {
        return `Unexpected response from ${detail.endpoint || "endpoint"}: ${detail.reason || "schema mismatch"}`;
      }
      return `Unexpected response: ${formatPrimitive(detail)}`;
    }
    case "transport": {
      if (detail && typeof detail === "object") {
        return `Network failure calling ${detail.endpoint || "endpoint"}: ${detail.reason || "transport error"}`;
      }
      return `Network failure: ${formatPrimitive(detail)}`;
    }
    case "origin_refused": {
      const origin = detail && typeof detail === "object" ? detail.origin : detail;
      return `Refused request to an unconfigured origin ${origin || ""}`.trim();
    }
    case "readback_mismatch": {
      if (detail && typeof detail === "object") {
        const diffs = Array.isArray(detail.differences) ? detail.differences : [];
        const suffix = diffs.length ? ` (${diffs.join("; ")})` : "";
        return `Workout ${detail.workout_id} was created but its readback differs from the draft${suffix}`;
      }
      return "Workout was created but its readback differs from the draft.";
    }
    case "created_unverified": {
      if (detail && typeof detail === "object") {
        const id = detail.workout_id == null ? "with an unknown ID" : `${detail.workout_id}`;
        return `Workout ${id} was created but could not be verified (${detail.reason || "readback failed"})`;
      }
      return "Workout was created but could not be verified.";
    }
    case "secret":
      return `Secret store failure: ${formatPrimitive(detail)}`;
    case "model_signed_out": {
      const provider = detail && typeof detail === "object" ? detail.provider : detail;
      return `Not signed in to ${providerLabel(provider)}.`;
    }
    case "oauth": {
      const provider = detail && typeof detail === "object" ? detail.provider : null;
      const reason = detail && typeof detail === "object" ? detail.reason : null;
      return `${providerLabel(provider)} sign-in failed: ${describeReason(reason)}`;
    }
    case "model": {
      const provider = detail && typeof detail === "object" ? detail.provider : null;
      const reason = detail && typeof detail === "object" ? detail.reason : null;
      return `${providerLabel(provider)} did not return a usable workout draft: ${describeReason(reason)}`;
    }
    default: {
      const label = humanize(kind || "error");
      if (detail !== undefined && detail !== null) {
        const detailText = formatPrimitive(detail);
        return detailText ? `${label}: ${detailText}` : label;
      }
      return label;
    }
  }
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

function readRangeInputs(minInput, maxInput) {
  const minRaw = minInput.value.trim();
  const maxRaw = maxInput.value.trim();
  if (minRaw === "" && maxRaw === "") return null;
  const minValue = Number(minRaw);
  const maxValue = Number(maxRaw);
  const hasMin = minRaw !== "" && Number.isFinite(minValue);
  const hasMax = maxRaw !== "" && Number.isFinite(maxValue);
  if (hasMin && hasMax) return { min: minValue, max: maxValue };
  if (hasMin) return { min: minValue, max: minValue };
  if (hasMax) return { min: maxValue, max: maxValue };
  return null;
}

function rangeToInput(range, key) {
  if (!range || typeof range !== "object") return "";
  const value = range[key];
  return typeof value === "number" && Number.isFinite(value) ? String(value) : "";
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
  if (state.tp.busy) {
    statusEl.textContent = "Working…";
  } else if (!state.tp.loaded) {
    statusEl.textContent = "Checking…";
  } else if (state.tp.signedIn) {
    const count = state.tp.athletes.length;
    statusEl.textContent = `Signed in (${count} athlete${count === 1 ? "" : "s"})`;
  } else {
    statusEl.textContent = "Not signed in";
  }
  signInBtn.disabled = state.tp.busy || state.tp.signedIn;
  signOutBtn.disabled = state.tp.busy || !state.tp.signedIn;
  setText("tp-error", state.tpError || "");
}

async function loadTpStatus() {
  try {
    const roster = await invokeCore("trainingpeaks_status", {});
    state.tp.loaded = true;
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
    state.tp.signedIn = false;
    state.tp.athletes = [];
    state.tpError = formatError(error);
    await setAthlete(null);
  }
  renderTp();
  renderAthlete();
  updateUploadState();
  renderUpload();
}

async function onTpSignIn() {
  if (state.tp.busy) return;
  state.tp.busy = true;
  state.tpError = null;
  renderTp();
  try {
    const roster = await invokeCore("trainingpeaks_sign_in", {});
    state.tp.loaded = true;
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
    state.tpError = formatError(error);
  } finally {
    state.tp.busy = false;
    renderTp();
    renderAthlete();
    updateUploadState();
    renderUpload();
  }
}

async function onTpSignOut() {
  if (state.tp.busy) return;
  state.tp.busy = true;
  state.tpError = null;
  renderTp();
  try {
    await invokeCore("trainingpeaks_sign_out", {});
    state.tp.signedIn = false;
    state.tp.athletes = [];
    state.athlete.pickedDates = {};
    await setAthlete(null);
  } catch (error) {
    state.tpError = formatError(error);
  } finally {
    state.tp.busy = false;
    renderTp();
    renderAthlete();
    updateUploadState();
    renderUpload();
  }
}

/* ---------- Athlete / date / start time ---------- */

function invalidateUploadForContextChange() {
  state.confirmOpen = false;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  state.upload.error = null;
  state.upload.failureMeta = null;
  renderUpload();
  updateUploadState();
}

async function setAthlete(id) {
  state.athlete.id = id;
  state.athlete.timeZone = "";
  state.athlete.zones = [];
  state.athlete.ftpWatts = null;
  state.athlete.date = id !== null ? state.athlete.pickedDates[id] || "" : "";
  state.athleteError = null;
  state.athlete.loadingContext = id !== null;
  invalidateUploadForContextChange();
  renderAthlete();
  renderPromptState();
  if (id === null) return;
  try {
    const context = await invokeCore("athlete_context", { athleteId: id });
    if (state.athlete.id !== id) return;
    state.athlete.timeZone = context && context.time_zone ? context.time_zone : "";
    state.athlete.zones = context && Array.isArray(context.zones) ? context.zones : [];
    state.athlete.ftpWatts =
      context && typeof context.ftp_watts === "number" ? context.ftp_watts : null;
    if (!state.athlete.pickedDates[id]) {
      state.athlete.date =
        context && typeof context.default_date === "string" ? context.default_date : "";
      const dateInput = document.getElementById("athlete-date");
      if (dateInput) dateInput.value = state.athlete.date;
    }
  } catch (error) {
    if (state.athlete.id !== id) return;
    state.athleteError = formatError(error);
  } finally {
    if (state.athlete.id === id) state.athlete.loadingContext = false;
  }
  renderAthlete();
  renderPromptState();
  updateUploadState();
}

function renderAthlete() {
  const select = document.getElementById("athlete-select");
  const dateInput = document.getElementById("athlete-date");
  const startInput = document.getElementById("athlete-start-time");
  const options = [];
  if (!state.tp.signedIn || state.tp.athletes.length === 0) {
    const placeholder = document.createElement("option");
    placeholder.value = "";
    placeholder.textContent = state.tp.signedIn ? "No athletes found" : "Sign in to TrainingPeaks";
    options.push(placeholder);
  } else {
    const placeholder = document.createElement("option");
    placeholder.value = "";
    placeholder.textContent = "Select an athlete";
    options.push(placeholder);
    for (const athlete of state.tp.athletes) {
      const option = document.createElement("option");
      option.value = String(athlete.id);
      option.textContent = athlete.display_name;
      options.push(option);
    }
  }
  select.replaceChildren(...options);
  select.value = state.athlete.id !== null ? String(state.athlete.id) : "";
  select.disabled = !state.tp.signedIn || state.tp.athletes.length === 0;
  const hasAthlete = state.tp.signedIn && state.athlete.id !== null;
  dateInput.disabled = !hasAthlete;
  startInput.disabled = !hasAthlete;
  dateInput.value = state.athlete.date || "";
  startInput.value = state.athlete.startTime || "";
  let tzText = "";
  if (state.athlete.timeZone) {
    tzText = `Time zone: ${state.athlete.timeZone}`;
  } else if (state.athlete.loadingContext) {
    tzText = "Loading athlete time zone…";
  }
  setText("athlete-tz", tzText);
  setText("athlete-error", state.athleteError || "");
}

function onAthleteSelectChange() {
  const select = document.getElementById("athlete-select");
  const value = select.value;
  const id = value === "" ? null : Number(value);
  if (id !== null && !Number.isFinite(id)) return;
  if (id === state.athlete.id) return;
  setAthlete(id).then(() => {
    renderAthlete();
    updateUploadState();
  });
}

function onDateChange() {
  const dateInput = document.getElementById("athlete-date");
  state.athlete.date = dateInput.value;
  if (state.athlete.id !== null) {
    if (dateInput.value) {
      state.athlete.pickedDates[state.athlete.id] = dateInput.value;
    } else {
      delete state.athlete.pickedDates[state.athlete.id];
    }
  }
  invalidateUploadForContextChange();
}

function onStartTimeChange() {
  const startInput = document.getElementById("athlete-start-time");
  state.athlete.startTime = startInput.value;
  invalidateUploadForContextChange();
}

/* ---------- Model accounts ---------- */

function renderModel() {
  const pending = state.models.pending;
  const cancelBtn = document.getElementById("model-cancel-sign-in");
  const pendingEl = document.getElementById("model-pending");
  if (pending) {
    cancelBtn.classList.remove("hidden");
    cancelBtn.disabled = state.models.cancelling;
    pendingEl.classList.remove("hidden");
    pendingEl.textContent = `Waiting for browser sign-in to ${PROVIDER_INFO[pending].label}. Complete the flow in your browser, or cancel here.`;
  } else {
    cancelBtn.classList.add("hidden");
    pendingEl.classList.add("hidden");
    pendingEl.textContent = "";
  }
  for (const provider of PROVIDERS) {
    const info = PROVIDER_INFO[provider];
    const btn = document.getElementById(`model-${info.rowId}-sign-in`);
    if (btn) btn.disabled = Boolean(pending) || state.models.cancelling;
  }

  const accounts = document.getElementById("model-accounts");
  const rows = [];
  for (const provider of PROVIDERS) {
    const info = PROVIDER_INFO[provider];
    const status =
      state.models.statuses.find((item) => item && item.provider === provider) || null;
    const signedIn = Boolean(status && status.signed_in);
    const row = h("div", { class: "account-row" });
    const left = h("div", { class: "account-main" });
    left.appendChild(
      h(
        "div",
        { class: "account-name" },
        h("span", { class: "account-model", text: info.label }),
        h("span", {
          class: `badge ${signedIn ? "badge-ok" : "badge-muted"}`,
          text: signedIn ? "Signed in" : "Not signed in"
        })
      )
    );
    if (signedIn && status) {
      const identityBits = [];
      if (status.email) identityBits.push(status.email);
      if (status.organization) identityBits.push(status.organization);
      if (identityBits.length) {
        left.appendChild(h("div", { class: "account-meta", text: identityBits.join(" · ") }));
      }
    }
    const signOutBtn = h("button", {
      type: "button",
      class: "btn small",
      id: `model-${info.rowId}-sign-out`,
      text: "Sign out"
    });
    signOutBtn.disabled = !signedIn || Boolean(pending) || state.models.cancelling;
    signOutBtn.addEventListener("click", () => {
      onModelSignOut(provider);
    });
    row.appendChild(left);
    row.appendChild(signOutBtn);
    rows.push(row);
  }
  accounts.replaceChildren(...rows);

  const providerSelect = document.getElementById("build-provider");
  if (providerSelect) {
    for (const provider of PROVIDERS) {
      const info = PROVIDER_INFO[provider];
      const option = providerSelect.querySelector(`option[value="${provider}"]`);
      if (!option) continue;
      const signedIn = isSignedIn(provider);
      option.disabled = !signedIn;
      option.textContent = `${info.label}${signedIn ? "" : " (not signed in)"}`;
    }
    providerSelect.value = state.models.selected;
    providerSelect.disabled =
      Boolean(pending) ||
      state.models.cancelling ||
      !PROVIDERS.some((provider) => isSignedIn(provider));
  }
  setText("model-error", state.models.error || "");
  renderPromptState();
}

async function refreshModelStatus() {
  try {
    const list = await invokeCore("model_status", {});
    state.models.statuses = Array.isArray(list) ? list : [];
    if (!isSignedIn(state.models.selected)) {
      const fallback = PROVIDERS.find((provider) => isSignedIn(provider));
      if (fallback) state.models.selected = fallback;
    }
  } catch (error) {
    state.models.error = formatError(error);
  }
  renderModel();
  updateUploadState();
}

async function onModelSignIn(provider) {
  if (state.models.pending) return;
  state.models.pending = provider;
  state.models.error = null;
  renderModel();
  try {
    await invokeCore("model_sign_in", { provider });
    await refreshModelStatus();
  } catch (error) {
    if (!isCancellationError(error)) {
      state.models.error = formatError(error);
    }
  } finally {
    if (state.models.pending === provider) state.models.pending = null;
    state.models.cancelling = false;
    renderModel();
    updateUploadState();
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
  state.models.error = null;
  renderModel();
  try {
    await invokeCore("model_sign_out", { provider });
    await refreshModelStatus();
  } catch (error) {
    state.models.error = formatError(error);
    renderModel();
  }
}

/* ---------- Prompt / build ---------- */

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
    isSignedIn(state.models.selected)
  );
}

function renderPromptState() {
  const buildBtn = document.getElementById("build-draft");
  buildBtn.disabled = !canBuildDraft();
  setButtonLabel(buildBtn, state.build.running ? "Building…" : "Build workout");
  setText("build-error", state.build.error || "");
}

async function onBuildDraft() {
  if (!canBuildDraft()) return;
  state.build.running = true;
  state.build.error = null;
  renderPromptState();
  updateUploadState();
  try {
    const result = await invokeCore("build_draft", {
      provider: state.models.selected,
      prompt: state.prompt,
      athleteZones: state.athlete.zones,
      athleteFtpWatts: state.athlete.ftpWatts
    });
    if (state.analyzeTimer) {
      clearTimeout(state.analyzeTimer);
      state.analyzeTimer = null;
    }
    state.analyzeSeq += 1;
    state.draft = normalizeDraft(result && result.draft);
    state.analysis = result && result.analysis ? result.analysis : null;
    state.analysisFresh = Boolean(state.analysis);
    state.analysisError = null;
    state.confirmOpen = false;
    state.upload.receipt = null;
    state.upload.receiptMeta = null;
    state.upload.error = null;
    state.upload.failureMeta = null;
    renderEditor();
    renderAnalysis();
    renderUpload();
  } catch (error) {
    state.build.error = formatError(error);
  } finally {
    state.build.running = false;
    renderPromptState();
    updateUploadState();
  }
}

/* ---------- Draft editing ---------- */

function draftEdited(options) {
  const opts = options || {};
  state.confirmOpen = false;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  state.upload.error = null;
  state.upload.failureMeta = null;
  state.analysisFresh = false;
  state.analysisError = null;
  if (opts.rerender && state.draft) renderEditor();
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
    placeholder: "min",
    value: rangeToInput(initialRange, "min"),
    "data-path": path
  });
  const maxInput = h("input", {
    type: "number",
    step: "any",
    placeholder: "max",
    value: rangeToInput(initialRange, "max"),
    "data-path": path
  });
  const sync = () => {
    onUpdate(readRangeInputs(minInput, maxInput));
  };
  minInput.addEventListener("input", sync);
  maxInput.addEventListener("input", sync);
  return [minInput, maxInput];
}

function renderEditor() {
  const editor = document.getElementById("draft-editor");
  const empty = document.getElementById("draft-empty");
  const draftSection = document.getElementById("draft-section");
  const uploadSection = document.getElementById("upload-section");
  if (!state.draft) {
    draftSection.hidden = true;
    uploadSection.hidden = true;
    editor.replaceChildren();
    editor.classList.add("hidden");
    empty.classList.remove("hidden");
    return;
  }
  draftSection.hidden = false;
  uploadSection.hidden = false;
  empty.classList.add("hidden");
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
      draftEdited();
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
  nodes.push(h("div", { class: "row add-blocks" }, addStepBtn, addRepeatBtn));

  editor.replaceChildren(...nodes);
  applyIssueHighlights();
}

function renderBlockCard(draft, block, blockIndex) {
  const isRepeat = block.type === "repeat";
  const card = h("div", {
    class: "card block",
    "data-path": `blocks[${blockIndex}]`
  });

  const head = h("div", { class: "block-head" });
  head.appendChild(
    h("span", { class: "block-kind", text: isRepeat ? "Repeat block" : "Step block" })
  );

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
      block.repetitions = parseU32(repsInput.value, 1);
      draftEdited();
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
    actionButton(
      "Move up",
      () => {
        if (blockIndex <= 0) return;
        const blocks = draft.blocks;
        const moved = blocks[blockIndex - 1];
        blocks[blockIndex - 1] = blocks[blockIndex];
        blocks[blockIndex] = moved;
        draftEdited({ rerender: true });
      },
      { icon: "up", iconOnly: true, disabled: blockIndex === 0 }
    )
  );
  controls.appendChild(
    actionButton(
      "Move down",
      () => {
        const blocks = draft.blocks;
        if (blockIndex >= blocks.length - 1) return;
        const moved = blocks[blockIndex + 1];
        blocks[blockIndex + 1] = blocks[blockIndex];
        blocks[blockIndex] = moved;
        draftEdited({ rerender: true });
      },
      { icon: "down", iconOnly: true, disabled: blockIndex === draft.blocks.length - 1 }
    )
  );
  controls.appendChild(
    actionButton(
      "Duplicate",
      () => {
        const copy = cloneValue(block);
        draft.blocks.splice(blockIndex + 1, 0, copy);
        draftEdited({ rerender: true });
      },
      { icon: "duplicate", iconOnly: true }
    )
  );
  controls.appendChild(
    actionButton(
      "Delete",
      () => {
        draft.blocks.splice(blockIndex, 1);
        draftEdited({ rerender: true });
      },
      { icon: "delete", iconOnly: true }
    )
  );
  if (isRepeat) {
    const canConvert = Array.isArray(block.steps) && block.steps.length === 1;
    controls.appendChild(
      actionButton(
        "Convert to step",
        () => {
          if (!canConvert) return;
          const only = block.steps[0];
          draft.blocks[blockIndex] = Object.assign({ type: "step" }, only);
          draftEdited({ rerender: true });
        },
        {
          icon: "convert",
          iconOnly: true,
          disabled: !canConvert,
          title: canConvert ? "Convert to step" : "Only a single-step repeat can convert to a step block"
        }
      )
    );
  } else {
    controls.appendChild(
      actionButton(
        "Convert to repeat",
        () => {
          const step = Object.assign({}, block);
          delete step.type;
          draft.blocks[blockIndex] = {
            type: "repeat",
            repetitions: 1,
            steps: [step]
          };
          draftEdited({ rerender: true });
        },
        { icon: "convert", iconOnly: true, title: "Convert to repeat" }
      )
    );
  }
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
    const addStep = actionButton(
      "Add step",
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
  const card = h("div", { class: "card step", "data-path": basePath });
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
    controls.appendChild(
      actionButton(
        "Move up",
        () => {
          if (stepIndex <= 0) return;
          const steps = parentBlock.steps;
          const moved = steps[stepIndex - 1];
          steps[stepIndex - 1] = steps[stepIndex];
          steps[stepIndex] = moved;
          draftEdited({ rerender: true });
        },
        { icon: "up", iconOnly: true, disabled: stepIndex === 0 }
      )
    );
    controls.appendChild(
      actionButton(
        "Move down",
        () => {
          const steps = parentBlock.steps;
          if (stepIndex >= steps.length - 1) return;
          const moved = steps[stepIndex + 1];
          steps[stepIndex + 1] = steps[stepIndex];
          steps[stepIndex] = moved;
          draftEdited({ rerender: true });
        },
        { icon: "down", iconOnly: true, disabled: stepIndex === parentBlock.steps.length - 1 }
      )
    );
    controls.appendChild(
      actionButton(
        "Duplicate",
        () => {
          parentBlock.steps.splice(stepIndex + 1, 0, cloneValue(step));
          draftEdited({ rerender: true });
        },
        { icon: "duplicate", iconOnly: true }
      )
    );
    controls.appendChild(
      actionButton(
        "Delete",
        () => {
          parentBlock.steps.splice(stepIndex, 1);
          draftEdited({ rerender: true });
        },
        { icon: "delete", iconOnly: true }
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
    text: step.length_unit === "meter" ? "meters" : "seconds"
  });
  const lengthHint = h("span", {
    class: "hint",
    text: step.length_unit === "second" ? `= ${formatMmSs(step.length_value || 0)}` : ""
  });
  lengthInput.addEventListener("input", () => {
    step.length_value = parseU32(lengthInput.value, 0);
    if (step.length_unit === "second") {
      lengthHint.textContent = `= ${formatMmSs(step.length_value)}`;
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

  const isWatt = Boolean(state.draft && state.draft.primary_intensity === "watt");
  const targetUnit = isWatt ? " W" : "";
  const targetOptional = ["rest", "warmUp", "coolDown"].includes(step.intensity_class)
    ? " (optional)"
    : "";
  const targetMinLabel = `Target min${targetUnit}${targetOptional}`;
  const targetMaxLabel = `Target max${targetUnit}${targetOptional}`;

  const rowOne = h(
    "div",
    { class: "form-grid step-grid" },
    field("Step name", nameInput),
    field("Class", classSelect),
    h(
      "label",
      { class: "field" },
      h("span", { class: "field-label", text: "Length" }),
      h("span", { class: "inline-value" }, lengthInput, unitLabel, lengthHint)
    ),
    h(
      "label",
      { class: "field field-check" },
      openCheckbox,
      h("span", { class: "field-label", text: "Open duration" })
    ),
    field(targetMinLabel, targetInputs[0]),
    field(targetMaxLabel, targetInputs[1]),
    field("Cadence min (optional)", cadenceInputs[0]),
    field("Cadence max (optional)", cadenceInputs[1])
  );
  card.appendChild(rowOne);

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

function applyIssueHighlights() {
  const editor = document.getElementById("draft-editor");
  if (!editor) return;
  const nodes = editor.querySelectorAll("[data-path]");
  for (const node of nodes) node.classList.remove("issue");
  if (!state.analysis || !state.analysisFresh) return;
  const issues = Array.isArray(state.analysis.issues) ? state.analysis.issues : [];
  if (issues.length === 0) return;
  const paths = issues.map((issue) => (issue && issue.path ? issue.path : ""));
  for (const node of nodes) {
    const elementPath = node.getAttribute("data-path");
    if (!elementPath) continue;
    if (paths.some((issuePath) => pathOverlaps(issuePath, elementPath))) {
      node.classList.add("issue");
    }
  }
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

function renderAnalysis() {
  const container = document.getElementById("analysis");
  container.replaceChildren();
  if (!state.draft) {
    container.classList.add("hidden");
    return;
  }
  container.classList.remove("hidden");
  const draft = state.draft;
  const analysis = state.analysis;
  const isDistance = draft.primary_length === "distance";
  let totalText = "—";
  if (analysis && typeof analysis.total_length === "number") {
    totalText = isDistance ? `${analysis.total_length} m` : formatHms(analysis.total_length);
  }
  const count = expandedCount();

  const summary = h("div", { class: "analysis-summary" });
  summary.appendChild(statBlock("Total length", totalText));
  summary.appendChild(statBlock("Expanded steps", count === null ? "—" : String(count)));
  container.appendChild(summary);

  if (state.analysisError) {
    container.appendChild(
      h("p", { class: "error", role: "alert", text: `Analysis failed: ${state.analysisError}` })
    );
  } else if (!state.analysisFresh) {
    container.appendChild(h("p", { class: "muted", text: "Analyzing…" }));
  }

  const issuesBox = h("div", { class: "issues-box" });
  const issues = analysis && Array.isArray(analysis.issues) ? analysis.issues : [];
  if (issues.length > 0) {
    issuesBox.appendChild(
      h("p", {
        class: "issues-title",
        text: `Validation issues (${issues.length}) — upload is blocked until fixed`
      })
    );
    const list = h("ul", { class: "issues-list" });
    for (const issue of issues) {
      const item = h("li");
      item.appendChild(
        h("code", { class: "issue-path", text: issue && issue.path ? issue.path : "(draft)" })
      );
      item.appendChild(
        h("span", {
          class: "issue-message",
          text: ` — ${issue && issue.message ? issue.message : "invalid"}`
        })
      );
      list.appendChild(item);
    }
    issuesBox.appendChild(list);
  } else if (analysis) {
    issuesBox.appendChild(h("p", { class: "ok-text", text: "No validation issues." }));
  } else {
    issuesBox.appendChild(
      h("p", { class: "muted", text: "Waiting for analysis before upload is enabled." })
    );
  }
  container.appendChild(issuesBox);

  const warnings = analysis && Array.isArray(analysis.warnings) ? analysis.warnings : [];
  if (warnings.length > 0) {
    const warningsBox = h("div", { class: "warnings-box" });
    const warningsHead = h("div", { class: "warnings-head" });
    warningsHead.appendChild(h("span", { class: "badge badge-default", text: "Default recovery" }));
    warningsHead.appendChild(
      h("p", { class: "warnings-title", text: `Review warnings (${warnings.length}) — upload is still allowed` })
    );
    warningsBox.appendChild(warningsHead);
    const list = h("ul", { class: "issues-list" });
    for (const warning of warnings) {
      const item = h("li");
      item.appendChild(
        h("code", { class: "issue-path", text: warning && warning.path ? warning.path : "(draft)" })
      );
      item.appendChild(
        h("span", {
          class: "issue-message",
          text: ` — ${warning && warning.message ? warning.message : "review before upload"}`
        })
      );
      list.appendChild(item);
    }
    warningsBox.appendChild(list);
    container.appendChild(warningsBox);
  }

  const metrics = analysis && analysis.metrics ? analysis.metrics : null;
  if (metrics) {
    const grid = h("div", { class: "metrics-grid" });
    grid.appendChild(metricCard("Density", metrics.density, formatDensityRange));
    grid.appendChild(metricCard("ECO", metrics.eco, formatEcoRange));
    container.appendChild(grid);
  }
  container.appendChild(metricInfoDetails());
  applyIssueHighlights();
}

function statBlock(label, value) {
  return h(
    "div",
    { class: "stat" },
    h("span", { class: "stat-label", text: label }),
    h("span", { class: "stat-value", text: value })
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

function updateUploadState() {
  const button = document.getElementById("upload-button");
  const hint = document.getElementById("upload-hint");
  const issues =
    state.analysis && Array.isArray(state.analysis.issues) ? state.analysis.issues : [];
  let reason = "";
  if (!state.tp.signedIn) {
    reason = "Sign in to TrainingPeaks to upload.";
  } else if (state.athlete.id === null) {
    reason = "Choose an athlete.";
  } else if (!state.athlete.date) {
    reason = "Choose a date.";
  } else if (!state.draft) {
    reason = "Build a draft first.";
  } else if (!state.analysis || !state.analysisFresh) {
    reason = "Analyzing draft…";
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
  if (reason) {
    hint.textContent = reason;
  } else if (state.upload.running) {
    hint.textContent = "Uploading to TrainingPeaks…";
  } else if (state.confirmOpen) {
    hint.textContent = "";
  } else {
    hint.textContent =
      "Upload opens a confirmation before anything is sent to TrainingPeaks.";
  }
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

function summaryList(meta) {
  const list = h("dl", { class: "summary-list" });
  const rows = [
    ["Athlete", meta.athleteName || "—"],
    ["Date", meta.day || "—"],
    ["Start time", meta.startTime || "Not set"],
    ["Title", meta.title || "(untitled)"],
    ["Expanded steps", meta.expandedSteps === null ? "—" : String(meta.expandedSteps)]
  ];
  for (const row of rows) {
    list.appendChild(h("dt", { text: row[0] }));
    list.appendChild(h("dd", { text: row[1] }));
  }
  return list;
}

function renderReceipt(receipt, meta) {
  const box = h("div", { class: "result success-box" });
  const head = h("div", { class: "result-head" });
  head.appendChild(h("h3", { text: "Upload verified" }));
  head.appendChild(h("span", { class: "badge badge-ok", text: "Readback verified" }));
  box.appendChild(head);
  box.appendChild(
    h("p", {
      text: `TrainingPeaks workout ID ${receipt.workout_id} was created and its readback matches the draft.`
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
  return box;
}

function renderUploadFailure(failure) {
  const error = failure.err;
  const meta = failure.meta;
  const box = h("div", { class: "result error-box" });
  if (error && error.kind === "readback_mismatch") {
    const detail = error.detail && typeof error.detail === "object" ? error.detail : {};
    box.appendChild(h("h3", { text: "Created — readback not verified" }));
    box.appendChild(
      h("p", {
        text: `TrainingPeaks created workout ${detail.workout_id}, but the server readback differs from the submitted draft. This is not a verified structured upload.`
      })
    );
    const diffs = Array.isArray(detail.differences) ? detail.differences : [];
    if (diffs.length) {
      box.appendChild(h("p", { class: "field-label", text: "Differences" }));
      const list = h("ul", { class: "diff-list" });
      for (const diff of diffs) list.appendChild(h("li", { text: String(diff) }));
      box.appendChild(list);
    }
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  if (error && error.kind === "created_unverified") {
    const detail = error.detail && typeof error.detail === "object" ? error.detail : {};
    const id = detail.workout_id == null ? "an unknown ID" : `ID ${detail.workout_id}`;
    box.appendChild(h("h3", { text: "Created — not verified" }));
    box.appendChild(
      h("p", {
        text: `TrainingPeaks created the workout (${id}), but it could not be read back: ${detail.reason || "readback failed"}. It is on the athlete's calendar; check it in TrainingPeaks instead of uploading again.`
      })
    );
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  if (error && error.kind === "transport") {
    box.appendChild(h("h3", { text: "Upload outcome unknown" }));
    box.appendChild(
      h("p", {
        text: `${formatError(error)}. The workout may or may not have been created. Check TrainingPeaks before trying again.`
      })
    );
    if (meta) box.appendChild(summaryList(meta));
    return box;
  }
  box.appendChild(h("h3", { text: "Upload failed" }));
  box.appendChild(h("p", { text: formatError(error) }));
  if (error && error.kind === "validation" && Array.isArray(error.detail)) {
    const list = h("ul", { class: "issues-list" });
    for (const issue of error.detail) {
      list.appendChild(h("li", { text: formatIssue(issue) }));
    }
    box.appendChild(list);
  }
  if (error && error.kind === "rate_limited") {
    box.appendChild(h("p", { class: "muted", text: "No request was replayed automatically." }));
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

function renderUpload() {
  const confirm = document.getElementById("confirm-panel");
  confirm.replaceChildren();
  if (state.confirmOpen && state.draft) {
    confirm.classList.remove("hidden");
    const meta = state.confirmMeta || snapshotMeta();
    confirm.appendChild(h("h3", { text: "Confirm upload to TrainingPeaks" }));
    confirm.appendChild(
      h("p", {
        text: "Review the athlete, day, title and step count. Nothing has been sent yet."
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
    confirm.appendChild(summaryList(meta));
    const actions = h("div", { class: "row compact" });
    const confirmBtn = h("button", {
      type: "button",
      class: "btn primary",
      text: state.upload.running ? "Uploading…" : "Confirm upload"
    });
    confirmBtn.disabled = state.upload.running;
    confirmBtn.addEventListener("click", onConfirmUpload);
    const cancelBtn = h("button", {
      type: "button",
      class: "btn",
      text: "Cancel"
    });
    cancelBtn.disabled = state.upload.running;
    cancelBtn.addEventListener("click", () => {
      if (state.upload.running) return;
      state.confirmOpen = false;
      state.confirmMeta = null;
      renderUpload();
      updateUploadState();
      renderPromptState();
    });
    actions.appendChild(confirmBtn);
    actions.appendChild(cancelBtn);
    confirm.appendChild(actions);
  } else {
    confirm.classList.add("hidden");
  }

  const result = document.getElementById("upload-result");
  result.replaceChildren();
  if (state.upload.running) {
    result.appendChild(h("p", { class: "muted", text: "Uploading to TrainingPeaks…" }));
  } else if (state.upload.receipt) {
    result.appendChild(renderReceipt(state.upload.receipt, state.upload.receiptMeta));
  } else if (state.upload.error) {
    result.appendChild(
      renderUploadFailure({ err: state.upload.error, meta: state.upload.failureMeta })
    );
  }
}

function resetBuilderForNewWorkout() {
  if (state.analyzeTimer !== null) {
    clearTimeout(state.analyzeTimer);
    state.analyzeTimer = null;
  }
  state.analyzeSeq += 1;
  state.prompt = "";
  state.build.error = null;
  state.draft = null;
  state.analysis = null;
  state.analysisFresh = false;
  state.analysisError = null;
  state.confirmOpen = false;
  state.confirmMeta = null;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  state.upload.error = null;
  state.upload.failureMeta = null;
  state.athlete.startTime = "";
  const promptInput = document.getElementById("prompt-input");
  if (promptInput) promptInput.value = "";
  renderAthlete();
  renderPromptState();
  renderEditor();
  renderAnalysis();
  renderUpload();
  updateUploadState();
}

function onUploadClick() {
  if (!uploadReady() || state.confirmOpen) return;
  state.confirmOpen = true;
  state.upload.receipt = null;
  state.upload.receiptMeta = null;
  state.upload.error = null;
  state.upload.failureMeta = null;
  state.confirmMeta = snapshotMeta();
  renderUpload();
  updateUploadState();
  renderPromptState();
}

async function onConfirmUpload() {
  if (state.upload.running || !uploadReady()) return;
  const meta = state.confirmMeta || snapshotMeta();
  const args = {
    athleteId: state.athlete.id,
    day: state.athlete.date,
    startTime: state.athlete.startTime ? state.athlete.startTime : null,
    draft: state.draft
  };
  state.upload.running = true;
  state.upload.error = null;
  state.upload.failureMeta = null;
  renderUpload();
  updateUploadState();
  renderPromptState();
  try {
    await invokeCore("upload_workout", args);
    resetBuilderForNewWorkout();
  } catch (error) {
    state.upload.error = error;
    state.upload.failureMeta = meta;
  } finally {
    state.upload.running = false;
    state.confirmOpen = false;
    state.confirmMeta = null;
    renderUpload();
    updateUploadState();
    renderPromptState();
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
  const toggle = document.getElementById("sidebar-toggle");
  if (!toggle) return;
  const label = state.sidebarCollapsed ? "Expand navigation" : "Collapse navigation";
  toggle.setAttribute("aria-expanded", state.sidebarCollapsed ? "false" : "true");
  toggle.setAttribute("aria-label", label);
  toggle.title = label;
  setIcon(toggle, state.sidebarCollapsed ? "panel-expand" : "panel-collapse");
}

function switchSidebar() {
  state.sidebarCollapsed = !state.sidebarCollapsed;
  persistSidebarPreference(state.sidebarCollapsed);
  applySidebar();
}

function switchTab(tab) {
  if (tab !== "builder" && tab !== "settings") return;
  state.activeTab = tab;
  const onBuilder = tab === "builder";
  const builderTab = document.getElementById("tab-builder");
  const settingsTab = document.getElementById("tab-settings");
  document.getElementById("builder-tab").hidden = !onBuilder;
  document.getElementById("settings-tab").hidden = onBuilder;
  builderTab.setAttribute("aria-selected", onBuilder ? "true" : "false");
  settingsTab.setAttribute("aria-selected", onBuilder ? "false" : "true");
  builderTab.tabIndex = onBuilder ? 0 : -1;
  settingsTab.tabIndex = onBuilder ? -1 : 0;
}

/* ---------- Speech: Whisper model and dictation ---------- */

function speechErrorMessage(error) {
  if (error && typeof error === "object" && typeof error.message === "string" && error.message) {
    return error.message;
  }
  if (typeof error === "string" && error) return error;
  if (error && typeof error === "object" && error.code) return String(error.code);
  return String(error);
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
  return `${Math.floor((Number(bytes) || 0) / (1024 * 1024))} MiB`;
}

function renderSpeech() {
  const speech = state.speech;
  const downloadBtn = document.getElementById("whisper-download");
  const cancelDownloadBtn = document.getElementById("whisper-cancel-download");
  const progress = document.getElementById("whisper-progress");
  const progressLabel = document.getElementById("whisper-progress-label");
  const statusText = document.getElementById("whisper-status-text");
  const dictateBtn = document.getElementById("dictation-button");
  const cancelDictationBtn = document.getElementById("dictation-cancel");
  const indicator = document.getElementById("recording-indicator");
  const dictationStatus = document.getElementById("dictation-status");

  const downloadActive = speech.downloading || speech.downloadPending;
  if (downloadBtn) {
    downloadBtn.disabled = downloadActive || speech.busy || speech.downloaded;
    setButtonLabel(
      downloadBtn,
      speech.downloaded ? "Whisper Small downloaded" : "Download Whisper Small"
    );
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
  if (statusText) {
    if (speech.error) {
      statusText.textContent = speech.error;
      statusText.className = "error";
    } else if (downloadActive) {
      statusText.textContent = "Downloading Whisper Small…";
      statusText.className = "muted";
    } else if (speech.downloaded) {
      statusText.textContent = "Whisper Small is ready. Audio is transcribed on this Mac.";
      statusText.className = "muted";
    } else {
      statusText.textContent = "Not downloaded. Whisper Small is about 466 MiB.";
      statusText.className = "muted";
    }
  }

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
    dictateBtn.disabled = speech.busy || speech.transcribing || speech.cancelBusy;
  }
  if (cancelDictationBtn) {
    cancelDictationBtn.classList.toggle("hidden", !speech.recording);
    cancelDictationBtn.disabled = speech.busy;
  }
  if (indicator) {
    indicator.classList.toggle("hidden", !speech.recording);
  }
  if (dictationStatus) {
    dictationStatus.textContent = speech.statusText;
  }
}

function ensureSpeechPoll() {
  const speech = state.speech;
  const shouldPoll = speech.downloading || speech.downloadPending || speech.transcribing;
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
    const status = await invokeCore("whisper_status");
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

async function loadWhisperStatus() {
  try {
    applySpeechStatus(await invokeCore("whisper_status"));
  } catch (error) {
    state.speech.error = speechErrorMessage(error);
  }
  renderSpeech();
  ensureSpeechPoll();
}

async function onWhisperDownload() {
  const speech = state.speech;
  if (speech.busy || speech.downloadPending || speech.downloading) return;
  speech.busy = true;
  speech.downloadPending = true;
  speech.error = "";
  renderSpeech();
  ensureSpeechPoll();
  try {
    applySpeechStatus(await invokeCore("whisper_download"));
  } catch (error) {
    speech.error = speechErrorMessage(error);
    try {
      applySpeechStatus(await invokeCore("whisper_status"));
    } catch (ignored) {
      // Keep the download error visible.
    }
  } finally {
    speech.busy = false;
    speech.downloadPending = false;
    renderSpeech();
    ensureSpeechPoll();
  }
}

async function onWhisperCancelDownload() {
  const speech = state.speech;
  if (speech.cancelBusy || !(speech.downloading || speech.downloadPending)) return;
  speech.cancelBusy = true;
  speech.error = "";
  renderSpeech();
  try {
    applySpeechStatus(await invokeCore("whisper_cancel_download"));
  } catch (error) {
    speech.error = speechErrorMessage(error);
  } finally {
    speech.cancelBusy = false;
    renderSpeech();
    ensureSpeechPoll();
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
  promptInput.focus();
  promptInput.setSelectionRange(next.length, next.length);
  renderPromptState();
}

async function onDictationButtonClick() {
  if (state.confirmOpen || state.upload.running) return;
  const speech = state.speech;
  if (speech.busy) return;
  if (speech.recording) {
    await stopDictation();
    return;
  }
  if (speech.transcribing) return;
  if (!speech.loaded) {
    try {
      applySpeechStatus(await invokeCore("whisper_status"));
    } catch (error) {
      speech.statusText = speechErrorMessage(error);
      renderSpeech();
      return;
    }
  }
  if (!speech.downloaded) {
    speech.statusText = "Download Whisper Small in Settings to dictate.";
    renderSpeech();
    return;
  }
  speech.busy = true;
  speech.statusText = "";
  renderSpeech();
  try {
    applySpeechStatus(await invokeCore("dictation_start"));
    speech.recording = true;
  } catch (error) {
    speech.recording = false;
    speech.statusText = speechErrorMessage(error);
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
  speech.statusText = "Transcribing…";
  renderSpeech();
  renderPromptState();
  ensureSpeechPoll();
  try {
    const result = await invokeCore("dictation_stop");
    const text = result && typeof result.text === "string" ? result.text.trim() : "";
    if (text) {
      speech.statusText = "";
      appendDictatedText(text);
    } else {
      speech.statusText = "No speech detected. Try again.";
    }
  } catch (error) {
    speech.statusText = speechErrorMessage(error);
  } finally {
    speech.transcribing = false;
    speech.recording = false;
    speech.busy = false;
    try {
      applySpeechStatus(await invokeCore("whisper_status"));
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
    speech.statusText = "";
  } catch (error) {
    speech.statusText = speechErrorMessage(error);
  } finally {
    speech.busy = false;
    renderSpeech();
    renderPromptState();
    ensureSpeechPoll();
  }
}

/* ---------- Wiring ---------- */

function bindStaticControls() {
  hydrateStaticIcons();
  document.getElementById("sidebar-toggle").addEventListener("click", switchSidebar);
  document.getElementById("tab-builder").addEventListener("click", () => switchTab("builder"));
  document.getElementById("tab-settings").addEventListener("click", () => switchTab("settings"));
  for (const id of ["tab-builder", "tab-settings"]) {
    document.getElementById(id).addEventListener("keydown", (event) => {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      event.preventDefault();
      const next = state.activeTab === "builder" ? "settings" : "builder";
      switchTab(next);
      const nextTab = document.getElementById(`tab-${next}`);
      if (nextTab) nextTab.focus();
    });
  }
  document.getElementById("tp-sign-in").addEventListener("click", onTpSignIn);
  document.getElementById("tp-sign-out").addEventListener("click", onTpSignOut);
  for (const provider of PROVIDERS) {
    const info = PROVIDER_INFO[provider];
    document
      .getElementById(`model-${info.rowId}-sign-in`)
      .addEventListener("click", () => onModelSignIn(provider));
  }
  document
    .getElementById("model-cancel-sign-in")
    .addEventListener("click", onCancelModelSignIn);
  document
    .getElementById("athlete-select")
    .addEventListener("change", onAthleteSelectChange);
  document.getElementById("athlete-date").addEventListener("change", onDateChange);
  document
    .getElementById("athlete-start-time")
    .addEventListener("change", onStartTimeChange);
  const promptInput = document.getElementById("prompt-input");
  promptInput.addEventListener("input", () => {
    state.prompt = promptInput.value;
    renderPromptState();
  });
  document.getElementById("build-provider").addEventListener("change", (event) => {
    const value = event.target.value;
    if (PROVIDERS.includes(value) && isSignedIn(value)) {
      state.models.selected = value;
      renderPromptState();
    }
  });
  document.getElementById("dictation-button").addEventListener("click", onDictationButtonClick);
  document.getElementById("dictation-cancel").addEventListener("click", onDictationCancel);
  document.getElementById("whisper-download").addEventListener("click", onWhisperDownload);
  document
    .getElementById("whisper-cancel-download")
    .addEventListener("click", onWhisperCancelDownload);
  document.getElementById("build-draft").addEventListener("click", onBuildDraft);
  document.getElementById("upload-button").addEventListener("click", onUploadClick);
}

async function init() {
  bindStaticControls();
  state.sidebarCollapsed = readSidebarPreference();
  applySidebar();
  switchTab(state.activeTab);
  renderTp();
  renderModel();
  renderAthlete();
  renderPromptState();
  renderEditor();
  renderAnalysis();
  renderUpload();
  renderSpeech();
  updateUploadState();
  await Promise.all([loadTpStatus(), refreshModelStatus(), loadWhisperStatus()]);
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", () => {
    init();
  });
} else {
  init();
}
