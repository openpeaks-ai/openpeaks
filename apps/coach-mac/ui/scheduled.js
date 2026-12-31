"use strict";

(function () {
  const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
  const COMMON_TIME_ZONES = [
    "UTC",
    "America/Los_Angeles",
    "America/Denver",
    "America/Chicago",
    "America/New_York",
    "Europe/London",
    "Europe/Berlin",
    "Asia/Tokyo",
    "Australia/Sydney"
  ];

  const st = {
    initialized: false,
    items: null,
    loaded: false,
    loading: false,
    error: "",
    status: "",
    runs: new Map(),
    runsLoading: new Set(),
    runsError: new Map(),
    runningNow: new Set(),
    projects: null,
    projectsLoading: false,
    projectsError: "",
    formOpen: false,
    editingId: null,
    draft: null,
    saving: false,
    formError: "",
    formErrorField: "",
    saveBtn: null,
    onceErrorEl: null,
    onceDateInput: null,
    timeInput: null,
    tzInput: null,
    pendingOpenId: null,
    picker: null,
    pickerEl: null,
    pickerSig: "",
    athleteHintEl: null,
    previewTimer: null,
    previewSeq: 0,
    previewEl: null,
    modelSelect: null,
    modelHint: null,
    modelSettingsBtn: null,
    modelSig: "",
    savedModel: null
  };

  function $(id) {
    return document.getElementById(id);
  }

  const actionUi = { root: null, refreshBtn: null, newBtn: null };

  function ensureActionGroup() {
    let group =
      actionUi.root && actionUi.root.isConnected
        ? actionUi.root
        : document.querySelector(".page-head .scheduled-actions");
    if (!group) {
      const pageHead = document.querySelector(".page-head");
      if (!pageHead) return;
      group = h("div", { class: "page-action-group scheduled-actions" });
      pageHead.appendChild(group);
    }
    if (actionUi.root !== group) {
      group.replaceChildren();
      const refreshBtn = h("button", {
        class: "btn small task-refresh-btn",
        type: "button",
        text: "Refresh"
      });
      refreshBtn.addEventListener("click", () => void refresh());
      const newBtn = h("button", {
        class: "btn primary small task-new-btn",
        type: "button",
        text: "New scheduled task"
      });
      newBtn.addEventListener("click", () => openTaskForm(null));
      group.appendChild(refreshBtn);
      group.appendChild(newBtn);
      actionUi.root = group;
      actionUi.refreshBtn = refreshBtn;
      actionUi.newBtn = newBtn;
    }
    actionUi.refreshBtn.disabled = st.loading;
  }

  function defaultTimeZone() {
    try {
      const tz = Intl.DateTimeFormat().resolvedOptions().timeZone;
      return tz || "UTC";
    } catch (error) {
      return "UTC";
    }
  }

  function localTimeZone() {
    try {
      return Intl.DateTimeFormat().resolvedOptions().timeZone || "";
    } catch (error) {
      return "";
    }
  }

  function nextRunZoneSuffix(timeZone) {
    const tz = typeof timeZone === "string" ? timeZone.trim() : "";
    if (!tz || tz === localTimeZone()) return "";
    return ` (${tz})`;
  }

  const ONCE_PAST_MESSAGE = "That time has already passed. Pick a future date and time.";

  function todayIso() {
    const now = new Date();
    const y = now.getFullYear();
    const m = String(now.getMonth() + 1).padStart(2, "0");
    const d = String(now.getDate()).padStart(2, "0");
    return `${y}-${m}-${d}`;
  }

  function formatClockHourMinute(hour, minute) {
    if (window.OpenPeaksTime && typeof window.OpenPeaksTime.formatClock === "function") {
      return window.OpenPeaksTime.formatClock(hour, minute);
    }
    const h = ((Number(hour) % 24) + 24) % 24;
    const m = String(((Number(minute) % 60) + 60) % 60).padStart(2, "0");
    const suffix = h < 12 ? "AM" : "PM";
    const twelve = h % 12 === 0 ? 12 : h % 12;
    const localized = new Date(2000, 0, 1, h, Number(m));
    try {
      return localized.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
    } catch (error) {
      return `${twelve}:${m} ${suffix}`;
    }
  }

  function normalizeTime24(time) {
    if (!time) return "—";
    const match = /^(\d{1,2}):(\d{2})/.exec(String(time));
    if (!match) return String(time);
    return `${String(match[1]).padStart(2, "0")}:${match[2]}`;
  }

  function formatClockTime(time) {
    if (!time) return "—";
    const match = /^(\d{1,2}):(\d{2})/.exec(String(time));
    if (!match) return String(time);
    return formatClockHourMinute(Number(match[1]), Number(match[2]));
  }

  function zonedParts(date, timeZone) {
    const base = {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23"
    };
    const options = timeZone ? Object.assign({ timeZone }, base) : base;
    const parts = new Intl.DateTimeFormat("en-US", options).formatToParts(date);
    const map = {};
    for (const part of parts) map[part.type] = part.value;
    return {
      year: Number(map.year),
      month: Number(map.month),
      day: Number(map.day),
      hour: Number(map.hour === "24" ? "00" : map.hour),
      minute: Number(map.minute)
    };
  }

  function zonedDateFromWallClock(dateIso, time, timeZone) {
    const dm = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(dateIso || ""));
    const tm = /^(\d{2}):(\d{2})$/.exec(String(time || ""));
    if (!dm || !tm) return null;
    const wall = {
      year: Number(dm[1]),
      month: Number(dm[2]),
      day: Number(dm[3]),
      hour: Number(tm[1]),
      minute: Number(tm[2])
    };
    const utcWall = Date.UTC(wall.year, wall.month - 1, wall.day, wall.hour, wall.minute);
    const zone = (timeZone || "").trim();
    if (!zone) return new Date(utcWall);
    try {
      // Two passes settle the zone offset, including across DST changes.
      let ts = utcWall;
      for (let i = 0; i < 2; i += 1) {
        const p = zonedParts(new Date(ts), zone);
        const zonedWall = Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute);
        ts += utcWall - zonedWall;
      }
      return new Date(ts);
    } catch (error) {
      return new Date(utcWall);
    }
  }

  function onceWallClockInPast(draft) {
    if (!draft || draft.recurrenceType !== "once") return false;
    const when = zonedDateFromWallClock(draft.onceDate, draft.time, draft.time_zone);
    if (!when || Number.isNaN(when.getTime())) return false;
    return when.getTime() <= Date.now();
  }

  function nextOnceDate(time, timeZone) {
    const zone = (timeZone || "").trim();
    let nowParts;
    try {
      nowParts = zonedParts(new Date(), zone || undefined);
    } catch (error) {
      const now = new Date();
      nowParts = {
        year: now.getFullYear(),
        month: now.getMonth() + 1,
        day: now.getDate(),
        hour: now.getHours(),
        minute: now.getMinutes()
      };
    }
    const isoOf = (y, m, d) =>
      `${String(y).padStart(4, "0")}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
    const today = isoOf(nowParts.year, nowParts.month, nowParts.day);
    const match = /^(\d{2}):(\d{2})$/.exec(String(time || ""));
    if (!match) return today;
    const nowMinutes = nowParts.hour * 60 + nowParts.minute;
    const chosenMinutes = Number(match[1]) * 60 + Number(match[2]);
    if (chosenMinutes > nowMinutes) return today;
    const next = new Date(Date.UTC(nowParts.year, nowParts.month - 1, nowParts.day + 1));
    return isoOf(next.getUTCFullYear(), next.getUTCMonth() + 1, next.getUTCDate());
  }

  function defaultDraft() {
    const first = enabledModels()[0];
    const timeZone = defaultTimeZone();
    const time = "09:00";
    return {
      title: "",
      prompt: "",
      project_id: "",
      provider: first ? first.provider : "",
      model: first ? first.id : "",
      recurrenceType: "daily",
      onceDate: nextOnceDate(time, timeZone),
      weeklyDays: new Set(["Mon"]),
      monthlyDay: "1",
      time,
      time_zone: timeZone,
      athletes: new Set(),
      enabled: true
    };
  }

  function timeZoneChoices(current) {
    let zones = [];
    try {
      if (typeof Intl.supportedValuesOf === "function") {
        zones = Intl.supportedValuesOf("timeZone");
      }
    } catch (error) {
      zones = [];
    }
    if (!Array.isArray(zones) || zones.length === 0) zones = COMMON_TIME_ZONES.slice();
    if (current && !zones.includes(current)) zones = [current].concat(zones);
    return zones;
  }

  function formatNextRun(value, timeZone) {
    if (!value) return "—";
    const date = value instanceof Date ? value : new Date(value);
    if (Number.isNaN(date.getTime())) return String(value);
    const base = {
      weekday: "short",
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23"
    };
    try {
      const options = timeZone ? Object.assign({ timeZone }, base) : base;
      const parts = new Intl.DateTimeFormat("en-US", options).formatToParts(date);
      const map = {};
      for (const part of parts) map[part.type] = part.value;
      const hour = map.hour === "24" ? "00" : map.hour;
      if (!map.weekday || !map.month || !map.day || hour === undefined || !map.minute) {
        return new Intl.DateTimeFormat("en-US", options).format(date);
      }
      return `${map.weekday}, ${map.month} ${map.day} at ${formatClockHourMinute(Number(hour), Number(map.minute))}`;
    } catch (error) {
      try {
        return new Intl.DateTimeFormat("en-US", { weekday: "short", month: "short", day: "numeric" }).format(date);
      } catch (fallbackError) {
        return String(value);
      }
    }
  }

  function formatNextRunWithZone(value, timeZone) {
    const formatted = formatNextRun(value, timeZone);
    if (!value || formatted === "—") return formatted;
    return formatted + nextRunZoneSuffix(timeZone);
  }

  function taskAthleteOptions(extraIds) {
    const options = [];
    const seen = new Set();
    const roster = Array.isArray(state.tp.athletes) ? state.tp.athletes : [];
    for (const athlete of roster) {
      if (!athlete || athlete.id === undefined || athlete.id === null || seen.has(athlete.id)) continue;
      seen.add(athlete.id);
      options.push({
        id: athlete.id,
        display_name: athlete.display_name || `Athlete ${athlete.id}`
      });
    }
    for (const id of extraIds || []) {
      if (seen.has(id)) continue;
      seen.add(id);
      options.push({ id, display_name: `Athlete ${id}` });
    }
    return options;
  }

  function athleteSig(list) {
    return list.map((athlete) => `${athlete.id}:${athlete.display_name}`).join("|");
  }

  function athleteHintText() {
    if (state.tp.signedIn) return "No athletes available from TrainingPeaks.";
    return "Sign in to TrainingPeaks in Settings to link athletes.";
  }

  function updateAthleteHint() {
    if (!st.athleteHintEl) return;
    const hasRoster = Array.isArray(state.tp.athletes) && state.tp.athletes.length > 0;
    st.athleteHintEl.textContent = hasRoster ? "" : athleteHintText();
    st.athleteHintEl.classList.toggle("hidden", hasRoster);
  }

  function destroyFormState() {
    if (st.previewTimer) {
      clearTimeout(st.previewTimer);
      st.previewTimer = null;
    }
    st.previewSeq += 1;
    if (st.picker) {
      try {
        st.picker.destroy();
      } catch (error) {
        // The container may already be gone after a render.
      }
    }
    st.picker = null;
    st.pickerEl = null;
    st.pickerSig = "";
    st.athleteHintEl = null;
    st.previewEl = null;
    st.saveBtn = null;
    st.onceErrorEl = null;
    st.onceDateInput = null;
    st.timeInput = null;
    st.tzInput = null;
    st.modelSelect = null;
    st.modelHint = null;
    st.modelSettingsBtn = null;
    st.modelSig = "";
  }

  function isProviderSignedIn(provider) {
    return signedInProviders().includes(provider);
  }

  function providerSignInSig() {
    const loaded = Boolean(state.models && state.models.loaded);
    const failed = Boolean(state.models && state.models.checkFailed);
    const states = PROVIDERS.map(
      (provider) => `${provider}:${isSignedIn(provider) ? "1" : "0"}`
    ).join(",");
    return `${loaded ? "loaded" : "unloaded"}|${failed ? "failed" : "ok"}|${states}`;
  }

  function savedModelExtra(enabled) {
    if (!st.savedModel) return null;
    const { provider, model } = st.savedModel;
    const key = modelKey(provider, model);
    if (enabled.some((option) => modelKey(option.provider, option.id) === key)) return null;
    const signedOut = !isProviderSignedIn(provider);
    const label = modelLabel(provider, model);
    return {
      provider,
      model,
      key,
      signedOut,
      label: `${label} (${signedOut ? "signed out" : "turned off"})`
    };
  }

  function modelControlSig(enabled) {
    const enabledSig = enabled
      .map((option) => `${modelKey(option.provider, option.id)}:${option.label}`)
      .join("|");
    const saved = st.savedModel
      ? `${modelKey(st.savedModel.provider, st.savedModel.model)}:${modelLabel(st.savedModel.provider, st.savedModel.model)}`
      : "";
    const draft = st.draft;
    const draftKey =
      draft && draft.provider && draft.model ? modelKey(draft.provider, draft.model) : "";
    return [providerSignInSig(), enabledSig, saved, draftKey].join("##");
  }

  function modelHintState(enabled) {
    if (state.models && state.models.checkFailed) {
      return {
        text: "Could not check model sign-ins. Open Settings to retry.",
        showSettings: true
      };
    }
    const signedIns = signedInProviders();
    if (!signedIns.length) {
      return {
        text: "Sign in to Claude or ChatGPT in Settings to use scheduled tasks.",
        showSettings: true
      };
    }
    const extra = savedModelExtra(enabled);
    const draft = st.draft;
    const draftKey =
      draft && draft.provider && draft.model ? modelKey(draft.provider, draft.model) : "";
    if (extra && draftKey === extra.key) {
      if (extra.signedOut) {
        return {
          text: "Sign in to Claude or ChatGPT in Settings to use scheduled tasks.",
          showSettings: true
        };
      }
      return {
        text: "This task keeps using this model until you choose another.",
        showSettings: false
      };
    }
    if (!enabled.length) {
      return { text: "No models are turned on.", showSettings: true };
    }
    return { text: "", showSettings: false };
  }

  function rebuildModelSelect(select, enabled) {
    const extra = savedModelExtra(enabled);
    const draft = st.draft;
    let draftKey =
      draft && draft.provider && draft.model ? modelKey(draft.provider, draft.model) : "";
    if (!draftKey && enabled.length) {
      draft.provider = enabled[0].provider;
      draft.model = enabled[0].id;
      draftKey = modelKey(draft.provider, draft.model);
    }
    const enabledKeys = new Set(enabled.map((option) => modelKey(option.provider, option.id)));
    const isValid =
      Boolean(draftKey) &&
      (enabledKeys.has(draftKey) || Boolean(extra && draftKey === extra.key));
    const invalidChoice = Boolean(draftKey) && !isValid;
    const signedInAny = signedInProviders().length > 0;
    select.replaceChildren();
    if (extra) {
      select.appendChild(h("option", { value: extra.key, text: extra.label }));
    }
    if (invalidChoice) {
      select.appendChild(h("option", { value: "", text: "Choose a model", disabled: true }));
    }
    if (!enabled.length && !extra && !invalidChoice) {
      select.appendChild(
        h("option", {
          value: "",
          text: signedInAny ? "No models on" : "No model signed in",
          disabled: true
        })
      );
      select.value = "";
      select.disabled = true;
      return;
    }
    for (const node of modelOptionNodes(enabled)) select.appendChild(node);
    if (isValid) {
      select.value = draftKey;
      select.disabled = false;
    } else {
      select.value = "";
      select.disabled = !enabled.length && !extra;
    }
  }

  function syncModelControl() {
    if (!st.modelSelect || !st.draft) return;
    const enabled = enabledModels();
    const sig = modelControlSig(enabled);
    if (sig !== st.modelSig) {
      st.modelSig = sig;
      const select = st.modelSelect;
      const hadFocus = document.activeElement === select;
      rebuildModelSelect(select, enabled);
      st.modelSig = modelControlSig(enabled);
      if (hadFocus) select.focus();
    }
    const hint = modelHintState(enabled);
    if (st.modelHint) {
      st.modelHint.textContent = hint.text;
      st.modelHint.classList.toggle("hidden", !hint.text);
    }
    if (st.modelSettingsBtn) {
      st.modelSettingsBtn.classList.toggle("hidden", !hint.showSettings);
    }
  }

  function updatePickerInPlace() {
    if (!st.formOpen || !st.picker || !st.draft) return;
    const list = taskAthleteOptions(Array.from(st.draft.athletes || []));
    const sig = athleteSig(list);
    if (sig !== st.pickerSig) {
      const hadPickerFocus = Boolean(
        st.pickerEl && document.activeElement && st.pickerEl.contains(document.activeElement)
      );
      st.pickerSig = sig;
      st.picker.setAthletes(list);
      if (hadPickerFocus && st.pickerEl && !st.pickerEl.contains(document.activeElement)) {
        st.picker.focusAdd();
      }
    }
    updateAthleteHint();
  }

  function scheduleForDraft(draft) {
    return {
      recurrence: recurrenceForDraft(draft),
      time: draft.time,
      time_zone: (draft.time_zone || "").trim()
    };
  }

  function canPreview(draft) {
    if (!draft.time || !/^\d{2}:\d{2}$/.test(draft.time)) return false;
    if (!draft.time_zone || !draft.time_zone.trim()) return false;
    if (draft.recurrenceType === "once" && !draft.onceDate) return false;
    if (draft.recurrenceType === "weekly" && draft.weeklyDays.size === 0) return false;
    if (draft.recurrenceType === "monthly") {
      const day = Number(draft.monthlyDay);
      if (!Number.isInteger(day) || day < 1 || day > 31) return false;
    }
    return true;
  }

  function setPreviewText(text) {
    if (st.previewEl && st.previewEl.isConnected) st.previewEl.textContent = text;
  }

  function schedulePreviewNow() {
    if (!st.formOpen || !st.draft) return;
    const seq = ++st.previewSeq;
    if (!canPreview(st.draft)) {
      setPreviewText("Next run: —");
      return;
    }
    const schedule = scheduleForDraft(st.draft);
    const timeZone = schedule.time_zone;
    if (onceWallClockInPast(st.draft)) {
      setPreviewText(ONCE_PAST_MESSAGE);
      return;
    }
    setPreviewText("Next run: …");
    invokeCore("schedule_preview", { schedule })
      .then((iso) => {
        if (seq !== st.previewSeq || !st.formOpen) return;
        setPreviewText(iso ? `Next run: ${formatNextRunWithZone(iso, timeZone)}` : "Next run: —");
      })
      .catch(() => {
        if (seq !== st.previewSeq || !st.formOpen) return;
        setPreviewText("Next run: —");
      });
  }

  function queuePreview() {
    clearTimeout(st.previewTimer);
    st.previewTimer = setTimeout(() => {
      st.previewTimer = null;
      schedulePreviewNow();
    }, 250);
  }

  function init() {
    if (st.initialized) return;
    st.initialized = true;
    ensureActionGroup();
  }

  function describeSchedule(schedule) {
    if (!schedule || typeof schedule !== "object") return "No schedule";
    const recurrence = schedule.recurrence || {};
    const time = formatClockTime(schedule.time);
    const tz = schedule.time_zone ? ` (${schedule.time_zone})` : "";
    const type = recurrence.type;
    if (type === "once") {
      return `Once on ${recurrence.date ? uiFormatDateOnly(recurrence.date) : "—"} at ${time}${tz}`;
    }
    if (type === "daily") return `Every day at ${time}${tz}`;
    if (type === "weekdays") return `Every weekday at ${time}${tz}`;
    if (type === "weekly") {
      const days = Array.isArray(recurrence.days)
        ? recurrence.days.map((day) => String(day || "").slice(0, 3)).filter(Boolean)
        : [];
      return `Every ${days.length ? days.join(", ") : "week"} at ${time}${tz}`;
    }
    if (type === "monthly") {
      return `Monthly on day ${recurrence.day} at ${time}${tz}`;
    }
    return `${uiKindLabel(type || "Scheduled")} at ${time}${tz}`;
  }

  function signedInProviders() {
    if (!state.models || !state.models.loaded || state.models.checkFailed) return [];
    return PROVIDERS.filter((provider) => isSignedIn(provider));
  }

  function setStatus(text) {
    st.status = text || "";
    renderView();
  }

  async function refreshRuns(taskId) {
    if (!taskId) return;
    if (st.runsLoading.has(taskId)) return;
    st.runsLoading.add(taskId);
    st.runsError.delete(taskId);
    try {
      const runs = await invokeCore("task_runs", { taskId: taskId });
      st.runs.set(taskId, Array.isArray(runs) ? runs : []);
    } catch (error) {
      st.runsError.set(taskId, formatError(error));
    } finally {
      st.runsLoading.delete(taskId);
      if (state.activeTab === "scheduled" && !st.formOpen) renderView();
    }
  }

  async function refresh() {
    st.loading = true;
    st.error = "";
    st.projectsLoading = true;
    st.projectsError = "";
    renderView();
    try {
      const tasks = await invokeCore("task_list", {});
      st.items = Array.isArray(tasks) ? tasks : [];
      st.loaded = true;
      st.projects = null;
      try {
        const projects = await invokeCore("project_list", {});
        st.projects = Array.isArray(projects) ? projects : [];
      } catch (error) {
        st.projectsError = formatError(error);
      }
    } catch (error) {
      st.error = formatError(error);
      if (!st.items) st.items = [];
      st.loaded = true;
    } finally {
      st.loading = false;
      st.projectsLoading = false;
      if (st.pendingOpenId) {
        const pending = st.pendingOpenId;
        st.pendingOpenId = null;
        const task = (st.items || []).find((item) => item && item.id === pending);
        if (task) openTaskForm(task);
      }
      renderView();
      if (Array.isArray(st.items)) {
        for (const task of st.items) {
          if (task && task.id) void refreshRuns(task.id);
        }
      }
    }
  }

  function openTaskForm(task) {
    st.formOpen = true;
    st.formError = "";
    st.formErrorField = "";
    if (task) {
      st.editingId = task.id;
      const schedule = task.schedule || {};
      const recurrence = schedule.recurrence || {};
      st.savedModel =
        task.provider && task.model ? { provider: task.provider, model: task.model } : null;
      st.draft = {
        title: task.title || "",
        prompt: task.prompt || "",
        project_id: task.project_id || "",
        provider: task.provider || "",
        model: task.model || "",
        recurrenceType: recurrence.type || "daily",
        onceDate: recurrence.date || nextOnceDate(normalizeTime24(schedule.time) === "—" ? "09:00" : normalizeTime24(schedule.time), schedule.time_zone || defaultTimeZone()),
        weeklyDays: new Set(
          Array.isArray(recurrence.days)
            ? recurrence.days.map((day) => String(day || "").slice(0, 3)).filter((day) => WEEKDAYS.includes(day))
            : ["Mon"]
        ),
        monthlyDay: String(recurrence.day != null ? recurrence.day : 1),
        time: normalizeTime24(schedule.time) === "—" ? "09:00" : normalizeTime24(schedule.time),
        time_zone: schedule.time_zone || defaultTimeZone(),
        athletes: new Set(
          (Array.isArray(task.athlete_ids) ? task.athlete_ids : []).filter(
            (id) => typeof id === "number"
          )
        ),
        enabled: task.enabled !== false
      };
    } else {
      st.editingId = null;
      st.savedModel = null;
      st.draft = defaultDraft();
    }
    renderView();
    const titleInput = $("task-title");
    if (titleInput) titleInput.focus();
  }

  function closeForm() {
    destroyFormState();
    st.formOpen = false;
    st.editingId = null;
    st.formError = "";
    st.formErrorField = "";
    st.draft = null;
    st.savedModel = null;
    renderView();
  }

  function openTask(id) {
    if (!id) return;
    if (!st.initialized) init();
    st.pendingOpenId = id;
    if (st.loaded && Array.isArray(st.items)) {
      const task = st.items.find((item) => item && item.id === id);
      if (task) {
        st.pendingOpenId = null;
        openTaskForm(task);
      } else {
        void refresh();
      }
    }
  }

  function recurrenceForDraft(draft) {
    switch (draft.recurrenceType) {
      case "once":
        return { type: "once", date: draft.onceDate };
      case "daily":
        return { type: "daily" };
      case "weekdays":
        return { type: "weekdays" };
      case "weekly": {
        const days = WEEKDAYS.filter((day) => draft.weeklyDays.has(day));
        return { type: "weekly", days };
      }
      case "monthly":
        return { type: "monthly", day: Number(draft.monthlyDay) };
      default:
        return { type: "daily" };
    }
  }

  function validateDraft(draft) {
    if (!draft.title.trim()) return { field: "task-title", message: "Enter a task title." };
    if (!draft.prompt.trim()) {
      return { field: "task-prompt", message: "Enter the prompt for the assistant." };
    }
    if (!draft.time || !/^\d{2}:\d{2}$/.test(draft.time)) {
      return { field: "task-time", message: "Choose a time." };
    }
    if (!draft.time_zone || !draft.time_zone.trim()) {
      return { field: "task-time-zone", message: "Choose a time zone." };
    }
    if (draft.recurrenceType === "once" && !draft.onceDate) {
      return { field: "task-once-date", message: "Choose a date." };
    }
    if (onceWallClockInPast(draft)) {
      return { field: "task-once-date", message: ONCE_PAST_MESSAGE };
    }
    if (draft.recurrenceType === "weekly" && draft.weeklyDays.size === 0) {
      return { field: "task-weekdays", message: "Choose at least one weekday." };
    }
    if (draft.recurrenceType === "monthly") {
      const day = Number(draft.monthlyDay);
      if (!Number.isInteger(day) || day < 1 || day > 31) {
        return { field: "task-monthly-day", message: "Monthly day must be between 1 and 31." };
      }
    }
    return null;
  }

  function updateOncePastUi() {
    const draft = st.draft;
    if (!draft) return;
    const past = onceWallClockInPast(draft);
    if (st.onceErrorEl) {
      if (past) {
        st.onceErrorEl.textContent = ONCE_PAST_MESSAGE;
        st.onceErrorEl.classList.remove("hidden");
      } else if (st.onceErrorEl.textContent === ONCE_PAST_MESSAGE) {
        st.onceErrorEl.textContent = "";
        st.onceErrorEl.classList.add("hidden");
      }
    }
    for (const control of [st.onceDateInput, st.timeInput]) {
      if (!control) continue;
      if (past) {
        control.setAttribute("aria-invalid", "true");
        control.setAttribute("aria-describedby", "task-once-date-error");
      } else {
        control.removeAttribute("aria-invalid");
        if (control.getAttribute("aria-describedby") === "task-once-date-error") {
          control.removeAttribute("aria-describedby");
        }
      }
    }
    if (st.saveBtn) st.saveBtn.disabled = Boolean(st.saving) || past;
  }

  function focusTaskField(fieldId) {
    if (!fieldId) return;
    let target = $(fieldId);
    if (target && fieldId === "task-weekdays") {
      const chip = target.querySelector(".chip");
      if (chip) target = chip;
    }
    if (target && typeof target.focus === "function") target.focus();
  }

  async function saveForm() {
    if (st.saving || !st.draft) return;
    const invalid = validateDraft(st.draft);
    if (invalid) {
      st.formError = invalid.message;
      st.formErrorField = invalid.field;
      renderView();
      focusTaskField(invalid.field);
      return;
    }
    const signedIns = signedInProviders();
    if (!signedIns.length) {
      st.formError = "Sign in to a model provider in Settings before saving a task.";
      st.formErrorField = "";
      renderView();
      return;
    }
    const provider = st.draft.provider || "";
    const model = st.draft.model || "";
    const providerSignedIn = provider ? signedIns.includes(provider) : false;
    if (provider && !providerSignedIn) {
      st.formError = "Sign in to a model provider in Settings before saving a task.";
      st.formErrorField = "";
      renderView();
      return;
    }
    const enabled = enabledModels();
    const key = provider && model ? modelKey(provider, model) : "";
    const enabledKeys = new Set(enabled.map((option) => modelKey(option.provider, option.id)));
    const savedSelection =
      providerSignedIn &&
      Boolean(st.savedModel) &&
      st.savedModel.provider === provider &&
      st.savedModel.model === model;
    if (!key || (!enabledKeys.has(key) && !savedSelection)) {
      st.formError = "Choose a model before saving.";
      st.formErrorField = "task-provider";
      renderView();
      focusTaskField("task-provider");
      return;
    }
    const input = {
      project_id: st.draft.project_id ? st.draft.project_id : null,
      title: st.draft.title.trim(),
      prompt: st.draft.prompt,
      provider,
      model,
      schedule: {
        recurrence: recurrenceForDraft(st.draft),
        time: st.draft.time,
        time_zone: st.draft.time_zone.trim()
      },
      athlete_ids: Array.from(st.draft.athletes || []),
      enabled: Boolean(st.draft.enabled)
    };
    st.saving = true;
    st.formError = "";
    st.formErrorField = "";
    renderView();
    try {
      const saved = await invokeCore("task_save", { id: st.editingId, input });
      if (saved && saved.id) {
        if (!Array.isArray(st.items)) st.items = [];
        let found = false;
        st.items = st.items.map((item) => {
          if (item && item.id === saved.id) {
            found = true;
            return saved;
          }
          return item;
        });
        if (!found) st.items.unshift(saved);
        destroyFormState();
        st.formOpen = false;
        st.editingId = null;
        st.draft = null;
        st.savedModel = null;
        st.status = "Scheduled task saved.";
        void refreshRuns(saved.id);
      }
    } catch (err) {
      st.formError = formatError(err);
      st.formErrorField = "";
    } finally {
      st.saving = false;
      renderView();
    }
  }

  async function toggleEnabled(task, enabled) {
    if (!task || !task.id) return;
    st.error = "";
    try {
      const updated = await invokeCore("task_set_enabled", { id: task.id, enabled });
      updateTaskLocal(updated);
      st.status = enabled ? "Task enabled." : "Task disabled.";
      renderView();
    } catch (error) {
      st.error = formatError(error);
      renderView();
    }
  }

  async function runNow(task) {
    if (!task || !task.id || st.runningNow.has(task.id)) return;
    st.runningNow.add(task.id);
    st.error = "";
    renderView();
    try {
      const run = await invokeCore("task_run_now", { id: task.id });
      if (run) prependRun(task.id, run);
      st.status = "Task run started.";
      const tasks = await invokeCore("task_list", {});
      if (Array.isArray(tasks)) st.items = tasks;
    } catch (error) {
      st.error = formatError(error);
    } finally {
      st.runningNow.delete(task.id);
      renderView();
      void refreshRuns(task.id);
    }
  }

  function focusTaskList() {
    const firstEdit = document.querySelector("#scheduled-view .task-card .task-edit-btn");
    if (firstEdit) {
      firstEdit.focus();
      return;
    }
    const newBtn = document.querySelector(".page-head .scheduled-actions .task-new-btn");
    if (newBtn) newBtn.focus();
  }

  async function deleteTask(task, opener) {
    if (!task || !task.id) return;
    const name = task.title || "Untitled task";
    const confirmed = await window.OpenPeaksDialog.confirm({
      title: `Delete scheduled task “${name}”?`,
      message:
        "Deleting this scheduled task removes its run history. Its chats are kept as normal chats.",
      confirmLabel: "Delete",
      danger: true,
      opener: opener || document.activeElement
    });
    if (!confirmed) return;
    st.error = "";
    try {
      await invokeCore("task_delete", { id: task.id });
      if (Array.isArray(st.items)) st.items = st.items.filter((item) => item && item.id !== task.id);
      st.runs.delete(task.id);
      if (st.formOpen && st.editingId === task.id) {
        destroyFormState();
        st.formOpen = false;
        st.editingId = null;
        st.draft = null;
        st.savedModel = null;
      }
      st.status = "Scheduled task deleted.";
      renderView();
      focusTaskList();
    } catch (error) {
      st.error = formatError(error);
      renderView();
    }
  }

  function updateTaskLocal(task) {
    if (!task || !task.id) return;
    if (!Array.isArray(st.items)) st.items = [];
    let found = false;
    st.items = st.items.map((item) => {
      if (item && item.id === task.id) {
        found = true;
        return task;
      }
      return item;
    });
    if (!found) st.items.unshift(task);
  }

  function prependRun(taskId, run) {
    if (!taskId || !run) return;
    const list = Array.isArray(st.runs.get(taskId)) ? st.runs.get(taskId).slice() : [];
    if (run.id && list.some((item) => item && item.id === run.id)) {
      st.runs.set(
        taskId,
        list.map((item) => (item && item.id === run.id ? run : item))
      );
    } else {
      list.unshift(run);
      list.sort((a, b) => {
        const ta = new Date((a && (a.started_at || a.scheduled_for)) || 0).getTime();
        const tb = new Date((b && (b.started_at || b.scheduled_for)) || 0).getTime();
        return tb - ta;
      });
      st.runs.set(taskId, list.slice(0, 10));
    }
  }

  function onTaskRun(payload) {
    if (!st.initialized || !payload) return;
    if (payload.task && payload.task.id) updateTaskLocal(payload.task);
    if (payload.run && payload.task && payload.task.id) {
      prependRun(payload.task.id, payload.run);
    }
    if (state.activeTab === "scheduled" && !st.formOpen) renderView();
  }

  function onStatusChanged() {
    if (!st.initialized) return;
    if (st.formOpen) {
      syncModelControl();
      updatePickerInPlace();
    }
  }

  function buildFormPanel() {
    destroyFormState();
    if (!st.draft) st.draft = defaultDraft();
    const draft = st.draft;
    const panel = h("section", { class: "panel task-form-panel", "aria-label": st.editingId ? "Edit scheduled task" : "New scheduled task" });
    panel.appendChild(
      h("div", { class: "section-head" }, h("h2", { text: st.editingId ? "Edit scheduled task" : "New scheduled task" }))
    );

    let errorEl = null;

    function clearFieldError() {
      st.formError = "";
      st.formErrorField = "";
      if (errorEl) errorEl.textContent = "";
      for (const node of panel.querySelectorAll(".field-error")) {
        node.textContent = "";
        node.classList.add("hidden");
      }
      for (const node of panel.querySelectorAll("[aria-invalid]")) {
        node.removeAttribute("aria-invalid");
      }
      for (const node of panel.querySelectorAll("[aria-describedby]")) {
        const described = node.getAttribute("aria-describedby");
        if (described && described.endsWith("-error")) node.removeAttribute("aria-describedby");
      }
      updateOncePastUi();
    }

    function fieldErrorNode(fieldId, errorId) {
      if (!st.formError || st.formErrorField !== fieldId) return null;
      return h("p", { class: "error field-error", id: errorId, role: "alert", text: st.formError });
    }

    const titleInvalid = Boolean(st.formError) && st.formErrorField === "task-title";
    const titleInput = h("input", {
      id: "task-title",
      type: "text",
      class: "task-control",
      value: draft.title,
      placeholder: "Task title",
      "aria-label": "Task title",
      maxlength: "200",
      "aria-invalid": titleInvalid ? "true" : null,
      "aria-describedby": titleInvalid ? "task-title-error" : null
    });
    titleInput.addEventListener("input", () => {
      draft.title = titleInput.value;
      clearFieldError();
    });
    panel.appendChild(
      h(
        "label",
        { class: "field", for: "task-title" },
        h("span", { class: "field-label", text: "Title" }),
        titleInput,
        fieldErrorNode("task-title", "task-title-error")
      )
    );

    const promptInvalid = Boolean(st.formError) && st.formErrorField === "task-prompt";
    const promptInput = h("textarea", {
      id: "task-prompt",
      rows: "4",
      placeholder: "What should the assistant do on each run?",
      "aria-label": "Task prompt",
      "aria-invalid": promptInvalid ? "true" : null,
      "aria-describedby": promptInvalid ? "task-prompt-error" : null
    });
    promptInput.value = draft.prompt;
    promptInput.addEventListener("input", () => {
      draft.prompt = promptInput.value;
      clearFieldError();
    });
    panel.appendChild(
      h(
        "label",
        { class: "field", for: "task-prompt" },
        h("span", { class: "field-label", text: "Prompt" }),
        promptInput,
        fieldErrorNode("task-prompt", "task-prompt-error")
      )
    );

    const grid = h("div", { class: "form-grid" });

    const projectSelect = h("select", { id: "task-project", class: "task-control", "aria-label": "Project" });
    projectSelect.appendChild(h("option", { value: "", text: "No project" }));
    const projects = Array.isArray(st.projects) ? st.projects : [];
    for (const project of projects) {
      if (!project) continue;
      projectSelect.appendChild(
        h("option", { value: project.id, text: project.name || "Untitled project" })
      );
    }
    projectSelect.value = draft.project_id || "";
    projectSelect.addEventListener("change", () => {
      draft.project_id = projectSelect.value;
    });
    grid.appendChild(
      h("label", { class: "field", for: "task-project" }, h("span", { class: "field-label", text: "Project" }), projectSelect)
    );

    const modelInvalid = Boolean(st.formError) && st.formErrorField === "task-provider";
    const modelSelect = h("select", {
      id: "task-provider",
      class: "task-control",
      "aria-label": "Model",
      "aria-invalid": modelInvalid ? "true" : null,
      "aria-describedby": modelInvalid ? "task-provider-error" : null
    });
    modelSelect.addEventListener("change", () => {
      const value = modelSelect.value;
      const slash = value.indexOf("/");
      if (slash <= 0) return;
      draft.provider = value.slice(0, slash);
      draft.model = value.slice(slash + 1);
      clearFieldError();
      syncModelControl();
    });
    const modelHintEl = h("span", { class: "hint hidden" });
    st.modelSelect = modelSelect;
    st.modelHint = modelHintEl;
    grid.appendChild(
      h(
        "label",
        { class: "field", for: "task-provider" },
        h("span", { class: "field-label", text: "Model" }),
        modelSelect,
        modelHintEl,
        fieldErrorNode("task-provider", "task-provider-error")
      )
    );
    panel.appendChild(grid);

    const settingsBtn = h("button", {
      class: "btn small hidden",
      type: "button",
      text: "Open Settings"
    });
    settingsBtn.addEventListener("click", () => {
      switchTab("settings");
      const tab = $("tab-settings");
      if (tab) tab.focus();
    });
    st.modelSettingsBtn = settingsBtn;
    panel.appendChild(settingsBtn);
    st.modelSig = "";
    syncModelControl();

    const athleteField = h("div", { class: "field" });
    athleteField.appendChild(h("span", { class: "field-label", text: "Athletes" }));
    const pickerEl = h("div");
    athleteField.appendChild(pickerEl);
    const athleteHintEl = h("p", { class: "hint", text: "" });
    athleteField.appendChild(athleteHintEl);
    panel.appendChild(athleteField);
    const athletes = taskAthleteOptions(Array.from(draft.athletes || []));
    st.pickerEl = pickerEl;
    st.pickerSig = athleteSig(athletes);
    st.athleteHintEl = athleteHintEl;
    st.picker = window.OpenPeaksAthletes.mount(pickerEl, {
      athletes,
      selected: Array.from(draft.athletes || []),
      maxChips: 3,
      label: "Task athletes",
      emptyText: "No athletes selected",
      onChange(ids) {
        draft.athletes = new Set(ids);
      }
    });
    updateAthleteHint();

    const scheduleField = h("div", { class: "field" });
    scheduleField.appendChild(h("span", { class: "field-label", text: "Schedule" }));

    const typeSelect = h("select", { id: "task-recurrence", class: "task-control" });
    const types = [
      ["daily", "Daily"],
      ["weekdays", "Weekdays (Mon–Fri)"],
      ["weekly", "Weekly"],
      ["monthly", "Monthly"],
      ["once", "Once"]
    ];
    for (const [value, label] of types) {
      typeSelect.appendChild(h("option", { value, text: label }));
    }
    typeSelect.value = draft.recurrenceType;
    const repeatField = h(
      "label",
      { class: "field", for: "task-recurrence" },
      h("span", { class: "field-label", text: "Repeat" }),
      typeSelect
    );

    const onceErrorText =
      st.formError && st.formErrorField === "task-once-date"
        ? st.formError
        : onceWallClockInPast(draft)
          ? ONCE_PAST_MESSAGE
          : "";
    const onceDateInput = h("input", {
      id: "task-once-date",
      type: "date",
      class: "task-control",
      value: draft.onceDate,
      "aria-invalid": onceErrorText ? "true" : null,
      "aria-describedby": onceErrorText ? "task-once-date-error" : null
    });
    onceDateInput.addEventListener("input", () => {
      draft.onceDate = onceDateInput.value;
      clearFieldError();
      queuePreview();
    });
    const onceErrorEl = h("p", {
      class: `error field-error${onceErrorText ? "" : " hidden"}`,
      id: "task-once-date-error",
      role: "alert",
      text: onceErrorText
    });
    st.onceErrorEl = onceErrorEl;
    st.onceDateInput = onceDateInput;
    const onceField = h(
      "label",
      { class: "field schedule-extra", for: "task-once-date" },
      h("span", { class: "field-label", text: "Date" }),
      onceDateInput,
      onceErrorEl
    );
    const weeklyField = h("div", { class: "field schedule-extra weekday-field" });
    weeklyField.appendChild(h("span", { class: "field-label", text: "Days" }));
    const weeklyInvalid = Boolean(st.formError) && st.formErrorField === "task-weekdays";
    const dayRow = h("div", {
      id: "task-weekdays",
      class: "chip-row weekday-row",
      role: "group",
      "aria-label": "Days of week",
      "aria-describedby": weeklyInvalid ? "task-weekdays-error" : null
    });
    for (const day of WEEKDAYS) {
      const active = draft.weeklyDays.has(day);
      const chip = h("button", {
        class: `chip${active ? " active" : ""}`,
        type: "button",
        text: day,
        "aria-pressed": active ? "true" : "false",
        dataset: { day }
      });
      chip.addEventListener("click", () => {
        const activeNow = !draft.weeklyDays.has(day);
        if (activeNow) draft.weeklyDays.add(day);
        else draft.weeklyDays.delete(day);
        chip.classList.toggle("active", activeNow);
        chip.setAttribute("aria-pressed", activeNow ? "true" : "false");
        clearFieldError();
        queuePreview();
      });
      dayRow.appendChild(chip);
    }
    weeklyField.appendChild(dayRow);
    const weekdaysError = fieldErrorNode("task-weekdays", "task-weekdays-error");
    if (weekdaysError) weeklyField.appendChild(weekdaysError);

    const monthlyInvalid = Boolean(st.formError) && st.formErrorField === "task-monthly-day";
    const monthlyDayInput = h("input", {
      id: "task-monthly-day",
      type: "number",
      class: "task-control",
      min: "1",
      max: "31",
      value: draft.monthlyDay,
      "aria-invalid": monthlyInvalid ? "true" : null,
      "aria-describedby": monthlyInvalid ? "task-monthly-day-error" : null
    });
    monthlyDayInput.addEventListener("input", () => {
      draft.monthlyDay = monthlyDayInput.value;
      clearFieldError();
      queuePreview();
    });
    const monthlyField = h(
      "label",
      { class: "field schedule-extra", for: "task-monthly-day" },
      h("span", { class: "field-label", text: "Day of month" }),
      monthlyDayInput,
      fieldErrorNode("task-monthly-day", "task-monthly-day-error")
    );

    const scheduleGrid = h("div", { class: "form-grid schedule-grid" });
    scheduleGrid.appendChild(repeatField);
    scheduleGrid.appendChild(onceField);
    scheduleGrid.appendChild(weeklyField);
    scheduleGrid.appendChild(monthlyField);

    const timeInvalid = Boolean(st.formError) && st.formErrorField === "task-time";
    const timeField = h("label", { class: "field", for: "task-time" });
    timeField.appendChild(h("span", { class: "field-label", text: "Time" }));
    const timeInput = h("input", {
      id: "task-time",
      type: "time",
      class: "task-control",
      value: draft.time,
      "aria-invalid": timeInvalid || onceErrorText ? "true" : null,
      "aria-describedby": timeInvalid
        ? "task-time-error"
        : onceErrorText
          ? "task-once-date-error"
          : null
    });
    timeInput.addEventListener("input", () => {
      draft.time = timeInput.value;
      clearFieldError();
      queuePreview();
    });
    st.timeInput = timeInput;
    timeField.appendChild(timeInput);
    const timeError = fieldErrorNode("task-time", "task-time-error");
    if (timeError) timeField.appendChild(timeError);
    scheduleGrid.appendChild(timeField);

    const tzInvalid = Boolean(st.formError) && st.formErrorField === "task-time-zone";
    const tzField = h("label", { class: "field", for: "task-time-zone" });
    tzField.appendChild(h("span", { class: "field-label", text: "Time zone" }));
    const tzInput = h("input", {
      id: "task-time-zone",
      type: "text",
      class: "task-control",
      value: draft.time_zone,
      placeholder: "Start typing Area/City",
      list: "task-time-zone-options",
      autocomplete: "off",
      spellcheck: "false",
      "aria-invalid": tzInvalid ? "true" : null,
      "aria-describedby": tzInvalid ? "task-time-zone-error" : null
    });
    const tzList = h("datalist", { id: "task-time-zone-options" });
    for (const zone of timeZoneChoices(draft.time_zone)) {
      tzList.appendChild(h("option", { value: zone }));
    }
    tzInput.addEventListener("input", () => {
      draft.time_zone = tzInput.value;
      clearFieldError();
      queuePreview();
    });
    st.tzInput = tzInput;
    tzField.appendChild(tzInput);
    tzField.appendChild(tzList);
    const tzError = fieldErrorNode("task-time-zone", "task-time-zone-error");
    if (tzError) tzField.appendChild(tzError);
    scheduleGrid.appendChild(tzField);

    scheduleField.appendChild(scheduleGrid);
    const previewEl = h("p", {
      class: "muted schedule-preview",
      role: "status",
      "aria-live": "polite",
      text: "Next run: …"
    });
    st.previewEl = previewEl;
    scheduleField.appendChild(previewEl);
    scheduleField.appendChild(
      h("p", {
        class: "hint schedule-hint",
        text: "Runs only while OpenPeaks Coach is open on this Mac. Scheduled runs never upload workouts."
      })
    );
    panel.appendChild(scheduleField);
    schedulePreviewNow();

    const updateVisibility = () => {
      const type = typeSelect.value;
      onceField.classList.toggle("hidden", type !== "once");
      weeklyField.classList.toggle("hidden", type !== "weekly");
      monthlyField.classList.toggle("hidden", type !== "monthly");
    };
    typeSelect.addEventListener("change", () => {
      const previous = draft.recurrenceType;
      draft.recurrenceType = typeSelect.value;
      if (draft.recurrenceType === "once" && previous !== "once") {
        if (!st.editingId || !draft.onceDate || onceWallClockInPast(draft)) {
          draft.onceDate = nextOnceDate(draft.time, draft.time_zone);
          if (st.onceDateInput) st.onceDateInput.value = draft.onceDate;
        }
      }
      updateVisibility();
      clearFieldError();
      queuePreview();
    });
    updateVisibility();

    const enabledLabel = h("label", { class: "field-check", for: "task-enabled" });
    const enabledInput = h("input", { id: "task-enabled", type: "checkbox" });
    enabledInput.checked = Boolean(draft.enabled);
    enabledInput.addEventListener("change", () => {
      draft.enabled = enabledInput.checked;
    });
    enabledLabel.appendChild(enabledInput);
    enabledLabel.appendChild(h("span", { text: "Enabled" }));
    panel.appendChild(enabledLabel);

    errorEl = h("p", {
      class: "error form-error",
      role: "alert",
      text: st.formError && !st.formErrorField ? st.formError : ""
    });
    panel.appendChild(errorEl);

    const actions = h("div", { class: "row compact" });
    const saveBtn = h("button", {
      class: "btn primary",
      type: "button",
      text: st.saving ? "Saving…" : "Save task",
      disabled: st.saving || onceWallClockInPast(draft)
    });
    saveBtn.addEventListener("click", () => void saveForm());
    const cancelBtn = h("button", { class: "btn", type: "button", text: "Cancel", disabled: st.saving });
    cancelBtn.addEventListener("click", closeForm);
    actions.appendChild(saveBtn);
    actions.appendChild(cancelBtn);
    panel.appendChild(actions);
    st.saveBtn = saveBtn;
    updateOncePastUi();

    return panel;
  }

  function runStatusBadge(status) {
    const classes = {
      running: "badge badge-est",
      succeeded: "badge badge-ok",
      failed: "badge badge-default",
      interrupted: "badge badge-muted"
    };
    return h("span", {
      class: classes[status] || "badge",
      text: uiKindLabel(status || "unknown")
    });
  }

  function buildRunList(task) {
    const wrap = h("div", { class: "task-runs" });
    wrap.appendChild(h("h3", { class: "task-runs-title", text: "Run history" }));
    const err = st.runsError.get(task.id);
    if (err) {
      wrap.appendChild(h("p", { class: "error", text: err }));
      return wrap;
    }
    const runs = st.runs.get(task.id);
    if (!Array.isArray(runs)) {
      wrap.appendChild(
        h("p", {
          class: "muted task-runs-empty",
          text: st.runsLoading.has(task.id) ? "Loading run history…" : "No runs yet."
        })
      );
      return wrap;
    }
    if (runs.length === 0) {
      wrap.appendChild(h("p", { class: "muted task-runs-empty", text: "No runs yet." }));
      return wrap;
    }
    const sorted = runs
      .slice()
      .sort((a, b) => {
        const ta = new Date((a && (a.started_at || a.scheduled_for)) || 0).getTime();
        const tb = new Date((b && (b.started_at || b.scheduled_for)) || 0).getTime();
        return tb - ta;
      })
      .slice(0, 10);
    const list = h("div", { class: "task-run-list" });
    for (const run of sorted) {
      if (!run) continue;
      const row = h("div", { class: "task-run-row" });
      const main = h("div", { class: "task-run-main" });
      const top = h("div", { class: "task-run-top" });
      top.appendChild(runStatusBadge(run.status));
      top.appendChild(
        h("span", {
          class: "muted task-run-time",
          text: `Started ${uiFormatDateTime(run.started_at)}`
        })
      );
      if (run.finished_at) {
        top.appendChild(
          h("span", {
            class: "muted task-run-time",
            text: `Finished ${uiFormatDateTime(run.finished_at)}`
          })
        );
      }
      main.appendChild(top);
      if (run.error) {
        main.appendChild(h("p", { class: "error task-run-error", text: run.error }));
      }
      row.appendChild(main);
      if (run.conversation_id) {
        const openBtn = h("button", { class: "btn small", type: "button", text: "Open chat" });
        openBtn.addEventListener("click", () => {
          if (window.OpenPeaksChat) void window.OpenPeaksChat.openConversation(run.conversation_id);
          switchTab("chat");
        });
        row.appendChild(openBtn);
      }
      list.appendChild(row);
    }
    wrap.appendChild(list);
    return wrap;
  }

  function buildTaskCard(task) {
    const card = h("article", { class: "task-card", dataset: { taskId: task.id } });
    const head = h("div", { class: "task-card-head" });
    const titleWrap = h("div", { class: "task-card-title-wrap" });
    titleWrap.appendChild(h("h3", { class: "task-card-title", text: task.title || "Untitled task" }));
    titleWrap.appendChild(
      h("p", { class: "muted task-card-schedule", text: describeSchedule(task.schedule) })
    );
    head.appendChild(titleWrap);
    if (!task.enabled) {
      const badges = h("div", { class: "row compact" });
      badges.appendChild(h("span", { class: "badge badge-muted", text: "Disabled" }));
      head.appendChild(badges);
    }
    card.appendChild(head);

    if (task.next_run_at) {
      const tz = task.schedule && task.schedule.time_zone ? task.schedule.time_zone : "";
      card.appendChild(
        h("p", {
          class: "muted task-next-run",
          text: `Next run: ${formatNextRunWithZone(task.next_run_at, tz)}`
        })
      );
    }

    const metaParts = [];
    if (task.project_id) {
      const projects = Array.isArray(st.projects) ? st.projects : [];
      const project = projects.find((item) => item && item.id === task.project_id);
      if (project && project.name) metaParts.push(project.name);
    }
    const athleteIds = Array.isArray(task.athlete_ids) ? task.athlete_ids : [];
    if (athleteIds.length) {
      const names = taskAthleteOptions(athleteIds).map((athlete) => athlete.display_name);
      if (names.length) metaParts.push(names.join(", "));
    }
    if (task.provider && task.model) metaParts.push(modelLabel(task.provider, task.model));
    if (metaParts.length) {
      card.appendChild(h("p", { class: "muted task-card-meta", text: metaParts.join(" · ") }));
    }

    const controls = h("div", { class: "row task-controls" });
    const toggleLabel = h("label", { class: "field-check task-toggle" });
    const toggle = h("input", { type: "checkbox", "aria-label": `Enable ${task.title || "task"}` });
    toggle.checked = Boolean(task.enabled);
    toggle.addEventListener("change", () => void toggleEnabled(task, toggle.checked));
    toggleLabel.appendChild(toggle);
    toggleLabel.appendChild(h("span", { text: "Enabled" }));
    controls.appendChild(toggleLabel);

    const runBtn = h("button", {
      class: "btn small",
      type: "button",
      text: st.runningNow.has(task.id) ? "Running…" : "Run now",
      disabled: st.runningNow.has(task.id)
    });
    runBtn.addEventListener("click", () => void runNow(task));
    const editBtn = h("button", { class: "btn small task-edit-btn", type: "button", text: "Edit" });
    editBtn.addEventListener("click", () => openTaskForm(task));
    const deleteBtn = h("button", { class: "btn small", type: "button", text: "Delete" });
    deleteBtn.addEventListener("click", () => void deleteTask(task, deleteBtn));
    controls.appendChild(runBtn);
    controls.appendChild(editBtn);
    controls.appendChild(deleteBtn);
    card.appendChild(controls);

    card.appendChild(buildRunList(task));
    return card;
  }

  function renderView() {
    ensureActionGroup();
    const root = $("scheduled-view");
    if (!root) return;
    const frag = document.createDocumentFragment();

    if (st.status || st.error || st.projectsError) {
      const notes = h("div", { class: "view-notes" });
      if (st.status) notes.appendChild(h("p", { class: "muted", role: "status", text: st.status }));
      if (st.error) notes.appendChild(h("p", { class: "error", role: "alert", text: st.error }));
      if (st.projectsError) {
        notes.appendChild(
          h("p", { class: "error", text: `Projects could not be loaded: ${st.projectsError}` })
        );
      }
      frag.appendChild(notes);
    }

    if (st.formOpen) frag.appendChild(buildFormPanel());

    if (st.loading && !st.items) {
      frag.appendChild(
        h("section", { class: "panel" }, h("p", { class: "muted empty-state", text: "Loading scheduled tasks…" }))
      );
      root.replaceChildren(frag);
      return;
    }
    if (st.error && (!st.items || st.items.length === 0)) {
      const retry = h("button", { class: "btn small", type: "button", text: "Try again" });
      retry.addEventListener("click", () => void refresh());
      frag.appendChild(
        h("section", { class: "panel" }, h("p", { class: "error", text: st.error }), retry)
      );
      root.replaceChildren(frag);
      return;
    }

    const listPanel = h("section", { class: "panel", "aria-label": "Task list" });
    if (!Array.isArray(st.items) || st.items.length === 0) {
      listPanel.appendChild(
        h("p", {
          class: "muted empty-state",
          text: "No scheduled tasks yet. Create one to run a prompt on a schedule."
        })
      );
    } else {
      const list = h("div", { class: "task-list" });
      for (const task of st.items) {
        if (task) list.appendChild(buildTaskCard(task));
      }
      listPanel.appendChild(list);
    }
    frag.appendChild(listPanel);
    root.replaceChildren(frag);
  }

  function render() {
    if (!st.initialized) init();
    if (!st.loading) {
      void refresh();
      return;
    }
    renderView();
  }

  window.OpenPeaksScheduled = {
    init,
    render,
    openTask,
    describeSchedule,
    onTaskRun,
    onStatusChanged
  };
})();
