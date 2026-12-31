"use strict";

(function () {
  const MAX_BUFFERED_EVENTS = 500;
  const SELECTION_PREFIX = "openpeaks.chat.athletes.";
  const DRAFT_PREFIX = "openpeaks.chat.draft.";
  const APPROVAL_MOVED_PREFIX = "openpeaks.approval.moved.";
  const APPROVAL_BUILDER_UPLOADED_PREFIX = "openpeaks.approval.builderUploaded.";
  const READ_TOOL_NAMES = [
    "list_athletes",
    "get_athlete_zones",
    "get_athlete_context",
    "get_athlete",
    "get_workouts",
    "get_workout",
    "query_metrics"
  ];
  const TARGETLESS_DEFAULT_WARNING = "Default easy range, set at upload";
  const CHAT_STARTERS = [
    "How did my athletes train last week?",
    "Build a 60-minute endurance ride",
    "Chart an athlete's 20-minute power bests",
    "Weekly review: planned vs done"
  ];
  const SPORT_LABELS = {
    bike: "Bike",
    run: "Run",
    swim: "Swim",
    mtb: "MTB",
    rowing: "Rowing",
    walk: "Walk",
    x_train: "Cross training",
    xc_ski: "XC ski",
    other: "Other"
  };
  let toolRowsSeq = 0;

  const st = {
    initialized: false,
    listenerInstalled: false,
    epoch: 0,
    conversationId: null,
    detail: null,
    messages: [],
    approvals: [],
    artifacts: [],
    projectContextId: null,
    projects: [],
    projectsLoaded: false,
    projectsError: "",
    selectedAthletes: new Set(),
    picker: null,
    pickerContainer: null,
    pickerSig: "",
    pickerEmptyText: "",
    pickerProjectKey: "",
    pickerSelectedSig: null,
    loadingDetail: false,
    model: null,
    sending: false,
    pending: null,
    run: freshRun(),
    live: null,
    toolClock: null,
    autoOpenedArtifact: false,
    athleteContext: new Map(),
    approvalTargets: new Map(),
    dayInfo: new Map(),
    toolActivityOpen: new Map(),
    cancelledRunDurations: new Map(),
    openArtifactByChat: new Map(),
    runningChats: new Set(),
    banner: { text: "", retryKind: null, retryId: null },
    lastAttempt: null,
    dictation: { recording: false, transcribing: false, busy: false, status: "", error: false },
    approvalBusy: new Set(),
    approvalErrors: new Map(),
    approvalDecided: new Map(),
    deleteBusy: false,
    renameBusy: false,
    menuConversationId: null,
    renamingId: null,
    saveStatus: "",
    saveStatusTimer: null,
    conversations: [],
    conversationsLoading: false,
    conversationsError: "",
    listSeq: 0,
    detailSeq: 0,
    sidebarRendered: false,
    buffer: []
  };

  function freshRun() {
    return { active: false, runId: null, conversationId: null, athleteIds: [] };
  }

  function $(id) {
    return document.getElementById(id);
  }

  function readStorage(key) {
    try {
      return window.localStorage.getItem(key);
    } catch (error) {
      return null;
    }
  }

  function writeStorage(key, value) {
    try {
      if (value == null) window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, value);
    } catch (error) {
      // Storage is a convenience; the chat still works without it.
    }
  }

  function readJson(key, fallback) {
    const raw = readStorage(key);
    if (raw == null) return fallback;
    try {
      return JSON.parse(raw);
    } catch (error) {
      return fallback;
    }
  }

  function newChatKey(projectId) {
    return projectId ? `new.${projectId}` : "new.standalone";
  }

  function chatKey() {
    if (st.conversationId) return st.conversationId;
    return newChatKey(currentProjectId());
  }

  function pruneDeletedProjectNewChatKeys(previous, next) {
    const remaining = new Set();
    for (const project of next || []) if (project && project.id) remaining.add(project.id);
    for (const project of previous || []) {
      if (!project || !project.id || remaining.has(project.id)) continue;
      const key = newChatKey(project.id);
      writeStorage(SELECTION_PREFIX + key, null);
      writeStorage(DRAFT_PREFIX + key, null);
    }
  }

  function athleteName(id) {
    return knownAthleteName(id) || `Athlete ${id}`;
  }

  function knownAthleteName(id) {
    if (id === undefined || id === null) return "";
    const numeric = Number(id);
    const roster = state && state.tp && Array.isArray(state.tp.athletes) ? state.tp.athletes : [];
    const found = roster.find((athlete) => athlete && Number(athlete.id) === numeric);
    if (found && found.display_name) return found.display_name;
    for (const project of st.projects || []) {
      if (!project || !Array.isArray(project.athletes)) continue;
      const member = project.athletes.find((athlete) => athlete && Number(athlete.athlete_id) === numeric);
      if (member && member.display_name) return member.display_name;
    }
    return "";
  }

  function rosterAthletes() {
    const roster = state && state.tp && Array.isArray(state.tp.athletes) ? state.tp.athletes : [];
    const seen = new Set();
    const list = [];
    for (const athlete of roster) {
      if (!athlete || athlete.id === undefined || athlete.id === null) continue;
      const id = Number(athlete.id);
      if (!Number.isFinite(id) || seen.has(id)) continue;
      seen.add(id);
      list.push({ id, display_name: athlete.display_name || `Athlete ${id}` });
    }
    return list;
  }

  function projectAthleteIds() {
    const projectId = currentProjectId();
    if (!projectId) return [];
    const project = st.projects.find((item) => item && item.id === projectId);
    if (!project || !Array.isArray(project.athletes)) return [];
    const ids = [];
    for (const athlete of project.athletes) {
      if (!athlete || athlete.athlete_id === undefined || athlete.athlete_id === null) continue;
      const id = Number(athlete.athlete_id);
      if (Number.isFinite(id) && !ids.includes(id)) ids.push(id);
    }
    return ids;
  }

  function chatEmptyText() {
    const count = projectAthleteIds().length;
    if (currentProjectId() && count > 0) return `Project athletes (${count})`;
    return "No athlete selected";
  }

  function selectedSig() {
    return Array.from(st.selectedAthletes)
      .filter((id) => typeof id === "number" && Number.isFinite(id))
      .sort((a, b) => a - b)
      .join(",");
  }

  function persistSelection() {
    const ids = Array.from(st.selectedAthletes)
      .filter((id) => typeof id === "number" && Number.isFinite(id))
      .sort((a, b) => a - b);
    writeStorage(SELECTION_PREFIX + chatKey(), JSON.stringify(ids));
  }

  function restoreSelection(key) {
    const raw = readJson(SELECTION_PREFIX + key, []);
    const saved = Array.isArray(raw) ? raw.map(Number).filter((id) => Number.isFinite(id)) : [];
    const tp = state.tp || {};
    const canFilter = Boolean(tp.loaded && !tp.failed);
    const known = new Set(rosterAthletes().map((athlete) => athlete.id));
    const next = new Set();
    for (const id of saved) if (!canFilter || known.has(id)) next.add(id);
    st.selectedAthletes = next;
    st.pickerSelectedSig = null;
    if (canFilter && next.size !== saved.length) {
      const ids = Array.from(next).sort((a, b) => a - b);
      writeStorage(SELECTION_PREFIX + key, JSON.stringify(ids));
    }
  }

  function persistDraft() {
    const input = $("chat-input");
    if (!input) return;
    if (input.value) writeStorage(DRAFT_PREFIX + chatKey(), input.value);
    else writeStorage(DRAFT_PREFIX + chatKey(), null);
  }

  function restoreDraft(key) {
    setChatInputValue(readStorage(DRAFT_PREFIX + key) || "");
  }

  function clearDraftFor(key) {
    writeStorage(DRAFT_PREFIX + key, null);
  }

  function filterSelectedToRoster() {
    const tp = state.tp || {};
    if (!tp.loaded || tp.failed) return;
    const known = new Set(rosterAthletes().map((athlete) => athlete.id));
    let changed = false;
    for (const id of Array.from(st.selectedAthletes)) {
      if (!known.has(id)) {
        st.selectedAthletes.delete(id);
        changed = true;
      }
    }
    if (changed) {
      st.pickerSelectedSig = null;
      persistSelection();
    }
  }

  /* ---------- Markdown and message rendering ---------- */

  function appendMarkdown(container, text) {
    const value = text == null ? "" : String(text);
    const wrap = h("div", { class: "chat-markdown" });
    if (window.OpenPeaksMarkdown && typeof window.OpenPeaksMarkdown.render === "function") {
      try {
        const host = document.createElement("div");
        const rendered = window.OpenPeaksMarkdown.render(host, value);
        if (typeof rendered === "string") {
          wrap.innerHTML = rendered;
          container.appendChild(wrap);
          return;
        }
        if (rendered && rendered.nodeType) {
          wrap.appendChild(rendered);
          container.appendChild(wrap);
          return;
        }
        if (host.childNodes.length) {
          container.appendChild(host);
          return;
        }
      } catch (error) {
        // Fall back to plain text below.
      }
    }
    wrap.classList.add("chat-plain");
    wrap.textContent = value;
    container.appendChild(wrap);
  }

  const METRIC_WORDS = {
    tss: "TSS",
    duration: "duration",
    distance: "distance",
    sessions: "sessions",
    duration_compliance: "duration compliance",
    fitness: "fitness",
    fatigue: "fatigue",
    form: "form"
  };

  function capitalizeText(text) {
    const value = String(text || "");
    return value ? value.charAt(0).toUpperCase() + value.slice(1) : value;
  }

  function metricPhrase(metric) {
    const value = String(metric || "");
    if (value.startsWith("completed_")) {
      const word = value.slice("completed_".length);
      return `Completed ${METRIC_WORDS[word] || humanize(word)}`;
    }
    if (value.startsWith("planned_")) {
      const word = value.slice("planned_".length);
      return `Planned ${METRIC_WORDS[word] || humanize(word)}`;
    }
    return capitalizeText(METRIC_WORDS[value] || humanize(value || "metrics"));
  }

  function parseDayUtc(day) {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(day || ""));
    if (!match) return null;
    return { y: Number(match[1]), m: Number(match[2]), d: Number(match[3]) };
  }

  function formatProposalDay(day) {
    if (!day) return "—";
    const parts = parseDayUtc(day);
    if (!parts) return uiFormatDateOnly(day);
    const date = new Date(parts.y, parts.m - 1, parts.d);
    if (Number.isNaN(date.getTime())) return String(day);
    const options = { weekday: "short", month: "short", day: "numeric" };
    if (parts.y !== new Date().getFullYear()) options.year = "numeric";
    try {
      return new Intl.DateTimeFormat(undefined, options).format(date);
    } catch (error) {
      return String(day);
    }
  }

  function shortDate(day) {
    const parts = parseDayUtc(day);
    if (!parts) return String(day || "");
    const date = new Date(parts.y, parts.m - 1, parts.d);
    if (Number.isNaN(date.getTime())) return String(day);
    const options = { month: "short", day: "numeric" };
    if (parts.y !== new Date().getFullYear()) options.year = "numeric";
    try {
      return new Intl.DateTimeFormat(undefined, options).format(date);
    } catch (error) {
      return String(day);
    }
  }

  function dateRangeText(start, end) {
    if (!start && !end) return "";
    if (!start) return shortDate(end);
    if (!end || start === end) return shortDate(start);
    return `${shortDate(start)}–${shortDate(end)}`;
  }

  function relativeDayText(day) {
    const parts = parseDayUtc(day);
    if (!parts) return "";
    const target = Date.UTC(parts.y, parts.m - 1, parts.d);
    const now = new Date();
    const today = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
    const diff = Math.round((target - today) / 86400000);
    if (diff === 0) return "today";
    if (diff === 1) return "tomorrow";
    if (diff === -1) return "yesterday";
    if (diff > 1) return `in ${diff} days`;
    return `${Math.abs(diff)} days ago`;
  }

  function formatClockTime(value) {
    if (!value) return "";
    const match = /^(\d{1,2}):(\d{2})(?::\d{2})?/.exec(String(value).trim());
    if (!match) return String(value);
    const hour = Number(match[1]);
    const minute = Number(match[2]);
    if (!Number.isFinite(hour) || !Number.isFinite(minute) || hour > 23 || minute > 59) {
      return String(value);
    }
    if (window.OpenPeaksTime && typeof window.OpenPeaksTime.formatClock === "function") {
      try {
        return window.OpenPeaksTime.formatClock(hour, minute);
      } catch (error) {
        // Fall through to the local formatter.
      }
    }
    try {
      return new Date(2000, 0, 1, hour, minute).toLocaleTimeString(undefined, {
        hour: "numeric",
        minute: "2-digit"
      });
    } catch (error) {
      return `${hour}:${String(minute).padStart(2, "0")}`;
    }
  }

  function sportLabel(sport) {
    const key = String(sport || "").toLowerCase();
    if (SPORT_LABELS[key]) return SPORT_LABELS[key];
    return capitalizeText(humanize(sport || ""));
  }

  function queryRangeText(range) {
    if (!range || typeof range !== "object") return "";
    if (range.type === "fixed") return dateRangeText(range.start, range.end);
    if (range.type === "last_days") return `last ${range.days} days`;
    if (range.type === "next_days") return `next ${range.days} days`;
    if (range.type === "last_weeks") return `last ${range.weeks} weeks`;
    return "";
  }

  function bucketPhrase(bucket) {
    if (bucket === "day") return "by day";
    if (bucket === "week") return "by week";
    if (bucket === "month") return "by month";
    if (bucket === "total") return "total";
    return bucket ? humanize(bucket) : "";
  }

  function athleteNamesFromIds(ids) {
    if (!Array.isArray(ids)) return "";
    const names = [];
    for (const id of ids) {
      const name = athleteName(id);
      if (name && !names.includes(name)) names.push(name);
    }
    return names.join(", ");
  }

  function queryMetricsText(input) {
    const query = input && typeof input === "object" ? input.query || {} : {};
    const parts = [];
    parts.push(metricPhrase(query.metric));
    const names = athleteNamesFromIds(query.athlete_ids);
    if (names) parts.push(names);
    const range = queryRangeText(query.range);
    if (range) parts.push(range);
    const bucket = bucketPhrase(query.bucket);
    if (bucket) parts.push(bucket);
    if (Array.isArray(query.disciplines) && query.disciplines.length) {
      parts.push(query.disciplines.map((discipline) => humanize(discipline)).join(", "));
    }
    return parts.filter(Boolean).join(" · ");
  }

  function queryDataSourcePhrase(query) {
    const source = query && typeof query === "object" ? query.source : "";
    if (source === "samples") {
      const disciplines = Array.isArray(query.disciplines) ? query.disciplines : [];
      if (disciplines.length === 1) {
        const noun =
          {
            bike: "ride",
            mtb: "ride",
            run: "run",
            swim: "swim",
            rowing: "row",
            walk: "walk",
            xc_ski: "ski"
          }[disciplines[0]] || "";
        if (noun) return `${noun} samples`;
      }
      return "workout samples";
    }
    if (source === "peaks") return "workout peaks";
    if (source === "zones") return "time in zones";
    if (source === "laps") return "lap data";
    if (source === "workouts") return "workout records";
    return "workout data";
  }

  function describeDataDoneText(input) {
    const names = athleteNamesFromIds(input.athlete_ids);
    const range = queryRangeText(input.range);
    const detail = [names, range].filter(Boolean).join(" · ");
    return `Checked available workout data${detail ? ` · ${detail}` : ""}`;
  }

  function queryDataDoneText(input) {
    const query = input && typeof input === "object" ? input.query || {} : {};
    const names = athleteNamesFromIds(query.athlete_ids);
    const base = `Read ${queryDataSourcePhrase(query)}`;
    return names ? `${base} · ${names}` : base;
  }

  function rosterToolNames(call) {
    const content = call && call.result && typeof call.result.content === "string" ? call.result.content : "";
    if (!content) return [];
    try {
      const parsed = JSON.parse(content);
      if (!Array.isArray(parsed)) return [];
      const names = [];
      for (const item of parsed) {
        if (typeof item === "string") {
          if (item.trim() && !names.includes(item.trim())) names.push(item.trim());
          continue;
        }
        if (!item || typeof item !== "object") continue;
        const name = item.display_name || item.name || (item.id != null ? `Athlete ${item.id}` : "");
        if (name && !names.includes(String(name))) names.push(String(name));
      }
      return names;
    } catch (error) {
      return [];
    }
  }

  function rosterToolSummary(call) {
    const names = rosterToolNames(call);
    if (!names.length) return { text: "Listed TrainingPeaks athletes", names: [] };
    if (names.length <= 3) {
      return { text: `Listed TrainingPeaks athletes: ${names.join(", ")}`, names };
    }
    return { text: `Listed ${names.length} athletes`, names };
  }

  function toolDoneText(nameOrCall) {
    const call = typeof nameOrCall === "string" ? { name: nameOrCall, input: {} } : nameOrCall || {};
    const name = call.name || "tool";
    const input = call.input && typeof call.input === "object" && !Array.isArray(call.input) ? call.input : {};
    if (name === "list_athletes") return rosterToolSummary(call).text;
    if (name === "get_athlete_zones") return `Read ${athleteName(input.athlete_id)}'s zones`;
    if (name === "get_athlete_context") return `Read ${athleteName(input.athlete_id)}'s settings`;
    if (name === "get_athlete") return `Read ${athleteName(input.athlete_id)}'s profile`;
    if (name === "get_workouts") {
      const range = dateRangeText(input.start, input.end);
      return `Read ${athleteName(input.athlete_id)}'s calendar${range ? ` · ${range}` : ""}`;
    }
    if (name === "get_workout") {
      return `Read workout${input.workout_id != null ? ` #${input.workout_id}` : ""} for ${athleteName(input.athlete_id)}`;
    }
    if (name === "query_metrics") return queryMetricsText(input);
    if (name === "describe_data") return describeDataDoneText(input);
    if (name === "query_data") return queryDataDoneText(input);
    if (name === "create_chart") return `Created chart${input.title ? ` · ${input.title}` : ""}`;
    if (name === "create_dashboard") return `Created dashboard${input.title ? ` · ${input.title}` : ""}`;
    if (name === "create_report") return `Created report${input.title ? ` · ${input.title}` : ""}`;
    if (name === "update_artifact") {
      let title = input.title;
      if (!title && input.artifact_id) {
        const found = st.artifacts.find((artifact) => artifact && artifact.id === input.artifact_id);
        if (found && found.title) title = found.title;
      }
      return `Updated artifact${title ? ` · ${title}` : ""}`;
    }
    if (name === "list_artifacts") return "Listed artifacts";
    if (name === "list_tasks") return "Listed scheduled tasks";
    if (name === "create_task") return `Scheduled task${input.title ? ` · ${input.title}` : ""}`;
    if (name === "propose_workout") {
      const dayText = formatProposalDay(input.day);
      return `Drafted workout · ${athleteName(input.athlete_id)}${dayText && dayText !== "—" ? ` · ${dayText}` : ""}`;
    }
    return humanize(name);
  }

  function toolFailureReason(call) {
    const content = call && call.result && typeof call.result.content === "string" ? call.result.content : "";
    const text = content.replace(/\s+/g, " ").trim();
    const name = call && call.name ? String(call.name) : "";
    if (
      /\b401\b|unauthori[sz]ed|sign[- ]?in (?:has )?expired|expired (?:sign[- ]?in|token|session)|session expired|token (?:has )?expired|sign in again|credential.*expired|not signed in/i.test(
        text
      )
    ) {
      return "sign-in expired";
    }
    if (
      /\b403\b|forbidden|not allowed|not permitted|access denied|\bno access\b|permission denied|missing (?:scope|permission)/i.test(
        text
      )
    ) {
      return "no access";
    }
    if (/\b429\b|rate[- ]?limit/i.test(text)) return "TrainingPeaks is rate limiting requests";
    const http = /returned HTTP (\d{3})/i.exec(text);
    if (http) {
      const status = Number(http[1]);
      if (status === 404) return "TrainingPeaks couldn't find it";
      if (status >= 500) return "TrainingPeaks is having trouble right now";
      return "TrainingPeaks rejected the request";
    }
    if (/network failure|timed out|timeout/i.test(text)) {
      return /timed out|timeout/i.test(text)
        ? "TrainingPeaks didn't respond in time"
        : "could not reach TrainingPeaks";
    }
    if (/unexpected response from|invalid json/i.test(text)) {
      return "TrainingPeaks returned an unexpected response";
    }
    if (/not found|is not in the TrainingPeaks roster|does not belong to this conversation/i.test(text)) {
      return "not found";
    }
    if (/not available during a scheduled run/i.test(text)) {
      return "not available in a scheduled task";
    }
    if (/No athlete data available|No accessible athletes|No completed workouts matched/i.test(text)) {
      return "no athlete data could be read";
    }
    if (
      /invalid configuration|invalid arguments|\bmust (?:be|contain|have)\b|\brequires (?:at least|1 to)\b|give either visuals|athlete_id is required|at most \d+ are allowed|is not attached to this conversation|cannot be empty|must be positive|must be finite|expression ended|missing closing|unterminated|unknown (?:column|function|source|tool)/i.test(
        text
      )
    ) {
      if (/^(?:create_chart|create_dashboard)$/.test(name)) return "invalid chart query";
      if (/^(?:create_report|update_artifact)$/.test(name)) return "invalid report or chart request";
      if (/^(?:query_data|describe_data|query_metrics)$/.test(name)) return "invalid query";
      return "invalid request";
    }
    return "something went wrong";
  }

  function toolFailureText(call) {
    const item = call || {};
    const name = item.name || "tool";
    const input = item.input && typeof item.input === "object" && !Array.isArray(item.input) ? item.input : {};
    const content = item.result && typeof item.result.content === "string" ? item.result.content : "";
    if (/cancelled by the coach|^\s*stopped after \d+ of \d+/i.test(content)) return "Stopped";
    const reason = toolFailureReason(item);
    const withReason = (base) => `${base}: ${reason}`;
    if (name === "get_athlete_zones") {
      const who = athleteName(input.athlete_id);
      if (reason === "no access") return `TrainingPeaks doesn't allow access to ${who}'s settings`;
      return withReason(`Could not read ${who}'s settings`);
    }
    if (name === "get_athlete_context") return withReason(`Could not read ${athleteName(input.athlete_id)}'s settings`);
    if (name === "get_athlete") return withReason(`Could not read ${athleteName(input.athlete_id)}'s profile`);
    if (name === "list_athletes") return withReason("Could not read the TrainingPeaks roster");
    if (name === "get_workouts") return withReason(`Could not read ${athleteName(input.athlete_id)}'s calendar`);
    if (name === "get_workout") {
      return withReason(
        `Could not read workout${input.workout_id != null ? ` #${input.workout_id}` : ""} for ${athleteName(input.athlete_id)}`
      );
    }
    if (name === "query_metrics") {
      const query = input.query && typeof input.query === "object" ? input.query : {};
      const names = athleteNamesFromIds(query.athlete_ids);
      return withReason(
        `Could not compute ${metricPhrase(query.metric)}${names ? ` for ${names}` : ""}`
      );
    }
    if (name === "describe_data") return withReason("Could not check available workout data");
    if (name === "query_data") {
      const query = input.query && typeof input.query === "object" ? input.query : {};
      const names = athleteNamesFromIds(query.athlete_ids);
      return withReason(
        `Could not read ${queryDataSourcePhrase(query)}${names ? ` for ${names}` : ""}`
      );
    }
    if (name === "list_artifacts") return withReason("Could not list artifacts");
    if (name === "list_tasks") return withReason("Could not list scheduled tasks");
    if (name === "create_chart") return withReason("Could not create the chart");
    if (name === "create_dashboard") return withReason("Could not create the dashboard");
    if (name === "create_report") return withReason("Could not create the report");
    if (name === "update_artifact") return withReason("Could not update the artifact");
    if (name === "create_task") return withReason("Could not create the scheduled task");
    if (name === "propose_workout") {
      return withReason(
        `Could not draft the workout${input.athlete_id != null ? ` for ${athleteName(input.athlete_id)}` : ""}`
      );
    }
    return withReason(`Could not run ${humanize(name)}`);
  }

  function toolRunLabel(call) {
    if (call && call.live) {
      const progress = call.live.progress ? String(call.live.progress).trim() : "";
      if (progress) return progress;
      const summary = call.live.summary ? String(call.live.summary).trim() : "";
      if (summary && !/^Failed:/.test(summary)) return summary;
      if (call.name && call.name !== "tool") return toolDoneText(call);
      return "";
    }
    return toolDoneText(call);
  }

  function toolPlainLabel(call) {
    const text = toolDoneText(call);
    const first = String(text || "").split(" · ")[0].trim();
    return first || humanize((call && call.name) || "Step");
  }

  function isCancelledToolCall(call) {
    const result = call && call.result;
    return Boolean(
      result &&
        typeof result.content === "string" &&
        /cancelled by the coach|\bstopped after \d+ of \d+\b/i.test(result.content)
    );
  }

  function isStoppedToolCall(call, cancelledReply, index, total) {
    if (!call) return false;
    if (isCancelledToolCall(call)) return true;
    if (!cancelledReply) return false;
    const result = call.result;
    if (!result) return true;
    if (result.is_error && index === total - 1) return true;
    return false;
  }

  function isSourceToolCall(call) {
    const name = call && call.name ? String(call.name) : "";
    return READ_TOOL_NAMES.includes(name);
  }

  function replyWasCancelled(item) {
    const messages = item && Array.isArray(item.messages) ? item.messages : [];
    for (const message of messages) {
      const blocks = message && Array.isArray(message.blocks) ? message.blocks : [];
      for (const block of blocks) {
        if (block && block.type === "text" && String(block.text || "").trim() === "Stopped by you.") {
          return true;
        }
      }
    }
    return false;
  }

  function completedStepCount(calls, cancelled) {
    let completed = 0;
    const list = Array.isArray(calls) ? calls : [];
    for (let index = 0; index < list.length; index += 1) {
      const call = list[index];
      if (!call || !call.result) continue;
      if (call.result.is_error) continue;
      if (isStoppedToolCall(call, cancelled, index, list.length)) continue;
      completed += 1;
    }
    return completed;
  }

  function toolActivityKey(item, calls) {
    for (const call of calls || []) {
      if (call && call.call_id) return `call:${call.call_id}`;
    }
    const messages = item && Array.isArray(item.messages) ? item.messages : [];
    for (const message of messages) {
      if (message && message.id) return `msg:${message.id}`;
    }
    return "";
  }

  function toolActivitySummaryText(calls, options) {
    const opts = options || {};
    const list = Array.isArray(calls) ? calls : [];
    const sourceCount = list.filter((call) => isSourceToolCall(call) && !isCancelledToolCall(call)).length;
    const stepCount = list.length;
    const parts = [];
    if (sourceCount > 0) parts.push(`Checked ${sourceCount} source${sourceCount === 1 ? "" : "s"}`);
    if (opts.cancelled) {
      parts.push(`Stopped after ${completedStepCount(list, true)} of ${stepCount} steps`);
    } else if (stepCount > sourceCount) {
      parts.push(`${stepCount} step${stepCount === 1 ? "" : "s"}`);
    }
    if (opts.durationSeconds != null) parts.push(`${opts.durationSeconds}s`);
    if (!parts.length) parts.push("Checked 0 sources");
    return parts.join(" · ");
  }

  function storedToolCall(callId) {
    if (!callId) return null;
    for (const message of st.messages) {
      const blocks = message && Array.isArray(message.blocks) ? message.blocks : [];
      for (const block of blocks) {
        if (block && block.type === "tool_call" && block.id === callId) return block;
      }
    }
    return null;
  }

  function toolCallState(call) {
    if (call && call.result) return call.result.is_error ? "failed" : "done";
    if (call && call.live) {
      if (call.live.state === "done") return call.live.ok ? "done" : "failed";
      return "running";
    }
    return "running";
  }

  function currentToolStep(calls) {
    for (let index = calls.length - 1; index >= 0; index -= 1) {
      const call = calls[index];
      if (toolCallState(call) === "running") return toolRunLabel(call);
    }
    return "Thinking…";
  }

  function elapsedSeconds() {
    const started = st.live && st.live.startedAt ? st.live.startedAt : 0;
    if (!started) return 0;
    return Math.max(0, Math.round((Date.now() - started) / 1000));
  }

  function knownRunDurationSeconds() {
    let started = st.live && st.live.startedAt ? st.live.startedAt : 0;
    if (!started && st.detail && st.detail.running && st.detail.started_at) {
      const parsed = Date.parse(st.detail.started_at);
      if (Number.isFinite(parsed) && parsed > 0) started = parsed;
    }
    if (!started) return null;
    const seconds = Math.max(1, Math.round((Date.now() - started) / 1000));
    return Number.isFinite(seconds) ? seconds : null;
  }

  function formatElapsedText() {
    return `${elapsedSeconds()}s`;
  }

  function startToolClock() {
    if (st.toolClock) return;
    st.toolClock = window.setInterval(() => {
      if (!st.run.active && !st.sending) {
        stopToolClock();
        return;
      }
      const text = formatElapsedText();
      const container = $("chat-messages");
      if (!container) return;
      for (const el of container.querySelectorAll(".chat-live-elapsed")) el.textContent = text;
    }, 1000);
  }

  function stopToolClock() {
    if (st.toolClock) {
      window.clearInterval(st.toolClock);
      st.toolClock = null;
    }
  }

  function findApprovalForCall(callId) {
    if (!callId) return null;
    return st.approvals.find((approval) => approval && approval.call_id === callId) || null;
  }

  function findApproval(id) {
    return st.approvals.find((approval) => approval && approval.id === id) || null;
  }

  function upsertApproval(approval) {
    if (!approval || !approval.id) return;
    const previous = findApproval(approval.id);
    syncApprovalMarkers(approval);
    let found = false;
    st.approvals = st.approvals.map((item) => {
      if (item && item.id === approval.id) {
        found = true;
        return approval;
      }
      return item;
    });
    if (!found) st.approvals.push(approval);
    if (st.detail && Array.isArray(st.detail.approvals)) {
      let detailFound = false;
      st.detail.approvals = st.detail.approvals.map((item) => {
        if (item && item.id === approval.id) {
          detailFound = true;
          return approval;
        }
        return item;
      });
      if (!detailFound) st.detail.approvals.push(approval);
    }
    syncApprovalDayInfo(previous, approval);
  }

  function localStepEstimateSeconds(step) {
    const est = step && step.estimated_duration;
    if (!est || typeof est !== "object") return null;
    const lo = Number(est.min);
    const hi = Number(est.max);
    if (!(lo >= 0) || !(hi >= lo)) return null;
    const mid = (lo + hi) / 2;
    return Number.isFinite(mid) && mid > 0 ? mid : null;
  }

  function stepSeconds(step) {
    if (!step) return 0;
    const value = Number(step.length_value) || 0;
    if (step.length_unit === "second" && value > 0) return value;
    const estimate = localStepEstimateSeconds(step);
    if (estimate) return estimate;
    return step.length_unit === "second" ? value : 0;
  }

  function draftTotalSeconds(draft) {
    if (!draft || !Array.isArray(draft.blocks)) return 0;
    let total = 0;
    for (const block of draft.blocks) {
      if (!block) continue;
      if (block.type === "repeat") {
        const reps = Math.max(0, Math.floor(Number(block.repetitions) || 0));
        const steps = Array.isArray(block.steps) ? block.steps : [];
        let inner = 0;
        for (const step of steps) inner += stepSeconds(step);
        total += inner * reps;
      } else {
        total += stepSeconds(block);
      }
    }
    return total;
  }

  function formatStepLength(step) {
    if (!step) return "";
    const value = Number(step.length_value) || 0;
    if (step.length_unit === "meter") {
      if (value > 0) return formatDistance(value);
      const est = localStepEstimateSeconds(step);
      return est ? `~${formatDuration(est)}` : "";
    }
    if (value > 0 && !step.open_duration) return formatDuration(value);
    const est = localStepEstimateSeconds(step);
    if (est) return `~${formatDuration(est)}`;
    return value > 0 ? formatDuration(value) : "";
  }

  function isRestLikeStep(step) {
    return Boolean(step) && ["rest", "warmUp", "coolDown"].includes(step.intensity_class);
  }

  function formatStepCadence(step) {
    const cadence = step && step.cadence;
    if (!cadence || typeof cadence !== "object") return "";
    const lo = Number(cadence.min);
    const hi = Number(cadence.max);
    if (!Number.isFinite(lo) || !Number.isFinite(hi) || lo <= 0 || hi <= 0) return "";
    const min = Math.round(lo);
    const max = Math.round(hi);
    return min === max ? `${min} rpm` : `${min}–${max} rpm`;
  }

  function stepDisplayName(step) {
    const fallback = humanize(step && step.intensity_class ? step.intensity_class : "Step");
    return step && step.name && String(step.name).trim() ? String(step.name).trim() : fallback;
  }

  function normalizeCardTargetText(text) {
    const value = text == null ? "" : String(text);
    return value
      .replace(/\s+%/g, "%")
      .replace(/%\s*(ftp|max\s+hr|threshold\s+hr|threshold\s+pace)\b/gi, (match, unit) => {
        const key = unit.toLowerCase().replace(/\s+/g, " ");
        if (key === "ftp") return "% FTP";
        if (key === "max hr") return "% Max HR";
        if (key === "threshold hr") return "% Threshold HR";
        return "% Threshold pace";
      })
      .replace(/%\s+([A-Za-z][A-Za-z0-9]*(?: [A-Za-z][A-Za-z0-9]*)*)/g, (match, unit) => `% ${unit}`)
      .replace(/\bWatts \(absolute\)/g, "W")
      .trim();
  }

  function athleteFtpWatts(athleteId) {
    if (athleteId === undefined || athleteId === null) return null;
    const entry = st.athleteContext.get(String(athleteId));
    if (!entry || entry.status !== "ok") return null;
    const ftp = Number(entry.ftpWatts);
    return Number.isFinite(ftp) && ftp > 0 ? ftp : null;
  }

  function withApprovalFtpWatts(text, athleteId) {
    const clean = normalizeCardTargetText(text);
    const ftp = athleteFtpWatts(athleteId);
    if (!ftp) return clean;
    const match = /^(\d+(?:\.\d+)?)(?:\s*[–-]\s*(\d+(?:\.\d+)?))?\s*%\s*FTP\b/.exec(clean);
    if (!match) return clean;
    const low = Math.round((Number(match[1]) * ftp) / 100);
    const high = Math.round((Number(match[2] != null ? match[2] : match[1]) * ftp) / 100);
    if (!Number.isFinite(low) || !Number.isFinite(high)) return clean;
    const watts = low === high ? `${low} W` : `${low}–${high} W`;
    const rest = clean.slice(match[0].length);
    if (!rest) return `${match[0]} · ${watts}`;
    if (/^\s*(?:\(|·)/.test(rest)) return `${match[0]} · ${watts}${rest}`;
    return `${clean} · ${watts}`;
  }

  function isTargetlessRestStep(step) {
    return isRestLikeStep(step) && !(step && step.target && typeof step.target === "object");
  }

  function draftHasTargetlessRestStep(draft) {
    if (!draft || !Array.isArray(draft.blocks)) return false;
    for (const block of draft.blocks) {
      if (!block) continue;
      if (block.type === "repeat") {
        for (const step of Array.isArray(block.steps) ? block.steps : []) {
          if (isTargetlessRestStep(step)) return true;
        }
      } else if (isTargetlessRestStep(block)) {
        return true;
      }
    }
    return false;
  }

  function draftStepAt(draft, blockIndex, stepIndex, isRepeat) {
    const blocks = draft && Array.isArray(draft.blocks) ? draft.blocks : [];
    const block = blocks[blockIndex];
    if (!block) return null;
    if (block.type === "repeat") {
      if (!isRepeat) return null;
      const steps = Array.isArray(block.steps) ? block.steps : [];
      return steps[stepIndex] || null;
    }
    return isRepeat ? null : block;
  }

  function findApprovalTargetStep(entry, blockIndex, stepIndex, isRepeat) {
    if (!entry || entry.status !== "ok") return null;
    const steps = Array.isArray(entry.steps) ? entry.steps : [];
    for (const item of steps) {
      if (!item || Number(item.block) !== blockIndex) continue;
      if (isRepeat) {
        if (Number(item.step) === stepIndex) return item;
      } else if (Number(item.step) === stepIndex || Number(item.step) === 0) {
        return item;
      }
    }
    if (!isRepeat) {
      const match = steps.find((item) => item && Number(item.block) === blockIndex);
      if (match) return match;
    }
    return null;
  }

  function targetlessDefaultDisplay(approval, step, context) {
    const draft = approval && approval.proposal ? approval.proposal.draft : null;
    const entry = approval ? st.approvalTargets.get(approval.id) : null;
    if (entry && entry.status !== "loading") {
      if (entry.status === "ok") {
        const item = findApprovalTargetStep(entry, context.blockIndex, context.stepIndex, context.isRepeat);
        if (item && typeof item.text === "string" && item.text.trim()) {
          return { text: `${normalizeCardTargetText(item.text.trim())} · default`, warning: false };
        }
      }
      return { text: TARGETLESS_DEFAULT_WARNING, warning: true };
    }
    const fallback = typeof timelineTargetText === "function" ? timelineTargetText(step, draft) : "";
    return { text: normalizeCardTargetText(fallback), warning: false };
  }

  function approvalTargetsFailed(approvalId) {
    if (!approvalId) return false;
    const entry = st.approvalTargets.get(approvalId);
    return Boolean(entry && entry.status === "error");
  }

  function refreshApprovalTargetsDom(approvalId) {
    const approval = findApproval(approvalId);
    if (!approval) return;
    const draft = approval.proposal && approval.proposal.draft;
    for (const card of document.querySelectorAll(".approval-card")) {
      if (card.dataset.approvalId !== approvalId) continue;
      for (const row of card.querySelectorAll(".approval-step-row")) {
        const blockIndex = Number(row.dataset.blockIndex);
        const stepIndex = Number(row.dataset.stepIndex);
        const isRepeat = row.dataset.isRepeat === "1";
        const step = draftStepAt(draft, blockIndex, stepIndex, isRepeat);
        if (!step) continue;
        const info = approvalStepTargetInfo(step, draft, { approval, blockIndex, stepIndex, isRepeat });
        const span = row.querySelector(".approval-step-target");
        if (!span) continue;
        if (span.textContent !== info.text) span.textContent = info.text;
        span.classList.toggle("approval-step-target-warning", info.warning);
      }
    }
    const dayKey = dayInfoKey(approval);
    const dayEntry = dayKey ? st.dayInfo.get(dayKey) : null;
    if (dayEntry) {
      for (const line of document.querySelectorAll(".approval-day-line")) {
        if (line.dataset.approvalId !== approvalId) continue;
        updateDayLineDom(line, approval, dayEntry);
      }
    }
  }

  function ensureApprovalTargets(approval) {
    if (!approval || !approval.id) return;
    if (st.approvalTargets.has(approval.id)) return;
    const draft = approval.proposal && approval.proposal.draft;
    if (!draftHasTargetlessRestStep(draft)) return;
    const entry = { status: "loading", steps: [] };
    st.approvalTargets.set(approval.id, entry);
    invokeCore("approval_targets", { approvalId: approval.id }).then(
      (data) => {
        entry.status = "ok";
        entry.steps = data && Array.isArray(data.steps) ? data.steps : [];
        refreshApprovalTargetsDom(approval.id);
      },
      () => {
        entry.status = "error";
        entry.steps = [];
        refreshApprovalTargetsDom(approval.id);
      }
    );
  }

  function approvalStepTargetInfo(step, draft, context) {
    const ctx = context || {};
    const approval = ctx.approval || null;
    const athleteId = approval && approval.proposal ? approval.proposal.athlete_id : null;
    const hasTarget = Boolean(step && step.target && typeof step.target === "object");
    if (!hasTarget && isRestLikeStep(step)) {
      const info = targetlessDefaultDisplay(approval, step, ctx);
      return { text: withApprovalFtpWatts(info.text, athleteId), warning: info.warning };
    }
    if (hasTarget || isRestLikeStep(step)) {
      const raw = typeof timelineTargetText === "function" ? timelineTargetText(step, draft) : "None";
      return { text: withApprovalFtpWatts(raw, athleteId), warning: false };
    }
    return { text: "No target", warning: true };
  }

  function approvalStepRow(step, draft, context) {
    const ctx = context || {};
    const hasTarget = Boolean(step && step.target && typeof step.target === "object");
    const targetlessRest = !hasTarget && isRestLikeStep(step);
    const row = h("div", {
      class: "approval-step-row",
      dataset: {
        blockIndex: ctx.blockIndex != null ? ctx.blockIndex : "",
        stepIndex: ctx.stepIndex != null ? ctx.stepIndex : "",
        isRepeat: ctx.isRepeat ? "1" : "0",
        targetless: targetlessRest ? "1" : "0"
      }
    });
    const sep = () => row.appendChild(h("span", { class: "approval-step-dot", "aria-hidden": "true", text: "·" }));
    row.appendChild(h("span", { class: "approval-step-name", text: stepDisplayName(step) }));
    const lengthText = formatStepLength(step);
    if (lengthText) {
      sep();
      row.appendChild(h("span", { class: "approval-step-length", text: lengthText }));
    }
    const targetInfo = approvalStepTargetInfo(step, draft, ctx);
    const targetText = targetInfo.text;
    const warning = targetInfo.warning;
    sep();
    row.appendChild(
      h("span", {
        class: `approval-step-target${warning ? " approval-step-target-warning" : ""}`,
        text: targetText
      })
    );
    const cadenceText = formatStepCadence(step);
    if (cadenceText) {
      sep();
      row.appendChild(h("span", { class: "approval-step-cadence", text: cadenceText }));
    }
    if (step && step.is_default_recovery) {
      row.appendChild(h("span", { class: "approval-step-tag", text: "Added by OpenPeaks" }));
    }
    return row;
  }

  function approvalStepSummary(draft, approval) {
    if (!draft || !Array.isArray(draft.blocks) || draft.blocks.length === 0) {
      return h("p", { class: "muted approval-steps-empty", text: "No steps." });
    }
    const list = h("div", { class: "approval-steps" });
    for (let blockIndex = 0; blockIndex < draft.blocks.length; blockIndex += 1) {
      const block = draft.blocks[blockIndex];
      if (!block) continue;
      if (block.type === "repeat") {
        const reps = Math.max(0, Math.floor(Number(block.repetitions) || 0));
        const steps = Array.isArray(block.steps) ? block.steps : [];
        const group = h("div", { class: "approval-repeat-group" });
        group.appendChild(h("p", { class: "approval-repeat-head", text: `${reps} × repeat` }));
        const rows = h("div", { class: "approval-repeat-steps" });
        for (let stepIndex = 0; stepIndex < steps.length; stepIndex += 1) {
          const step = steps[stepIndex];
          if (!step) continue;
          rows.appendChild(
            approvalStepRow(step, draft, { approval, blockIndex, stepIndex, isRepeat: true })
          );
        }
        group.appendChild(rows);
        list.appendChild(group);
      } else {
        list.appendChild(
          approvalStepRow(block, draft, { approval, blockIndex, stepIndex: 0, isRepeat: false })
        );
      }
    }
    return list;
  }

  function approvalMetaText(approval) {
    const proposal = (approval && approval.proposal) || {};
    const parts = [];
    if (proposal.athlete_name) parts.push(proposal.athlete_name);
    const dayText = formatProposalDay(proposal.day);
    if (dayText && dayText !== "—") parts.push(dayText);
    const relative = relativeDayText(proposal.day);
    if (relative) parts.push(relative);
    if (proposal.start_time) {
      const startTime = formatClockTime(proposal.start_time);
      if (startTime) parts.push(startTime);
    }
    if (proposal.athlete_id !== undefined && proposal.athlete_id !== null) {
      const context = st.athleteContext.get(String(proposal.athlete_id));
      if (context && context.status === "ok" && context.timeZone) parts.push(context.timeZone);
    }
    return parts.join(" · ");
  }

  function refreshApprovalMetas() {
    for (const card of document.querySelectorAll(".approval-card")) {
      const id = card.dataset.approvalId;
      const approval = id ? findApproval(id) : null;
      if (!approval) continue;
      const meta = card.querySelector(".approval-meta");
      if (meta) meta.textContent = approvalMetaText(approval);
    }
  }

  function ensureAthleteContext(athleteId) {
    if (athleteId === undefined || athleteId === null) return Promise.reject(new Error("No athlete"));
    const key = String(athleteId);
    const existing = st.athleteContext.get(key);
    if (existing && existing.status === "error") st.athleteContext.delete(key);
    else if (existing) return existing.promise || Promise.resolve(existing);
    const entry = { status: "loading", timeZone: "", zones: [], ftpWatts: null, promise: null };
    st.athleteContext.set(key, entry);
    entry.promise = invokeCore("athlete_context", { athleteId: Number(athleteId) }).then(
      (data) => {
        entry.status = "ok";
        entry.timeZone = data && typeof data.time_zone === "string" ? data.time_zone : "";
        entry.zones = data && Array.isArray(data.zones) ? data.zones : [];
        entry.ftpWatts =
          data && typeof data.ftp_watts === "number" && Number.isFinite(data.ftp_watts) && data.ftp_watts > 0
            ? data.ftp_watts
            : null;
        refreshApprovalMetas();
        for (const approval of st.approvals) {
          if (!approval || !approval.proposal) continue;
          if (Number(approval.proposal.athlete_id) === Number(athleteId)) {
            refreshApprovalTargetsDom(approval.id);
          }
        }
        return entry;
      },
      (error) => {
        entry.status = "error";
        throw error;
      }
    );
    return entry.promise;
  }

  function dayInfoKey(approval) {
    const proposal = (approval && approval.proposal) || {};
    if (proposal.athlete_id === undefined || proposal.athlete_id === null || !proposal.day) return "";
    return `${proposal.athlete_id}|${proposal.day}`;
  }

  function formatCalendarSession(session) {
    const title =
      session && session.title && String(session.title).trim()
        ? String(session.title).trim()
        : sportLabel(session && session.discipline ? session.discipline : "Session");
    const startTime = session && session.start_time ? formatClockTime(session.start_time) : "";
    if (startTime) return `${startTime} ${title}`;
    return title;
  }

  function otherPendingProposalCount(approval) {
    const key = dayInfoKey(approval);
    if (!key || !approval) return 0;
    let count = 0;
    for (const item of st.approvals) {
      if (!item || item.id === approval.id) continue;
      if ((item.status || "pending") !== "pending") continue;
      if (isApprovalUploadedFromBuilder(item)) continue;
      if (dayInfoKey(item) !== key) continue;
      count += 1;
    }
    return count;
  }

  function dayLineText(approval, baseText) {
    const others = otherPendingProposalCount(approval);
    const note = others
      ? `Also ${others} other pending proposal${others === 1 ? "" : "s"} for this day`
      : "";
    return [baseText, note].filter(Boolean).join(" · ");
  }

  function getDayInfoEntry(key) {
    let entry = st.dayInfo.get(key);
    if (!entry) {
      entry = { proposal: null, baseText: "", failed: false, checking: false, queued: false };
      st.dayInfo.set(key, entry);
    }
    return entry;
  }

  function markDayInfoStale(approval) {
    const key = dayInfoKey(approval);
    if (!key) return;
    const entry = getDayInfoEntry(key);
    if (!entry.proposal && approval && approval.proposal) entry.proposal = approval.proposal;
    entry.queued = true;
  }

  function approvalAffectsDayInfo(previous, next) {
    if (!next) return false;
    const nextStatus = next.status || "pending";
    if (!previous) return nextStatus === "pending";
    const prevStatus = previous.status || "pending";
    if (prevStatus === nextStatus) return false;
    const relevant = ["uploaded", "unknown", "failed", "rejected"];
    return relevant.includes(prevStatus) || relevant.includes(nextStatus);
  }

  function syncApprovalDayInfo(previous, next) {
    if (!approvalAffectsDayInfo(previous, next)) return;
    if (previous) markDayInfoStale(previous);
    markDayInfoStale(next);
  }

  function refreshDayLinesForKey(key) {
    if (!key) return;
    const entry = st.dayInfo.get(key);
    if (!entry) return;
    for (const line of document.querySelectorAll(".approval-day-line")) {
      if (line.dataset.dayKey !== key) continue;
      const approval = findApproval(line.dataset.approvalId);
      if (!approval) continue;
      updateDayLineDom(line, approval, entry);
    }
  }

  function updateDayLineDom(line, approval, entry) {
    if (!line || !approval || !entry) return;
    const textSpan = line.querySelector(".approval-day-text");
    if (!textSpan) return;
    let text;
    if (entry.baseText) text = dayLineText(approval, entry.baseText);
    else if (entry.failed) text = "Could not check this day";
    else if (entry.checking || entry.queued) text = "Checking this day…";
    else text = "";
    if (textSpan.textContent !== text) textSpan.textContent = text;
    const showRetry = (entry.failed || approvalTargetsFailed(approval.id)) && !entry.checking;
    let retry = line.querySelector(".approval-day-retry");
    if (showRetry && !retry) {
      retry = h("button", {
        class: "link-btn approval-day-retry",
        type: "button",
        text: "Check again"
      });
      retry.addEventListener("click", () => retryDayInfo(approval));
      line.appendChild(retry);
    } else if (!showRetry && retry) {
      retry.remove();
    }
  }

  function retryDayInfo(approval) {
    const current = findApproval(approval.id) || approval;
    const key = dayInfoKey(current);
    if (!key) return;
    const targetsEntry = st.approvalTargets.get(current.id);
    if (targetsEntry && targetsEntry.status === "error") {
      st.approvalTargets.delete(current.id);
      ensureApprovalTargets(current);
    }
    const entry = getDayInfoEntry(key);
    if (!entry.proposal && current.proposal) entry.proposal = current.proposal;
    if (entry.checking) {
      entry.queued = true;
      return;
    }
    startDayInfoCheck(key, entry);
  }

  function startDayInfoCheck(key, entry) {
    if (entry.checking) {
      entry.queued = true;
      return;
    }
    const proposal = entry.proposal;
    if (!proposal || proposal.athlete_id === undefined || proposal.athlete_id === null || !proposal.day) {
      return;
    }
    entry.checking = true;
    entry.queued = false;
    refreshDayLinesForKey(key);
    (async () => {
      let baseText = "";
      let failed = false;
      try {
        const context = await ensureAthleteContext(proposal.athlete_id);
        const sessions = await invokeCore("athlete_calendar", {
          athleteId: Number(proposal.athlete_id),
          start: proposal.day,
          end: proposal.day,
          athleteZones: context.zones || []
        });
        const list = Array.isArray(sessions) ? sessions : [];
        baseText = list.length
          ? `Already planned: ${list.map(formatCalendarSession).join(", ")}`
          : "Nothing else planned";
      } catch (error) {
        failed = true;
      }
      entry.checking = false;
      if (failed) {
        entry.failed = true;
      } else {
        entry.baseText = baseText;
        entry.failed = false;
      }
      refreshDayLinesForKey(key);
      if (entry.queued) {
        entry.queued = false;
        startDayInfoCheck(key, entry);
      }
    })();
  }

  function ensureDayInfo(approval, line, textSpan) {
    const key = dayInfoKey(approval);
    if (!key) return;
    const entry = getDayInfoEntry(key);
    if (!entry.proposal) entry.proposal = approval.proposal;
    if (!entry.checking && (entry.queued || (!entry.baseText && !entry.failed))) {
      startDayInfoCheck(key, entry);
    }
    updateDayLineDom(line, approval, entry);
  }

  function proposalTitle(draft) {
    if (draft && typeof draft.title === "string" && draft.title.trim()) return draft.title.trim();
    return "Untitled workout";
  }

  function approvalStatusBadge(status) {
    const labels = {
      pending: "Waiting for approval",
      uploading: "Uploading",
      uploaded: "Uploaded",
      rejected: "Rejected",
      failed: "Failed",
      unknown: "State unknown",
      moved: "Moved to Workout Builder",
      builder_uploaded: "Uploaded from Workout Builder"
    };
    const classes = {
      pending: "badge",
      uploading: "badge badge-est",
      uploaded: "badge badge-ok",
      rejected: "badge badge-muted",
      failed: "badge badge-default",
      unknown: "badge badge-default",
      moved: "badge badge-est",
      builder_uploaded: "badge badge-ok"
    };
    return h("span", {
      class: classes[status] || "badge",
      text: labels[status] || uiKindLabel(status || "pending")
    });
  }

  function isApprovalMoved(approval) {
    return Boolean(approval && approval.id && readStorage(APPROVAL_MOVED_PREFIX + approval.id) === "1");
  }

  function isApprovalUploadedFromBuilder(approval) {
    return Boolean(
      approval && approval.id && readStorage(APPROVAL_BUILDER_UPLOADED_PREFIX + approval.id) === "1"
    );
  }

  function clearApprovalMoved(approvalId) {
    if (!approvalId) return;
    writeStorage(APPROVAL_MOVED_PREFIX + approvalId, null);
  }

  function syncApprovalMarkers(approval) {
    if (!approval || !approval.id) return;
    const status = approval.status || "pending";
    if (status !== "pending") clearApprovalMoved(approval.id);
    if (status === "failed" || status === "rejected") {
      writeStorage(APPROVAL_BUILDER_UPLOADED_PREFIX + approval.id, null);
    }
  }

  async function editApprovalInBuilder(approval) {
    if (!approval) return;
    const proposal = approval.proposal || {};
    const app = window.OpenPeaksApp;
    if (!app || typeof app.openBuilderWithDraft !== "function") return;
    let placed = false;
    try {
      placed = await app.openBuilderWithDraft({
        athleteId: proposal.athlete_id,
        day: proposal.day,
        startTime: proposal.start_time || null,
        draft: proposal.draft || {},
        sourceApprovalId: approval.id
      });
    } catch (error) {
      st.approvalErrors.set(approval.id, formatError(error));
      renderMessages({ forceScroll: false });
      return;
    }
    if (!placed) return;
    writeStorage(APPROVAL_MOVED_PREFIX + approval.id, "1");
    st.approvalErrors.delete(approval.id);
    renderMessages({ forceScroll: false });
  }

  async function notifyApprovalUploadedFromBuilder(approvalId) {
    if (!approvalId) return;
    const id = String(approvalId);
    writeStorage(APPROVAL_BUILDER_UPLOADED_PREFIX + id, "1");
    st.approvalErrors.delete(id);
    const approval = findApproval(id);
    if (approval) renderMessages({ forceScroll: false });
    const conversationId = st.conversationId;
    if (!conversationId) return;
    const epoch = st.epoch;
    try {
      const detail = await invokeCore("conversation_detail", { id: conversationId });
      if (epoch !== st.epoch || st.conversationId !== conversationId) return;
      if (detail && detail.conversation) {
        updateConversationLocal(detail.conversation);
        if (st.detail) st.detail.conversation = detail.conversation;
        renderSidebar();
        renderHeader();
      }
      let changed = false;
      if (detail && Array.isArray(detail.approvals)) {
        for (const item of detail.approvals) {
          if (!item || !item.id) continue;
          upsertApproval(item);
          changed = true;
        }
      }
      if (changed) renderMessages({ forceScroll: false });
    } catch (error) {
      // The approval event still updates the card; keep the builder hint for when it arrives.
    }
  }

  function openApprovalDay(approval) {
    const proposal = (approval && approval.proposal) || {};
    const app = window.OpenPeaksApp;
    if (app && typeof app.openCalendarDay === "function") {
      app.openCalendarDay(proposal.athlete_id, proposal.day);
    }
  }

  function buildApprovalCard(approval) {
    const proposal = approval.proposal || {};
    const draft = proposal.draft || {};
    syncApprovalMarkers(approval);
    const baseStatus = approval.status || "pending";
    const builderHint =
      baseStatus === "uploaded" || baseStatus === "unknown"
        ? isApprovalUploadedFromBuilder(approval)
        : false;
    const moved = baseStatus === "pending" && isApprovalMoved(approval);
    const status =
      baseStatus === "uploaded" && builderHint ? "builder_uploaded" : moved ? "moved" : baseStatus;
    const cardClass = status === "builder_uploaded" ? "uploaded" : status;
    const title = proposalTitle(draft);
    const busy = st.approvalBusy.has(approval.id);
    const localError = st.approvalErrors.get(approval.id) || "";
    const dayKey = dayInfoKey(approval);
    const card = h("section", {
      class: `approval-card approval-${cardClass}`,
      dataset: {
        approvalId: approval.id,
        status,
        athleteId: proposal.athlete_id !== undefined && proposal.athlete_id !== null ? String(proposal.athlete_id) : "",
        dayKey
      },
      "aria-label": `Workout proposal: ${title}`
    });

    const head = h("div", { class: "approval-head" });
    head.appendChild(
      h(
        "div",
        { class: "approval-head-main" },
        h("h3", { class: "approval-title", text: title }),
        h("p", { class: "muted approval-meta", text: approvalMetaText(approval) })
      )
    );
    head.appendChild(approvalStatusBadge(status));
    card.appendChild(head);

    const showDayLine =
      Boolean(dayKey) &&
      status !== "uploaded" &&
      status !== "builder_uploaded" &&
      status !== "rejected" &&
      status !== "unknown";
    if (showDayLine) {
      const dayLine = h("p", { class: "muted approval-day-line" });
      dayLine.dataset.dayKey = dayKey;
      dayLine.dataset.approvalId = approval.id;
      const dayText = h("span", { class: "approval-day-text" });
      dayLine.appendChild(dayText);
      card.appendChild(dayLine);
      ensureDayInfo(approval, dayLine, dayText);
    } else if (proposal.athlete_id !== undefined && proposal.athlete_id !== null) {
      if (!st.athleteContext.has(String(proposal.athlete_id))) {
        ensureAthleteContext(proposal.athlete_id).catch(() => {});
      }
    }

    ensureApprovalTargets(approval);

    const total = draftTotalSeconds(draft);
    const summaryLine = h("p", { class: "approval-summary-line" });
    summaryLine.appendChild(h("span", { class: "badge badge-muted", text: formatDuration(total) }));
    if (draft.sport) summaryLine.appendChild(h("span", { class: "muted", text: sportLabel(draft.sport) }));
    card.appendChild(summaryLine);

    card.appendChild(approvalStepSummary(draft, approval));

    if (draft.description) {
      card.appendChild(h("p", { class: "approval-description", text: draft.description }));
    }
    if (status === "pending" || status === "moved" || status === "uploading" || status === "failed") {
      card.appendChild(
        h("p", { class: "muted approval-note", text: window.OpenPeaksApp.uploadWatermarkNotice })
      );
    }

    if (status === "uploaded" || status === "builder_uploaded") {
      const receipt = approval.receipt || {};
      const receiptTime = receipt.start_time ? formatClockTime(receipt.start_time) : "";
      const receiptText = receipt.workout_id
        ? `Uploaded as workout #${receipt.workout_id} — ${receipt.title || title} on ${formatProposalDay(receipt.day || proposal.day)}${receiptTime ? ` at ${receiptTime}` : ""}.`
        : status === "builder_uploaded"
          ? "Uploaded from Workout Builder."
          : "Uploaded to TrainingPeaks.";
      card.appendChild(h("p", { class: "approval-receipt ok-text", role: "status", text: receiptText }));
    } else if (status === "rejected") {
      card.appendChild(h("p", { class: "muted approval-note", text: "Rejected. Nothing was uploaded." }));
    } else if (status === "unknown") {
      const unknownText = builderHint
        ? "Upload state unknown — check that day in Plan & Calendar to see whether it reached TrainingPeaks. Upload from Workout Builder may not have completed."
        : "Upload state unknown — check that day in Plan & Calendar to see whether it reached TrainingPeaks.";
      card.appendChild(h("p", { class: "approval-warning", role: "status", text: unknownText }));
    } else if (status === "uploading") {
      const row = h("p", { class: "approval-uploading-status muted", role: "status" });
      row.appendChild(h("span", { class: "spinner", "aria-hidden": "true" }));
      row.appendChild(document.createTextNode("Uploading to TrainingPeaks…"));
      card.appendChild(row);
    } else if (status === "failed" && approval.error) {
      card.appendChild(h("p", { class: "error approval-error-text", text: approval.error }));
    }
    if (localError) {
      card.appendChild(h("p", { class: "error approval-error-text", role: "alert", text: localError }));
    }

    const actions = h("div", { class: "row compact approval-actions" });
    if (status === "moved") {
      const restoreBtn = h("button", {
        class: "btn small",
        type: "button",
        text: "Use original instead",
        disabled: busy
      });
      restoreBtn.addEventListener("click", () => {
        const current = findApproval(approval.id);
        if (current && (current.status || "pending") !== "pending") {
          clearApprovalMoved(approval.id);
          renderMessages({ forceScroll: false });
          return;
        }
        clearApprovalMoved(approval.id);
        st.approvalErrors.delete(approval.id);
        renderMessages({ forceScroll: false });
      });
      actions.appendChild(restoreBtn);
      const rejectBtn = h("button", {
        class: "btn small",
        type: "button",
        text: "Reject",
        disabled: busy
      });
      rejectBtn.addEventListener("click", () => void decideApproval(approval.id, false));
      actions.appendChild(rejectBtn);
    } else if (status === "pending" || status === "failed") {
      const approveBtn = h("button", {
        class: "btn primary small",
        type: "button",
        text: "Approve upload",
        disabled: busy
      });
      approveBtn.addEventListener("click", () => void decideApproval(approval.id, true));
      const rejectBtn = h("button", {
        class: "btn small",
        type: "button",
        text: "Reject",
        disabled: busy
      });
      rejectBtn.addEventListener("click", () => void decideApproval(approval.id, false));
      actions.appendChild(approveBtn);
      actions.appendChild(rejectBtn);
      if (status === "pending") {
        const editBtn = h("button", {
          class: "btn small",
          type: "button",
          text: "Edit in Workout Builder"
        });
        editBtn.addEventListener("click", () => void editApprovalInBuilder(approval));
        actions.appendChild(editBtn);
      }
    } else if (status === "unknown") {
      const openDayBtn = h("button", {
        class: "btn small",
        type: "button",
        text: "Open that day in Plan & Calendar"
      });
      openDayBtn.addEventListener("click", () => openApprovalDay(approval));
      actions.appendChild(openDayBtn);
    }
    if (actions.firstChild) card.appendChild(actions);
    return card;
  }

  async function decideApproval(id, approve) {
    if (!id || st.approvalBusy.has(id)) return;
    st.approvalBusy.add(id);
    st.approvalErrors.delete(id);
    renderMessages();
    try {
      const updated = await invokeCore("approval_decide", { id, approve });
      st.approvalDecided.set(id, updated);
      upsertApproval(updated);
      if (updated && (updated.status === "uploaded" || updated.status === "rejected")) {
        clearApprovalMoved(id);
      }
      if (updated && updated.status === "uploaded") {
        setSaveStatus("Workout uploaded to TrainingPeaks.");
      } else if (updated && updated.status === "rejected") {
        setSaveStatus("Workout proposal rejected.");
      }
    } catch (error) {
      st.approvalErrors.set(id, formatError(error));
    } finally {
      st.approvalBusy.delete(id);
      renderMessages();
    }
  }

  function messageTime(message) {
    if (!message || !message.created_at) return null;
    const time = Date.parse(message.created_at);
    return Number.isFinite(time) ? time : null;
  }

  function firstReplyTime(reply) {
    let earliest = null;
    for (const message of reply && Array.isArray(reply.messages) ? reply.messages : []) {
      const time = messageTime(message);
      if (time != null && (earliest == null || time < earliest)) earliest = time;
    }
    return earliest;
  }

  function artifactsInRange(start, end) {
    const out = [];
    for (const artifact of st.artifacts) {
      if (!artifact) continue;
      const time = Date.parse(artifact.created_at || "");
      if (!Number.isFinite(time)) continue;
      if (start != null && time < start) continue;
      if (end != null && time >= end) continue;
      out.push(artifact);
    }
    out.sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at));
    return out;
  }

  function buildTimeline() {
    const messages = st.messages
      .slice()
      .sort((a, b) => (Number(a && a.seq) || 0) - (Number(b && b.seq) || 0));
    const results = new Map();
    for (const message of messages) {
      const blocks = Array.isArray(message && message.blocks) ? message.blocks : [];
      for (const block of blocks) {
        if (block && block.type === "tool_result" && block.call_id) {
          results.set(block.call_id, {
            content: block.content == null ? "" : String(block.content),
            is_error: Boolean(block.is_error)
          });
        }
      }
    }
    const items = [];
    let reply = null;
    for (const message of messages) {
      if (!message) continue;
      const blocks = Array.isArray(message.blocks) ? message.blocks : [];
      if (message.role === "assistant") {
        if (!reply) {
          reply = { kind: "reply", messages: [], toolCalls: [], seenCalls: new Set(), durationSeconds: null, artifacts: [] };
          items.push(reply);
        }
        reply.messages.push(message);
        for (const block of blocks) {
          if (block && block.type === "tool_call" && block.id && !reply.seenCalls.has(block.id)) {
            reply.seenCalls.add(block.id);
            reply.toolCalls.push({
              call_id: block.id,
              name: block.name || "tool",
              input: block.input,
              result: results.get(block.id) || null
            });
          }
        }
        continue;
      }
      const toolResultOnly =
        blocks.length > 0 && blocks.every((block) => block && block.type === "tool_result");
      if (toolResultOnly) continue;
      const hasText = blocks.some((block) => block && block.type === "text" && block.text && String(block.text).trim());
      if (!hasText) continue;
      reply = null;
      items.push({ kind: "user", message });
    }
    for (const item of items) {
      if (item.kind !== "reply") continue;
      const cancelled = replyWasCancelled(item);
      item.cancelled = cancelled;
      item.durationSeconds = null;
      if (cancelled) continue;
      let totalMs = 0;
      let timed = false;
      for (let index = 0; index < item.messages.length; index += 1) {
        const message = item.messages[index];
        const blocks = Array.isArray(message.blocks) ? message.blocks : [];
        const calls = blocks.filter((block) => block && block.type === "tool_call" && block.id);
        if (!calls.length) continue;
        const start = messageTime(message);
        if (start == null) continue;
        const pos = messages.indexOf(message);
        let end = null;
        for (let next = pos + 1; next < messages.length; next += 1) {
          const candidate = messages[next];
          const nextBlocks = Array.isArray(candidate.blocks) ? candidate.blocks : [];
          if (nextBlocks.some((block) => block && block.type === "tool_result" && calls.some((call) => call.id === block.call_id))) {
            end = messageTime(candidate);
            break;
          }
          if (candidate.role === "assistant") break;
        }
        if (end != null && end >= start) {
          totalMs += end - start;
          timed = true;
        }
      }
      item.durationSeconds = timed ? Math.max(1, Math.round(totalMs / 1000)) : null;
    }
    const lastTimelineItem = items.length ? items[items.length - 1] : null;
    let lastCancelledReply = null;
    for (const item of items) {
      if (item.kind === "reply" && item.cancelled) lastCancelledReply = item;
    }
    const storedCancelledDuration =
      st.conversationId && st.cancelledRunDurations.has(st.conversationId)
        ? st.cancelledRunDurations.get(st.conversationId)
        : null;
    if (lastCancelledReply) {
      if (storedCancelledDuration != null) {
        lastCancelledReply.durationSeconds = storedCancelledDuration;
      } else if (lastCancelledReply === lastTimelineItem) {
        const known = knownRunDurationSeconds();
        if (known != null) lastCancelledReply.durationSeconds = known;
      }
    }
    for (let index = 0; index < items.length; index += 1) {
      const item = items[index];
      if (item.kind !== "reply") continue;
      let prevUser = null;
      for (let back = index - 1; back >= 0; back -= 1) {
        if (items[back].kind === "user") {
          prevUser = items[back].message;
          break;
        }
      }
      let nextUser = null;
      for (let ahead = index + 1; ahead < items.length; ahead += 1) {
        if (items[ahead].kind === "user") {
          nextUser = items[ahead].message;
          break;
        }
      }
      const start = prevUser ? messageTime(prevUser) : firstReplyTime(item);
      const end = nextUser ? messageTime(nextUser) : null;
      item.artifacts = artifactsInRange(start, end);
    }
    return items;
  }

  function buildToolActivity(calls, options) {
    const opts = options || {};
    if (opts.live) {
      const line = h("div", { class: "chat-tool-activity chat-tool-activity-live", role: "status" });
      line.appendChild(h("span", { class: "spinner", "aria-hidden": "true" }));
      line.appendChild(h("span", { class: "chat-tool-current", text: currentToolStep(calls) }));
      line.appendChild(h("span", { class: "chat-live-elapsed", text: formatElapsedText() }));
      return line;
    }
    const key = opts.key || "";
    const open = Boolean(key && st.toolActivityOpen.get(key));
    const wrap = h("div", { class: "chat-tool-activity" });
    const summaryText = toolActivitySummaryText(calls, {
      cancelled: Boolean(opts.cancelled),
      durationSeconds: opts.durationSeconds != null ? opts.durationSeconds : null
    });
    const listId = `chat-tool-rows-${++toolRowsSeq}`;
    const toggle = h("button", {
      class: "chat-tool-activity-toggle",
      type: "button",
      "aria-expanded": open ? "true" : "false",
      "aria-controls": listId,
      text: summaryText
    });
    const rows = h("div", { class: "chat-tool-rows", id: listId });
    rows.hidden = !open;
    toggle.addEventListener("click", () => {
      const next = toggle.getAttribute("aria-expanded") !== "true";
      toggle.setAttribute("aria-expanded", next ? "true" : "false");
      rows.hidden = !next;
      if (key) st.toolActivityOpen.set(key, next);
    });
    for (let index = 0; index < calls.length; index += 1) {
      const call = calls[index];
      const state = toolCallState(call);
      const stopped = isStoppedToolCall(call, Boolean(opts.cancelled), index, calls.length);
      const failed = state === "failed" && !stopped;
      const roster =
        state === "done" && call && call.name === "list_athletes"
          ? rosterToolSummary(call)
          : null;
      const longRoster = Boolean(roster && roster.names.length > 3);
      const row = h("div", {
        class: `chat-tool-row${failed ? " failed" : ""}${state === "running" ? " running" : ""}${stopped ? " stopped" : ""}${longRoster ? " has-names" : ""}`
      });
      const status = h("span", { class: "chat-tool-row-status", "aria-hidden": "true" });
      if (stopped) status.textContent = "–";
      else if (failed) status.appendChild(icon("close"));
      else if (state === "running") status.appendChild(h("span", { class: "spinner" }));
      else status.appendChild(icon("check"));
      row.appendChild(status);
      if (stopped) {
        row.appendChild(
          h("span", {
            class: "chat-tool-row-text",
            text: `${toolPlainLabel(call)} · stopped`
          })
        );
        rows.appendChild(row);
        continue;
      }
      let text;
      if (failed) text = toolFailureText(call);
      else if (state === "running") text = toolRunLabel(call);
      else text = toolDoneText(call);
      if (longRoster) {
        const namesId = `chat-tool-names-${++toolRowsSeq}`;
        const namesToggle = h("button", {
          class: "chat-tool-row-text chat-tool-names-toggle",
          type: "button",
          "aria-expanded": "false",
          "aria-controls": namesId,
          text: roster.text
        });
        const namesBlock = h("div", {
          class: "chat-tool-row-names",
          id: namesId,
          text: roster.names.join(", ")
        });
        namesBlock.hidden = true;
        namesToggle.addEventListener("click", () => {
          const next = namesToggle.getAttribute("aria-expanded") !== "true";
          namesToggle.setAttribute("aria-expanded", next ? "true" : "false");
          namesBlock.hidden = !next;
        });
        row.appendChild(namesToggle);
        row.appendChild(namesBlock);
      } else {
        row.appendChild(h("span", { class: "chat-tool-row-text", text }));
      }
      rows.appendChild(row);
    }
    wrap.appendChild(toggle);
    wrap.appendChild(rows);
    return wrap;
  }

  function artifactKindName(artifact) {
    const spec = artifact && artifact.spec ? artifact.spec : {};
    const kind = spec.kind || "";
    if (kind === "chart") return "Chart";
    if (kind === "dashboard" || kind === "athlete_dashboard") return "Dashboard";
    if (kind === "report") return "Report";
    return uiKindLabel(kind || "artifact");
  }

  function artifactAthleteNames(artifact) {
    const spec = artifact && artifact.spec ? artifact.spec : {};
    const visuals = spec.kind === "chart" ? [spec.visual] : Array.isArray(spec.visuals) ? spec.visuals : [];
    const ids = [];
    for (const visual of visuals) {
      if (!visual || !Array.isArray(visual.queries)) continue;
      for (const query of visual.queries) {
        if (!query || !Array.isArray(query.athlete_ids)) continue;
        for (const id of query.athlete_ids) if (!ids.includes(id)) ids.push(id);
      }
    }
    const names = [];
    for (const id of ids) {
      const name = knownAthleteName(id);
      if (name && !names.includes(name)) names.push(name);
    }
    return names;
  }

  function closeDockedArtifactPane() {
    const app = window.OpenPeaksApp;
    if (app && typeof app.closeArtifactPane === "function") {
      try {
        app.closeArtifactPane({ restoreFocus: false });
      } catch (error) {
        // Closing the pane is best-effort.
      }
      return;
    }
    if (typeof closeArtifactPane === "function") {
      try {
        closeArtifactPane({ restoreFocus: false });
      } catch (error) {
        // Closing the pane is best-effort.
      }
    }
  }

  function openChatArtifact(artifact) {
    if (artifact && artifact.id && st.conversationId) {
      st.openArtifactByChat.set(st.conversationId, artifact.id);
    }
    const app = window.OpenPeaksApp;
    if (app && typeof app.openArtifactPane === "function") {
      app.openArtifactPane(artifact);
      return;
    }
    if (typeof openArtifactPane === "function") openArtifactPane(artifact);
  }

  function restoreChatArtifact(conversationId) {
    if (!conversationId) return;
    const artifactId = st.openArtifactByChat.get(conversationId);
    if (!artifactId) return;
    const artifact = st.artifacts.find((item) => item && item.id === artifactId);
    if (!artifact) {
      st.openArtifactByChat.delete(conversationId);
      return;
    }
    openChatArtifact(artifact);
  }

  function buildArtifactCard(artifact) {
    const card = h("div", { class: "chat-artifact-card" });
    const main = h("div", { class: "chat-artifact-card-main" });
    main.appendChild(h("span", { class: "badge badge-muted", text: artifactKindName(artifact) }));
    main.appendChild(
      h("span", { class: "chat-artifact-card-title", text: artifact.title || "Untitled artifact" })
    );
    const names = artifactAthleteNames(artifact);
    if (names.length) {
      main.appendChild(h("span", { class: "muted chat-artifact-card-athletes", text: names.join(", ") }));
    }
    card.appendChild(main);
    const openBtn = h("button", {
      class: "btn small",
      type: "button",
      text: "Open",
      "aria-label": `Open ${artifact.title || "artifact"}`
    });
    openBtn.addEventListener("click", () => openChatArtifact(artifact));
    card.appendChild(openBtn);
    return card;
  }

  function buildAthleteChips(list) {
    const names = [];
    const seen = new Set();
    for (const item of list || []) {
      if (!item) continue;
      let name = item.name || "";
      if (!name && item.id !== undefined && item.id !== null) name = athleteName(item.id);
      if (!name) continue;
      const key = `${item.id != null ? item.id : name}:${name}`;
      if (seen.has(key)) continue;
      seen.add(key);
      names.push(name);
    }
    if (!names.length) return null;
    const row = h("div", { class: "chat-msg-athletes", "aria-label": "Athletes used" });
    for (const name of names) row.appendChild(h("span", { class: "chat-msg-athlete-chip", text: name }));
    return row;
  }

  function buildUserMessageElement(message) {
    if (!message) return null;
    const article = h("article", {
      class: "chat-msg chat-msg-user",
      dataset: { messageId: message.id || "", seq: String(message.seq == null ? "" : message.seq) }
    });
    article.appendChild(h("div", { class: "chat-msg-role", text: "You" }));
    const body = h("div", { class: "chat-msg-body" });
    const blocks = Array.isArray(message.blocks) ? message.blocks : [];
    for (const block of blocks) {
      if (block && block.type === "text" && block.text && String(block.text).trim()) {
        appendMarkdown(body, block.text);
      }
    }
    if (!body.firstChild) return null;
    article.appendChild(body);
    const athletes = Array.isArray(message.athletes) ? message.athletes : [];
    const chips = buildAthleteChips(
      athletes.map((athlete) => ({
        id: athlete && athlete.athlete_id !== undefined ? athlete.athlete_id : athlete && athlete.id,
        name: athlete && (athlete.display_name || athlete.name)
      }))
    );
    if (chips) article.appendChild(chips);
    return article;
  }

  function buildPendingUserElement() {
    const pending = st.pending;
    if (!pending || !pending.text) return null;
    const element = buildUserMessageElement({
      id: "",
      seq: "",
      role: "user",
      blocks: [{ type: "text", text: pending.text }],
      athletes: (pending.athleteIds || []).map((id) => ({ athlete_id: id }))
    });
    if (element) element.classList.add("chat-msg-pending");
    return element;
  }

  function buildReplyElement(item, renderedApprovals, renderedArtifacts, options) {
    const opts = options || {};
    const liveActive = Boolean(opts.live);
    const article = h("article", {
      class: `chat-msg chat-msg-assistant${liveActive ? " chat-msg-live" : ""}`
    });
    article.appendChild(h("div", { class: "chat-msg-role", text: "OpenPeaks" }));
    const body = h("div", { class: "chat-msg-body" });
    const calls = item && Array.isArray(item.toolCalls) ? item.toolCalls.map((call) => Object.assign({}, call)) : [];
    if (liveActive && st.live && Array.isArray(st.live.tools)) {
      for (const tool of st.live.tools) {
        if (!tool || !tool.call_id) continue;
        const existing = calls.find((call) => call.call_id === tool.call_id);
        if (existing) existing.live = tool;
        else calls.push({ call_id: tool.call_id, name: tool.name || "tool", input: null, result: null, live: tool });
      }
    }
    const hasCalls = calls.length > 0;
    if (hasCalls) {
      body.appendChild(
        buildToolActivity(calls, {
          live: liveActive,
          durationSeconds: item ? item.durationSeconds : null,
          key: toolActivityKey(item, calls),
          cancelled: replyWasCancelled(item)
        })
      );
    }
    for (const message of item && Array.isArray(item.messages) ? item.messages : []) {
      const blocks = Array.isArray(message.blocks) ? message.blocks : [];
      for (const block of blocks) {
        if (block && block.type === "text" && block.text && String(block.text).trim()) {
          appendMarkdown(body, block.text);
        }
      }
    }
    for (const call of calls) {
      if (call.name !== "propose_workout") continue;
      const approval = findApprovalForCall(call.call_id);
      if (approval && !renderedApprovals.has(approval.id)) {
        renderedApprovals.add(approval.id);
        body.appendChild(buildApprovalCard(approval));
      }
    }
    for (const artifact of item && Array.isArray(item.artifacts) ? item.artifacts : []) {
      if (!artifact || renderedArtifacts.has(artifact.id)) continue;
      renderedArtifacts.add(artifact.id);
      body.appendChild(buildArtifactCard(artifact));
    }
    if (liveActive) {
      const liveText = st.live && st.live.text ? st.live.text : "";
      if (liveText) {
        const liveWrap = h("div", { class: "chat-live-text" });
        appendMarkdown(liveWrap, liveText);
        body.appendChild(liveWrap);
      } else if (!hasCalls) {
        const thinking = h("p", { class: "muted chat-thinking" });
        thinking.appendChild(document.createTextNode("Thinking… "));
        thinking.appendChild(h("span", { class: "chat-live-elapsed", text: formatElapsedText() }));
        body.appendChild(thinking);
      }
    }
    if (!body.firstChild) return null;
    article.appendChild(body);
    return article;
  }

  function renderMessages(options) {
    const opts = options || {};
    const container = $("chat-messages");
    if (!container) return;
    const stick = opts.forceScroll || nearBottom(container);
    container.replaceChildren();
    const renderedApprovals = new Set();
    const renderedArtifacts = new Set();
    const items = buildTimeline();
    const liveActive = Boolean(st.run.active || st.sending);
    if (liveActive) {
      let last = items[items.length - 1];
      if (!last || last.kind !== "reply") {
        last = { kind: "reply", messages: [], toolCalls: [], artifacts: [], durationSeconds: null };
        items.push(last);
      }
      last.liveActive = true;
    }
    if (items.length === 0 && !liveActive && st.approvals.length === 0) {
      const empty = h("div", { class: "chat-empty" });
      if (st.loadingDetail) {
        empty.appendChild(h("p", { class: "muted", role: "status", text: "Loading chat…" }));
      } else {
        empty.appendChild(h("h2", { text: "Start a new chat" }));
        empty.appendChild(
          h("p", {
            class: "muted",
            text: "Ask about an athlete, get a chart or report, or draft a workout. Uploads only happen after you approve them."
          })
        );
        const starters = h("div", {
          class: "chip-row chat-starters",
          role: "group",
          "aria-label": "Starter prompts"
        });
        for (const prompt of CHAT_STARTERS) {
          const starter = h("button", { class: "chip", type: "button", text: prompt });
          starter.addEventListener("click", () => applyStarterPrompt(prompt));
          starters.appendChild(starter);
        }
        const draftInput = $("chat-input");
        if (draftInput && draftInput.value.trim()) starters.classList.add("hidden");
        empty.appendChild(starters);
        if (st.projectContextId) {
          const project = st.projects.find((item) => item && item.id === st.projectContextId);
          empty.appendChild(
            h("p", {
              class: "muted chat-empty-project",
              text: project
                ? `This chat will be added to ${project.name}.`
                : "This chat will be added to the selected project."
            })
          );
        }
      }
      container.appendChild(empty);
    }
    const settledItems = [];
    const liveItems = [];
    for (const item of items) {
      if (item.liveActive) liveItems.push(item);
      else settledItems.push(item);
    }
    const appendItem = (item) => {
      if (item.kind === "user") {
        const element = buildUserMessageElement(item.message);
        if (element) container.appendChild(element);
      } else if (item.kind === "reply") {
        const element = buildReplyElement(item, renderedApprovals, renderedArtifacts, {
          live: Boolean(item.liveActive)
        });
        if (element) container.appendChild(element);
      }
    };
    const liveCallIds = new Set();
    for (const item of liveItems) {
      for (const call of item.toolCalls || []) {
        if (call && call.call_id) liveCallIds.add(call.call_id);
      }
    }
    if (liveActive && st.live && Array.isArray(st.live.tools)) {
      for (const tool of st.live.tools) {
        if (tool && tool.call_id) liveCallIds.add(tool.call_id);
      }
    }
    const appendStandaloneApproval = (approval) => {
      renderedApprovals.add(approval.id);
      const wrapper = h("article", { class: "chat-msg chat-msg-assistant chat-approval-standalone" });
      wrapper.appendChild(h("div", { class: "chat-msg-role", text: "OpenPeaks" }));
      const body = h("div", { class: "chat-msg-body" });
      body.appendChild(buildApprovalCard(approval));
      wrapper.appendChild(body);
      container.appendChild(wrapper);
    };
    for (const item of settledItems) appendItem(item);
    for (const approval of st.approvals) {
      if (!approval || renderedApprovals.has(approval.id)) continue;
      if (liveCallIds.has(approval.call_id)) continue;
      appendStandaloneApproval(approval);
    }
    if (st.pending) {
      const pendingElement = buildPendingUserElement();
      if (pendingElement) container.appendChild(pendingElement);
    }
    for (const item of liveItems) appendItem(item);
    for (const approval of st.approvals) {
      if (!approval || renderedApprovals.has(approval.id)) continue;
      appendStandaloneApproval(approval);
    }
    if (stick) pinChatToBottom(container);
    else container.dataset.pinBottom = "0";
    if (opts.focusApprovalId) {
      const card = container.querySelector(`[data-approval-id="${cssEscape(opts.focusApprovalId)}"]`);
      const btn = card && card.querySelector("button");
      if (btn) btn.focus();
    }
  }

  function nearBottom(container) {
    return container.scrollHeight - container.scrollTop - container.clientHeight < 140;
  }

  function scrollChatToBottom(container) {
    if (!container) return;
    container.scrollTop = container.scrollHeight;
    container._lastPinnedTop = container.scrollTop;
  }

  function pinChatToBottom(container) {
    if (!container) return;
    container.dataset.pinBottom = "1";
    const apply = () => {
      if (container.dataset.pinBottom !== "1") return;
      scrollChatToBottom(container);
    };
    apply();
    if (typeof window.requestAnimationFrame === "function") {
      window.requestAnimationFrame(() => {
        apply();
        window.requestAnimationFrame(apply);
      });
    }
    window.setTimeout(apply, 80);
  }

  function releaseChatPinOnScroll(container) {
    if (!container || container.dataset.pinBottom !== "1") return;
    const last = Number(container._lastPinnedTop);
    if (Number.isFinite(last) && container.scrollTop < last - 4) {
      container.dataset.pinBottom = "0";
    }
  }

  function repinChatIfPinned() {
    const container = $("chat-messages");
    if (container && container.dataset.pinBottom === "1") pinChatToBottom(container);
  }

  function installChatScrollPin() {
    const container = $("chat-messages");
    if (!container) return;
    container.addEventListener("scroll", () => releaseChatPinOnScroll(container), {
      passive: true
    });
    const release = () => {
      container.dataset.pinBottom = "0";
    };
    container.addEventListener("wheel", release, { passive: true });
    container.addEventListener("touchstart", release, { passive: true });
    if (typeof ResizeObserver === "function") {
      const observer = new ResizeObserver(() => {
        if (container.dataset.pinBottom !== "1") return;
        scrollChatToBottom(container);
      });
      observer.observe(container);
    }
  }

  function cssEscape(value) {
    if (window.CSS && typeof window.CSS.escape === "function") return window.CSS.escape(value);
    return String(value).replace(/["\\]/g, "\\$&");
  }

  function updateLiveTextDom() {
    const container = $("chat-messages");
    if (!container) return;
    const liveBubble = container.querySelector(".chat-msg-live");
    if (!liveBubble) {
      renderMessages();
      return;
    }
    const body = liveBubble.querySelector(".chat-msg-body");
    if (!body) {
      renderMessages();
      return;
    }
    let textWrap = body.querySelector(".chat-live-text");
    if (!textWrap) {
      const thinking = body.querySelector(".chat-thinking");
      if (thinking) thinking.remove();
      textWrap = h("div", { class: "chat-live-text" });
      body.appendChild(textWrap);
    }
    textWrap.replaceChildren();
    appendMarkdown(textWrap, st.live && st.live.text ? st.live.text : "");
    if (nearBottom(container)) scrollChatToBottom(container);
  }

  function updateLiveStepDom() {
    const container = $("chat-messages");
    if (!container) return;
    const current = container.querySelector(".chat-tool-current");
    if (!current) {
      renderMessages({ forceScroll: false });
      return;
    }
    const tools =
      st.live && Array.isArray(st.live.tools)
        ? st.live.tools.map((tool) => ({
            call_id: tool.call_id,
            name: tool.name || "tool",
            input: tool.input || null,
            result: null,
            live: tool
          }))
        : [];
    const text = currentToolStep(tools);
    if (current.textContent !== text) current.textContent = text;
    if (nearBottom(container)) scrollChatToBottom(container);
  }

  /* ---------- Header, composer, sidebar ---------- */

  function currentConversation() {
    if (st.detail && st.detail.conversation) return st.detail.conversation;
    if (!st.conversationId) return null;
    return (
      st.conversations.find((item) => item && item.id === st.conversationId) || {
        id: st.conversationId,
        project_id: st.projectContextId || null,
        title: ""
      }
    );
  }

  function currentProjectId() {
    const convo = currentConversation();
    if (convo) return convo.project_id || null;
    return st.projectContextId || null;
  }

  function setSaveStatus(text) {
    st.saveStatus = text || "";
    if (st.saveStatusTimer) {
      window.clearTimeout(st.saveStatusTimer);
      st.saveStatusTimer = null;
    }
    if (st.saveStatus) {
      st.saveStatusTimer = window.setTimeout(() => {
        st.saveStatusTimer = null;
        st.saveStatus = "";
        renderHeader();
      }, 4000);
    }
    renderHeader();
  }

  function renderHeader() {
    const convo = currentConversation();
    const titleInput = $("chat-title-input");
    if (titleInput) {
      const title = convo && convo.title ? convo.title : "";
      if (document.activeElement !== titleInput) titleInput.value = title;
      titleInput.disabled = !st.conversationId;
      titleInput.placeholder = st.conversationId ? "Untitled chat" : "New chat";
    }
    const deleteBtn = $("chat-delete");
    if (deleteBtn) {
      deleteBtn.classList.toggle("hidden", !st.conversationId);
      deleteBtn.disabled = st.deleteBusy;
    }
    const projectId = currentProjectId();
    const select = $("chat-project-select");
    if (select) {
      const desired = projectId || "";
      const options = [h("option", { value: "", text: "No project" })];
      for (const project of st.projects) {
        if (!project) continue;
        options.push(h("option", { value: project.id, text: project.name || "Untitled project" }));
      }
      select.replaceChildren(...options);
      if (select.value !== desired) select.value = desired;
    }
    const chips = $("chat-artifact-chips");
    if (chips) {
      chips.replaceChildren();
      for (const artifact of st.artifacts) {
        if (!artifact) continue;
        const chip = h("button", {
          class: "artifact-chip",
          type: "button",
          title: `Open ${artifact.title || "artifact"}`,
          dataset: { artifactId: artifact.id }
        });
        chip.appendChild(icon("artifacts"));
        chip.appendChild(
          h("span", { class: "artifact-chip-title", text: artifact.title || "Untitled artifact" })
        );
        chip.appendChild(
          h("span", { class: "artifact-chip-version", text: `v${artifact.version != null ? artifact.version : "—"}` })
        );
        chip.addEventListener("click", () => openChatArtifact(artifact));
        chips.appendChild(chip);
      }
    }
    setText("chat-save-status", st.saveStatus);
  }

  function hasSignedInProvider() {
    if (!state.models || !state.models.loaded || state.models.checkFailed) return false;
    return PROVIDERS.some((provider) => isSignedIn(provider));
  }

  function usableModel() {
    const enabled = enabledModels();
    if (!enabled.length) return null;
    if (!st.model) {
      const first = enabled[0];
      st.model = { provider: first.provider, id: first.id };
      return st.model;
    }
    const key = modelKey(st.model.provider, st.model.id);
    const match = enabled.find((option) => modelKey(option.provider, option.id) === key);
    if (!match) return null;
    return { provider: match.provider, id: match.id };
  }

  function athleteSig(list) {
    return list.map((athlete) => `${athlete.id}:${athlete.display_name}`).join("|");
  }

  function handleAthleteSelectionChange(ids) {
    const next = new Set();
    for (const id of ids || []) {
      if (typeof id === "number" && Number.isFinite(id)) next.add(id);
    }
    st.selectedAthletes = next;
    st.pickerSelectedSig = selectedSig();
    persistSelection();
    renderSendState();
  }

  function openSettingsFromChat() {
    switchTab("settings");
    const tab = $("tab-settings");
    if (tab) tab.focus();
  }

  function renderAthletesHint() {
    const hint = $("chat-athletes-hint");
    if (!hint) return;
    hint.replaceChildren();
    const tp = state.tp || {};
    if (!tp.loaded) {
      hint.textContent = "Loading athletes…";
      return;
    }
    if (tp.failed) {
      hint.appendChild(document.createTextNode("Could not load athletes from TrainingPeaks."));
      const retryBtn = h("button", { class: "btn small", type: "button", text: "Try again" });
      retryBtn.addEventListener("click", () => {
        if (typeof onTpRetry === "function") {
          void onTpRetry();
        } else if (typeof loadTpStatus === "function") {
          void loadTpStatus();
        }
        renderAthleteChips();
      });
      hint.appendChild(retryBtn);
      return;
    }
    if (!tp.signedIn) {
      hint.appendChild(document.createTextNode("Sign in to TrainingPeaks in Settings to pick athletes."));
      const settingsBtn = h("button", { class: "btn small link-btn", type: "button", text: "Open Settings" });
      settingsBtn.addEventListener("click", openSettingsFromChat);
      hint.appendChild(settingsBtn);
      return;
    }
    if (rosterAthletes().length === 0) {
      hint.textContent = "No athletes found in TrainingPeaks.";
      return;
    }
    hint.textContent = "";
  }

  function renderAthleteChips() {
    const container = $("chat-athletes");
    if (!container) return;
    filterSelectedToRoster();
    const athletes = rosterAthletes();
    const projectIds = projectAthleteIds();
    const emptyText = chatEmptyText();
    const pickerApi = window.OpenPeaksAthletes;
    if (!pickerApi || typeof pickerApi.mount !== "function") {
      renderAthletesHint();
      return;
    }
    let remounted = false;
    if (!st.picker || st.pickerContainer !== container || st.pickerEmptyText !== emptyText) {
      if (st.picker) {
        try {
          st.picker.destroy();
        } catch (error) {
          // The container may already be gone after a render.
        }
      }
      container.replaceChildren();
      st.pickerContainer = container;
      st.pickerEmptyText = emptyText;
      st.pickerSig = athleteSig(athletes);
      st.pickerProjectKey = projectIds.join(",");
      st.pickerSelectedSig = selectedSig();
      st.picker = pickerApi.mount(container, {
        athletes,
        selected: Array.from(st.selectedAthletes),
        projectIds,
        emptyText,
        label: "Athletes",
        onChange(ids) {
          handleAthleteSelectionChange(ids);
        }
      });
      remounted = true;
    }
    if (!remounted) {
      const sig = athleteSig(athletes);
      if (sig !== st.pickerSig) {
        const hadFocus = Boolean(
          document.activeElement && container.contains(document.activeElement)
        );
        st.pickerSig = sig;
        st.picker.setAthletes(athletes);
        if (hadFocus && document.activeElement && !container.contains(document.activeElement)) {
          st.picker.focusAdd();
        }
      }
      const projectKey = projectIds.join(",");
      if (projectKey !== st.pickerProjectKey) {
        st.pickerProjectKey = projectKey;
        st.picker.setProjectIds(projectIds);
      }
      const nextSelected = selectedSig();
      if (st.pickerSelectedSig !== nextSelected) {
        st.pickerSelectedSig = nextSelected;
        st.picker.setSelected(Array.from(st.selectedAthletes));
      }
    }
    renderAthletesHint();
  }

  function renderProviderField() {
    const select = $("chat-provider");
    const hint = $("chat-provider-hint");
    if (!select || !hint) return;
    select.setAttribute("aria-label", "Model");
    const models = state.models || {};
    if (!models.loaded) {
      select.replaceChildren(h("option", { value: "", text: "Checking model sign-ins…" }));
      select.disabled = true;
      hint.replaceChildren();
      hint.textContent = "Checking model sign-ins…";
      return;
    }
    if (!hasSignedInProvider()) {
      select.replaceChildren(h("option", { value: "", text: "No model signed in" }));
      select.disabled = true;
      hint.replaceChildren();
      hint.appendChild(
        document.createTextNode(
          models.checkFailed
            ? "Could not check model sign-ins. "
            : "Sign in to Claude or ChatGPT to chat. "
        )
      );
      const settingsBtn = h("button", {
        class: "btn small link-btn",
        type: "button",
        text: "Open Settings"
      });
      settingsBtn.addEventListener("click", () => {
        switchTab("settings");
        const tab = $("tab-settings");
        if (tab) tab.focus();
      });
      hint.appendChild(settingsBtn);
      return;
    }
    const enabled = enabledModels();
    if (!enabled.length) {
      select.replaceChildren(h("option", { value: "", text: "No models on" }));
      select.disabled = true;
      hint.replaceChildren();
      hint.appendChild(document.createTextNode("No models are turned on. "));
      const settingsBtn = h("button", {
        class: "btn small link-btn",
        type: "button",
        text: "Open Settings"
      });
      settingsBtn.addEventListener("click", () => {
        switchTab("settings");
        const tab = $("tab-settings");
        if (tab) tab.focus();
      });
      hint.appendChild(settingsBtn);
      return;
    }
    const selected = usableModel();
    if (selected) {
      select.replaceChildren(...modelOptionNodes(enabled));
      select.value = modelKey(selected.provider, selected.id);
    } else {
      select.replaceChildren(
        h("option", { value: "", text: "Choose a model", disabled: true }),
        ...modelOptionNodes(enabled)
      );
      select.value = "";
    }
    select.disabled = st.sending || st.run.active;
    hint.replaceChildren();
    hint.textContent = "";
  }

  function renderSendState() {
    const input = $("chat-input");
    const sendBtn = $("chat-send");
    const stopBtn = $("chat-stop");
    const selected = usableModel();
    const enabled = enabledModels();
    const text = input ? input.value.trim() : "";
    const running = st.run.active || st.sending;
    if (sendBtn) {
      sendBtn.classList.toggle("hidden", running);
      sendBtn.disabled = !text || !selected || running;
    }
    if (stopBtn) {
      stopBtn.classList.toggle("hidden", !running);
      stopBtn.disabled = st.sending && !st.run.conversationId;
    }
    const modelSelect = $("chat-provider");
    if (modelSelect) modelSelect.disabled = running || !enabled.length;
    // The textarea stays editable while a reply runs; only Send is blocked.
  }

  function renderDictation() {
    const d = st.dictation;
    const mic = $("chat-mic");
    const cancel = $("chat-mic-cancel");
    const indicator = $("chat-recording-indicator");
    const status = $("chat-dictation-status");
    if (mic) {
      mic.classList.toggle("recording", d.recording);
      mic.disabled = d.busy || d.transcribing;
      const label = d.recording ? "Stop dictation" : d.transcribing ? "Transcribing" : "Dictate message";
      mic.setAttribute("aria-label", label);
      mic.title = label;
      setIcon(mic, d.recording ? "stop" : "microphone");
    }
    if (cancel) {
      cancel.classList.toggle("hidden", !d.recording);
      cancel.disabled = d.busy;
    }
    if (indicator) indicator.classList.toggle("hidden", !d.recording);
    if (status) {
      status.textContent = d.status || "";
      status.className = d.error ? "error composer-status" : "muted composer-status";
    }
  }

  function renderComposer() {
    renderAthleteChips();
    renderProviderField();
    renderSendState();
    renderDictation();
  }

  function renderBanner() {
    const banner = $("chat-error-banner");
    if (!banner) return;
    const text = st.banner.text || "";
    banner.classList.toggle("hidden", !text);
    setText("chat-error-text", text);
    const retry = $("chat-retry");
    if (retry) {
      retry.classList.toggle("hidden", !st.banner.retryKind);
      retry.disabled = false;
    }
    const editResend = $("chat-edit-resend");
    if (editResend) {
      const canEdit = Boolean(st.banner.editText);
      editResend.classList.toggle("hidden", !canEdit);
      editResend.disabled = !canEdit;
    }
  }

  function isConversationRunning(id) {
    return Boolean(id) && st.runningChats.has(id);
  }

  function setConversationRunning(id, running) {
    if (!id) return;
    let changed = false;
    if (running) {
      if (!st.runningChats.has(id)) {
        st.runningChats.add(id);
        changed = true;
      }
    } else if (st.runningChats.has(id)) {
      st.runningChats.delete(id);
      changed = true;
    }
    if (changed) renderSidebar();
  }

  function focusRowMenu(id) {
    if (!id) return;
    const menu = document.querySelector(
      `.sidebar-conv-row[data-conversation-id="${cssEscape(id)}"] .sidebar-conv-menu-item`
    );
    // The menu is fixed-positioned inside the viewport, so focusing it must
    // not scroll the recent list to reveal anything.
    if (menu) menu.focus({ preventScroll: true });
  }

  function positionRowMenu() {
    const menu = document.querySelector(".sidebar-conv-menu");
    if (!menu) return;
    const row = menu.closest(".sidebar-conv-row");
    const button = row && row.querySelector(".sidebar-conv-menu-btn");
    if (!button) return;
    const buttonRect = button.getBoundingClientRect();
    const menuRect = menu.getBoundingClientRect();
    const margin = 8;
    const gap = 4;
    let top = buttonRect.bottom + gap;
    if (top + menuRect.height > window.innerHeight - margin) {
      const above = buttonRect.top - gap - menuRect.height;
      top =
        above >= margin
          ? above
          : Math.max(margin, window.innerHeight - margin - menuRect.height);
    }
    let left = buttonRect.right - menuRect.width;
    left = Math.max(margin, Math.min(left, window.innerWidth - margin - menuRect.width));
    menu.style.top = `${Math.round(top)}px`;
    menu.style.left = `${Math.round(left)}px`;
  }

  function dismissRowMenuOnMove() {
    if (!st.menuConversationId) return;
    const list = $("sidebar-conversation-list");
    const scrollTop = list ? list.scrollTop : 0;
    st.menuConversationId = null;
    renderSidebar();
    if (list) list.scrollTop = scrollTop;
  }

  function focusRowMenuButton(id) {
    if (!id) return;
    const button = document.querySelector(
      `.sidebar-conv-row[data-conversation-id="${cssEscape(id)}"] .sidebar-conv-menu-btn`
    );
    if (button) button.focus();
  }

  function closeRowMenu(id, restoreFocus) {
    const closed = st.menuConversationId;
    st.menuConversationId = null;
    renderSidebar();
    if (restoreFocus && (closed || id)) focusRowMenuButton(id || closed);
  }

  function cancelSidebarRename() {
    const id = st.renamingId;
    st.renamingId = null;
    renderSidebar();
    if (id) {
      const row = document.querySelector(
        `.sidebar-conv-row[data-conversation-id="${cssEscape(id)}"] .sidebar-conv`
      );
      if (row) row.focus();
    }
  }

  async function commitSidebarRename(id, input, fromEnter) {
    if (!id || !input || input.dataset.committed === "1" || st.renameBusy) return;
    input.dataset.committed = "1";
    const next = input.value.trim();
    const convo =
      st.conversations.find((item) => item && item.id === id) ||
      (st.conversationId === id ? currentConversation() : null);
    const current = convo && convo.title ? convo.title : "";
    st.renamingId = null;
    if (!next || next === current) {
      renderSidebar();
      if (fromEnter) focusRowMenuButton(id);
      return;
    }
    st.renameBusy = true;
    try {
      const updated = await invokeCore("conversation_rename", { id, title: next });
      if (updated && updated.id) {
        updateConversationLocal(updated);
        if (st.detail && st.conversationId === updated.id) st.detail.conversation = updated;
        renderSidebar();
        renderHeader();
        setSaveStatus("Chat renamed.");
        void refreshConversations(false);
      } else {
        renderSidebar();
      }
    } catch (error) {
      renderSidebar();
      st.banner = { text: formatError(error), retryKind: null, retryId: null };
      renderBanner();
    } finally {
      st.renameBusy = false;
      if (fromEnter) focusRowMenuButton(id);
    }
  }

  function startRename(id) {
    st.menuConversationId = null;
    st.renamingId = id;
    renderSidebar();
    const input = document.querySelector(
      `.sidebar-conv-rename[data-conversation-id="${cssEscape(id)}"]`
    );
    if (input) {
      input.focus();
      input.select();
    }
  }

  function buildSidebarRow(conversation, active) {
    const title = conversation.title || "Untitled chat";
    const row = h("div", {
      class: "sidebar-conv-row",
      dataset: { conversationId: conversation.id }
    });
    if (st.renamingId === conversation.id) {
      const input = h("input", {
        class: "sidebar-conv-rename",
        type: "text",
        value: title,
        "aria-label": "Rename chat",
        maxlength: "200"
      });
      input.dataset.conversationId = conversation.id;
      input.addEventListener("keydown", (event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          void commitSidebarRename(conversation.id, input, true);
        } else if (event.key === "Escape") {
          event.preventDefault();
          input.dataset.committed = "1";
          cancelSidebarRename();
        }
      });
      input.addEventListener("blur", () => {
        void commitSidebarRename(conversation.id, input, false);
      });
      row.appendChild(input);
      return row;
    }
    const menuOpen = st.menuConversationId === conversation.id;
    const item = h("button", {
      class: `sidebar-conv${active ? " active" : ""}`,
      type: "button",
      title,
      "aria-current": active ? "true" : null,
      dataset: { conversationId: conversation.id }
    });
    const main = h("span", { class: "sidebar-conv-main" });
    main.appendChild(h("span", { class: "sidebar-conv-title", text: title }));
    const athletes = Array.isArray(conversation.athletes) ? conversation.athletes : [];
    const athleteNames = [];
    for (const athlete of athletes) {
      const name =
        typeof athlete === "string"
          ? athlete
          : athlete && (athlete.display_name || knownAthleteName(athlete.athlete_id));
      if (name && !athleteNames.includes(name)) athleteNames.push(name);
    }
    if (athleteNames.length) {
      main.appendChild(
        h("span", { class: "sidebar-conv-athletes", text: athleteNames.join(", ") })
      );
    }
    item.appendChild(main);
    const meta = h("span", { class: "sidebar-conv-meta" });
    if (isConversationRunning(conversation.id)) {
      meta.appendChild(
        h(
          "span",
          { class: "sidebar-conv-spinner", title: "Replying", "aria-label": "Replying" },
          h("span", { class: "spinner", "aria-hidden": "true" })
        )
      );
    }
    if (conversation.unread) {
      meta.appendChild(
        h("span", { class: "unread-dot", title: "Unread", "aria-label": "Unread" })
      );
    }
    if (conversation.task_id) {
      meta.appendChild(
        h("span", {
          class: "conv-task-badge",
          title: "Started by a scheduled task",
          text: "Task"
        })
      );
    }
    item.appendChild(meta);
    item.addEventListener("click", () => {
      st.menuConversationId = null;
      void openConversation(conversation.id);
      if (state.activeTab !== "chat") switchTab("chat");
    });
    row.appendChild(item);

    const menuBtn = h("button", {
      class: "icon-btn sidebar-conv-menu-btn",
      type: "button",
      "aria-label": `Chat actions for ${title}`,
      title: "Chat actions",
      "aria-haspopup": "menu",
      "aria-expanded": menuOpen ? "true" : "false"
    });
    menuBtn.appendChild(h("span", { class: "sidebar-conv-menu-glyph", "aria-hidden": "true", text: "⋯" }));
    menuBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      st.menuConversationId = menuOpen ? null : conversation.id;
      renderSidebar();
      if (st.menuConversationId) focusRowMenu(conversation.id);
      else focusRowMenuButton(conversation.id);
    });
    row.appendChild(menuBtn);

    if (menuOpen) {
      const menu = h("div", {
        class: "sidebar-conv-menu",
        role: "menu",
        "aria-label": `Chat actions for ${title}`
      });
      const renameBtn = h("button", {
        class: "sidebar-conv-menu-item",
        type: "button",
        role: "menuitem",
        text: "Rename"
      });
      renameBtn.addEventListener("click", () => startRename(conversation.id));
      const deleteBtn = h("button", {
        class: "sidebar-conv-menu-item danger",
        type: "button",
        role: "menuitem",
        text: "Delete"
      });
      deleteBtn.addEventListener("click", () => {
        void deleteConversationById(conversation.id, title, menuBtn);
      });
      menu.appendChild(renameBtn);
      menu.appendChild(deleteBtn);
      menu.addEventListener("keydown", (event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          closeRowMenu(conversation.id, true);
        } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          const buttons = Array.from(menu.querySelectorAll(".sidebar-conv-menu-item"));
          if (!buttons.length) return;
          const current = buttons.indexOf(document.activeElement);
          const next =
            event.key === "ArrowDown"
              ? (current + 1) % buttons.length
              : (current - 1 + buttons.length) % buttons.length;
          buttons[next].focus();
        }
      });
      row.appendChild(menu);
    }
    return row;
  }

  function renderSidebar() {
    st.sidebarRendered = true;
    const errorEl = $("sidebar-conversations-error");
    if (errorEl) errorEl.textContent = "";
    const list = $("sidebar-conversation-list");
    if (!list) return;
    list.replaceChildren();
    if (st.conversationsLoading && st.conversations.length === 0 && !st.conversationsError) {
      list.appendChild(h("p", { class: "sidebar-empty muted", text: "Loading chats…" }));
      return;
    }
    const sorted = st.conversations
      .slice()
      .sort((a, b) => {
        const ta = new Date((a && a.updated_at) || 0).getTime();
        const tb = new Date((b && b.updated_at) || 0).getTime();
        return tb - ta;
      })
      .slice(0, 20);
    if (st.conversationsError) {
      const errorRow = h("div", { class: "sidebar-error-row" });
      errorRow.appendChild(
        h("p", { class: "sidebar-empty error", role: "alert", text: st.conversationsError })
      );
      const retryBtn = h("button", { class: "btn small", type: "button", text: "Try again" });
      retryBtn.addEventListener("click", () => void refreshConversations(true));
      errorRow.appendChild(retryBtn);
      list.appendChild(errorRow);
    }
    if (sorted.length === 0) {
      if (!st.conversationsError) {
        list.appendChild(h("p", { class: "sidebar-empty muted", text: "No chats yet." }));
      }
      return;
    }
    const chatActive = state.activeTab === "chat";
    for (const conversation of sorted) {
      if (!conversation || !conversation.id) continue;
      list.appendChild(
        buildSidebarRow(conversation, chatActive && conversation.id === st.conversationId)
      );
    }
    positionRowMenu();
  }

  function render() {
    if (!st.initialized) init();
    if (!st.projectsLoaded && !st.projectsError) void loadProjects();
    renderSidebar();
    renderHeader();
    renderComposer();
    renderMessages({ forceScroll: false });
    renderBanner();
  }

  /* ---------- Loading conversations and projects ---------- */

  function updateConversationLocal(conversation) {
    if (!conversation || !conversation.id) return;
    let found = false;
    st.conversations = st.conversations.map((item) => {
      if (item && item.id === conversation.id) {
        found = true;
        return conversation;
      }
      return item;
    });
    if (!found) st.conversations.push(conversation);
    if (st.conversationId === conversation.id) {
      if (st.detail) st.detail.conversation = conversation;
    }
  }

  async function refreshConversations(showLoading) {
    const seq = ++st.listSeq;
    if (showLoading) {
      st.conversationsLoading = true;
      renderSidebar();
    }
    try {
      const list = await invokeCore("conversation_list", {});
      if (seq !== st.listSeq) return;
      st.conversations = Array.isArray(list) ? list : [];
      st.conversationsError = "";
      if (st.conversationId) {
        const match = st.conversations.find((item) => item && item.id === st.conversationId);
        if (match && st.detail) st.detail.conversation = match;
      }
    } catch (error) {
      if (seq !== st.listSeq) return;
      st.conversationsError = formatError(error);
    } finally {
      if (seq === st.listSeq) {
        st.conversationsLoading = false;
        renderSidebar();
        renderHeader();
      }
    }
  }

  async function loadProjects() {
    const previous = st.projects;
    try {
      const list = await invokeCore("project_list", {});
      st.projects = Array.isArray(list) ? list : [];
      st.projectsError = "";
      pruneDeletedProjectNewChatKeys(previous, st.projects);
      if (st.projectContextId && !st.conversationId) {
        const stillExists = st.projects.some(
          (project) => project && project.id === st.projectContextId
        );
        if (!stillExists) {
          st.projectContextId = null;
          const key = newChatKey(null);
          restoreSelection(key);
          restoreDraft(key);
        }
      }
    } catch (error) {
      st.projectsError = formatError(error);
    } finally {
      st.projectsLoaded = true;
      renderHeader();
      renderComposer();
      renderMessages({ forceScroll: false });
    }
  }

  function applyDetail(detail) {
    st.detail = detail || { conversation: null, messages: [], artifacts: [], approvals: [] };
    const conversation = st.detail.conversation || null;
    if (conversation && conversation.id) {
      st.conversationId = conversation.id;
      updateConversationLocal(conversation);
    }
    st.messages = Array.isArray(st.detail.messages) ? st.detail.messages.slice() : [];
    const previousApprovals = new Map();
    for (const item of st.approvals) if (item && item.id) previousApprovals.set(item.id, item);
    st.approvals = Array.isArray(st.detail.approvals) ? st.detail.approvals.slice() : [];
    for (const approval of st.approvals) {
      syncApprovalMarkers(approval);
      syncApprovalDayInfo(previousApprovals.get(approval.id) || null, approval);
    }
    st.artifacts = Array.isArray(st.detail.artifacts) ? st.detail.artifacts.slice() : [];
    st.loadingDetail = false;
    const detailId = conversation && conversation.id ? conversation.id : st.conversationId;
    if (st.detail.running) {
      const existingLive = st.live && typeof st.live === "object" ? st.live : null;
      const parsedStarted = Date.parse((st.detail && st.detail.started_at) || "");
      const startedAt =
        Number.isFinite(parsedStarted) && parsedStarted > 0 ? parsedStarted : Date.now();
      st.run = {
        active: true,
        runId: st.detail.run_id || (st.run && st.run.runId) || null,
        conversationId: detailId,
        athleteIds: st.run && Array.isArray(st.run.athleteIds) ? st.run.athleteIds : []
      };
      st.live = existingLive || { text: "", tools: [], startedAt };
      if (!Array.isArray(st.live.tools)) st.live.tools = [];
      if (typeof st.live.text !== "string") st.live.text = "";
      if (!st.live.startedAt) st.live.startedAt = startedAt;
      startToolClock();
      if (detailId) setConversationRunning(detailId, true);
    } else {
      if (st.run.active && st.run.conversationId === detailId) {
        st.run = freshRun();
        st.live = null;
        stopToolClock();
      }
      if (detailId) setConversationRunning(detailId, false);
    }
  }

  async function loadConversationDetail(id, options) {
    const opts = options || {};
    const seq = ++st.detailSeq;
    try {
      const detail = await invokeCore("conversation_detail", { id });
      if (seq !== st.detailSeq || st.conversationId !== id) return null;
      st.loadingDetail = false;
      if (opts.keepLive && st.run.active) {
        // Keep streaming state; only refresh metadata and any missing persisted data.
        if (detail && detail.conversation) {
          st.detail = Object.assign({}, st.detail || {}, { conversation: detail.conversation });
          updateConversationLocal(detail.conversation);
        }
        if (detail && Array.isArray(detail.messages)) {
          for (const message of detail.messages) addMessageIfNew(message);
        }
        if (detail && Array.isArray(detail.artifacts)) st.artifacts = detail.artifacts.slice();
        if (detail && Array.isArray(detail.approvals)) {
          for (const approval of detail.approvals) upsertApproval(approval);
        }
        renderSidebar();
        renderHeader();
        renderComposer();
        renderMessages({ forceScroll: false });
        return detail;
      }
      applyDetail(detail);
      renderHeader();
      renderComposer();
      renderMessages({ forceScroll: true });
      renderBanner();
      if (detail && detail.conversation && detail.conversation.unread) {
        void markRead(id);
      }
      return detail;
    } catch (error) {
      if (seq !== st.detailSeq || st.conversationId !== id) return null;
      st.loadingDetail = false;
      if (!opts.keepError) {
        st.banner = { text: formatError(error), retryKind: "load", retryId: id };
        renderBanner();
      }
      renderMessages({ forceScroll: false });
      return null;
    }
  }

  async function markRead(id) {
    try {
      const updated = await invokeCore("conversation_mark_read", { id });
      if (updated && updated.id) {
        updateConversationLocal(updated);
        if (st.detail && st.conversationId === updated.id) st.detail.conversation = updated;
        renderSidebar();
        renderHeader();
      }
    } catch (error) {
      // Read state is best-effort.
    }
  }

  async function openConversation(id) {
    if (!id) return;
    closeDockedArtifactPane();
    st.epoch += 1;
    st.detailSeq += 1;
    st.conversationId = id;
    st.projectContextId = null;
    st.detail = null;
    st.messages = [];
    st.approvals = [];
    st.artifacts = [];
    st.banner = { text: "", retryKind: null, retryId: null };
    st.run = freshRun();
    st.live = null;
    st.pending = null;
    st.sending = false;
    st.loadingDetail = true;
    st.autoOpenedArtifact = false;
    st.approvalBusy.clear();
    st.approvalErrors.clear();
    st.approvalTargets.clear();
    st.dayInfo.clear();
    restoreSelection(id);
    restoreDraft(id);
    renderSidebar();
    renderHeader();
    renderComposer();
    renderMessages({ forceScroll: false });
    renderBanner();
    const detail = await loadConversationDetail(id);
    renderSidebar();
    renderHeader();
    renderComposer();
    if (detail && st.conversationId === id) {
      restoreChatArtifact(id);
      repinChatIfPinned();
    }
  }

  function newChat(projectId) {
    closeDockedArtifactPane();
    st.epoch += 1;
    st.detailSeq += 1;
    st.conversationId = null;
    st.detail = null;
    st.messages = [];
    st.approvals = [];
    st.artifacts = [];
    st.projectContextId = projectId === undefined || projectId === null ? null : projectId;
    st.banner = { text: "", retryKind: null, retryId: null };
    st.run = freshRun();
    st.live = null;
    st.pending = null;
    st.toolClock && stopToolClock();
    st.sending = false;
    st.loadingDetail = false;
    st.autoOpenedArtifact = false;
    st.lastAttempt = null;
    st.approvalBusy.clear();
    st.approvalErrors.clear();
    st.approvalTargets.clear();
    st.dayInfo.clear();
    const key = newChatKey(st.projectContextId);
    restoreSelection(key);
    restoreDraft(key);
    renderSidebar();
    renderHeader();
    renderComposer();
    renderMessages({ forceScroll: false });
    renderBanner();
    focusInput();
  }

  function focusInput() {
    const input = $("chat-input");
    if (input && state.activeTab === "chat") input.focus();
  }

  function updateStartersVisibility() {
    const container = $("chat-messages");
    if (!container) return;
    const starters = container.querySelector(".chat-starters");
    if (!starters) return;
    const input = $("chat-input");
    starters.classList.toggle("hidden", Boolean(input && input.value.trim()));
  }

  function applyStarterPrompt(text) {
    const input = $("chat-input");
    if (!input || !text) return;
    input.value = text;
    autoGrowInput();
    persistDraft();
    renderSendState();
    updateStartersVisibility();
    input.focus();
    try {
      input.setSelectionRange(text.length, text.length);
    } catch (error) {
      // Caret placement is a convenience.
    }
  }

  /* ---------- Composer and sending ---------- */

  function autoGrowInput() {
    const input = $("chat-input");
    if (!input) return;
    input.style.height = "auto";
    const viewportCap = Math.max(72, Math.floor(window.innerHeight * 0.4) - 140);
    const next = Math.min(220, viewportCap, Math.max(40, input.scrollHeight));
    input.style.height = `${next}px`;
  }

  function setChatInputValue(text) {
    const input = $("chat-input");
    const value = text == null ? "" : String(text);
    if (input) {
      input.value = value;
      autoGrowInput();
    }
    renderSendState();
    updateStartersVisibility();
  }

  function appendInputText(text) {
    const input = $("chat-input");
    if (!input || !text) return;
    const current = input.value;
    let next;
    if (current.trim() === "") next = text;
    else if (/\s$/.test(current)) next = current + text;
    else next = `${current} ${text}`;
    input.value = next;
    autoGrowInput();
    persistDraft();
    input.focus();
    input.setSelectionRange(next.length, next.length);
    renderSendState();
    updateStartersVisibility();
  }

  function addMessageIfNew(message) {
    if (!message || !message.id) return false;
    if (st.messages.some((item) => item && item.id === message.id)) return false;
    st.messages.push(message);
    return true;
  }

  async function sendMessage() {
    if (st.sending || st.run.active) return;
    const input = $("chat-input");
    const text = (input ? input.value : "").trim();
    if (!text) return;
    const model = usableModel();
    if (!model) {
      let bannerText = "Choose a model before sending a message.";
      if (!hasSignedInProvider()) {
        bannerText = "Sign in to Claude or ChatGPT in Settings before sending a message.";
      } else if (!enabledModels().length) {
        bannerText = "No models are turned on. Turn one on in Settings before sending a message.";
      }
      st.banner = {
        text: bannerText,
        retryKind: null,
        retryId: null
      };
      renderBanner();
      return;
    }
    const projectId = currentProjectId();
    const attemptKey = chatKey();
    const attempt = {
      text,
      provider: model.provider,
      model: model.id,
      projectId,
      athleteIds: Array.from(st.selectedAthletes).sort((a, b) => a - b),
      sent: false
    };
    st.lastAttempt = attempt;
    st.pending = { text: attempt.text, athleteIds: attempt.athleteIds.slice() };
    st.autoOpenedArtifact = false;
    st.banner = { text: "", retryKind: null, retryId: null };
    renderBanner();
    const epoch = st.epoch;
    const conversationId = st.conversationId;
    st.sending = true;
    renderSendState();
    renderMessages({ forceScroll: true });
    try {
      const result = await invokeCore("chat_send", {
        conversationId: conversationId || null,
        projectId: projectId,
        provider: attempt.provider,
        model: attempt.model,
        text: attempt.text,
        athleteIds: attempt.athleteIds
      });
      if (epoch !== st.epoch) {
        attempt.sent = true;
        void refreshConversations(false);
        return;
      }
      attempt.sent = true;
      st.sending = false;
      st.pending = null;
      const activeConversationId = result && result.conversation_id ? result.conversation_id : conversationId;
      if (activeConversationId) st.cancelledRunDurations.delete(activeConversationId);
      if (activeConversationId && !st.conversationId) {
        st.conversationId = activeConversationId;
        st.projectContextId = null;
        st.detail = {
          conversation: {
            id: activeConversationId,
            project_id: projectId,
            title: "",
            provider: attempt.provider,
            unread: false
          },
          messages: st.messages,
          artifacts: st.artifacts,
          approvals: st.approvals
        };
        persistSelection();
        writeStorage(SELECTION_PREFIX + attemptKey, null);
        clearDraftFor(attemptKey);
      }
      const resultRunId = result && result.run_id ? result.run_id : null;
      const alreadyStreaming = st.run.active && st.run.runId && resultRunId && st.run.runId === resultRunId;
      if (alreadyStreaming) {
        st.run.conversationId = activeConversationId;
        if (!Array.isArray(st.run.athleteIds) || !st.run.athleteIds.length) {
          st.run.athleteIds = attempt.athleteIds.slice();
        }
      } else {
        st.run = {
          active: true,
          runId: resultRunId,
          conversationId: activeConversationId,
          athleteIds: attempt.athleteIds.slice()
        };
        st.live = { text: "", tools: [], startedAt: Date.now() };
        startToolClock();
      }
      if (activeConversationId) setConversationRunning(activeConversationId, true);
      if (result && result.user_message) addMessageIfNew(result.user_message);
      if (input && input.value.trim() === attempt.text) {
        input.value = "";
        autoGrowInput();
      }
      clearDraftFor(attemptKey);
      const currentKey = chatKey();
      if (input && input.value) persistDraft();
      else clearDraftFor(currentKey);
      renderComposer();
      renderHeader();
      renderMessages({ forceScroll: true });
      flushBuffered(activeConversationId);
      void refreshConversations(false);
    } catch (error) {
      if (epoch !== st.epoch) return;
      st.sending = false;
      st.pending = null;
      st.run = freshRun();
      st.live = null;
      stopToolClock();
      st.banner = {
        text: formatError(error),
        retryKind: attempt.sent ? null : "send",
        retryId: null
      };
      renderComposer();
      renderMessages({ forceScroll: false });
      renderBanner();
    }
  }

  async function stopRun() {
    if (!st.run.active && !st.sending) return;
    const conversationId = st.run.conversationId || st.conversationId;
    if (!conversationId) return;
    const stopBtn = $("chat-stop");
    if (stopBtn) stopBtn.disabled = true;
    try {
      await invokeCore("chat_cancel", { conversationId: conversationId });
    } catch (error) {
      st.banner = { text: formatError(error), retryKind: null, retryId: null };
      renderBanner();
    } finally {
      renderSendState();
    }
  }

  function retryBanner() {
    const { retryKind, retryId } = st.banner;
    if (retryKind === "send" && st.lastAttempt && !st.lastAttempt.sent && !st.sending && !st.run.active) {
      const input = $("chat-input");
      if (input && !input.value.trim()) {
        input.value = st.lastAttempt.text;
        autoGrowInput();
        persistDraft();
      }
      st.banner = { text: "", retryKind: null, retryId: null };
      renderBanner();
      renderSendState();
      void sendMessage();
    } else if (retryKind === "load" && retryId) {
      st.banner = { text: "", retryKind: null, retryId: null };
      renderBanner();
      st.loadingDetail = true;
      renderMessages({ forceScroll: false });
      void loadConversationDetail(retryId);
    } else if (st.banner.retryKind) {
      st.banner = { text: "", retryKind: null, retryId: null };
      renderBanner();
    }
  }

  function editFailedQuestion() {
    const text = st.banner && st.banner.editText ? st.banner.editText : "";
    if (!text) return;
    st.banner = { text: "", retryKind: null, retryId: null };
    setChatInputValue(text);
    persistDraft();
    renderBanner();
    renderSendState();
    focusInput();
    const input = $("chat-input");
    if (input) {
      try {
        input.setSelectionRange(text.length, text.length);
      } catch (error) {
        // Selection is a convenience.
      }
    }
  }

  async function onTitleCommit() {
    if (!st.conversationId) return;
    const input = $("chat-title-input");
    if (!input) return;
    const next = input.value.trim();
    const convo = currentConversation();
    const current = convo && convo.title ? convo.title : "";
    if (!next) {
      input.value = current;
      return;
    }
    if (next === current) return;
    try {
      const updated = await invokeCore("conversation_rename", { id: st.conversationId, title: next });
      if (updated && updated.id) {
        updateConversationLocal(updated);
        if (st.detail) st.detail.conversation = updated;
        renderHeader();
        renderSidebar();
        setSaveStatus("Title saved.");
        void refreshConversations(false);
      }
    } catch (error) {
      input.value = current;
      st.banner = { text: formatError(error), retryKind: null, retryId: null };
      renderBanner();
    }
  }

  async function onProjectChange() {
    const select = $("chat-project-select");
    if (!select) return;
    const value = select.value || null;
    closeDockedArtifactPane();
    if (!st.conversationId) {
      persistDraft();
      persistSelection();
      st.projectContextId = value;
      const key = newChatKey(st.projectContextId);
      restoreSelection(key);
      restoreDraft(key);
      renderHeader();
      renderComposer();
      renderMessages({ forceScroll: false });
      return;
    }
    try {
      const updated = await invokeCore("conversation_move", {
        id: st.conversationId,
        projectId: value
      });
      if (updated && updated.id) {
        updateConversationLocal(updated);
        if (st.detail) st.detail.conversation = updated;
        renderHeader();
        renderComposer();
        renderSidebar();
        setSaveStatus("Project updated.");
        void refreshConversations(false);
      }
    } catch (error) {
      renderHeader();
      st.banner = { text: formatError(error), retryKind: null, retryId: null };
      renderBanner();
    }
  }

  async function deleteConversationById(id, title, opener) {
    if (!id || st.deleteBusy) return false;
    const convo =
      st.conversations.find((item) => item && item.id === id) ||
      (st.conversationId === id ? currentConversation() : null);
    const name = title || (convo && convo.title) || "this chat";
    st.menuConversationId = null;
    st.renamingId = null;
    renderSidebar();
    let returnFocus = opener || null;
    if (st.conversationId !== id) {
      const freshMenuBtn = document.querySelector(
        `.sidebar-conv-row[data-conversation-id="${cssEscape(id)}"] .sidebar-conv-menu-btn`
      );
      if (freshMenuBtn) returnFocus = freshMenuBtn;
    }
    let confirmed = false;
    if (window.OpenPeaksDialog && typeof window.OpenPeaksDialog.confirm === "function") {
      confirmed = await window.OpenPeaksDialog.confirm({
        title: "Delete chat?",
        message: `Delete "${name}"? This cannot be undone. Its artifacts are kept in Artifacts.`,
        confirmLabel: "Delete",
        cancelLabel: "Cancel",
        danger: true,
        opener: returnFocus
      });
    }
    if (!confirmed) return false;
    st.deleteBusy = true;
    st.menuConversationId = null;
    st.renamingId = null;
    if (st.conversationId === id) renderHeader();
    renderSidebar();
    try {
      await invokeCore("conversation_delete", { id });
      st.conversations = st.conversations.filter((item) => item && item.id !== id);
      st.deleteBusy = false;
      writeStorage(SELECTION_PREFIX + id, null);
      clearDraftFor(id);
      if (st.conversationId === id) {
        newChat();
        setSaveStatus("Chat deleted.");
      } else {
        renderSidebar();
        renderHeader();
      }
      void refreshConversations(false);
      return true;
    } catch (error) {
      st.deleteBusy = false;
      renderHeader();
      renderSidebar();
      st.banner = { text: formatError(error), retryKind: null, retryId: null };
      renderBanner();
      return false;
    }
  }

  function onDeleteConversation() {
    if (!st.conversationId || st.deleteBusy) return;
    const btn = $("chat-delete");
    const convo = currentConversation();
    void deleteConversationById(
      st.conversationId,
      convo && convo.title ? convo.title : "this chat",
      btn
    );
  }

  /* ---------- Dictation ---------- */

  async function onMicClick() {
    const d = st.dictation;
    if (d.busy) return;
    if (d.recording) {
      await stopChatDictation();
      return;
    }
    if (d.transcribing) return;
    if (!state.speech.loaded) {
      try {
        applySpeechStatus(await invokeCore("speech_model_status", {}));
      } catch (error) {
        d.status = formatError(error);
        d.error = true;
        renderDictation();
        return;
      }
    }
    if (!state.speech.downloaded) {
      if (state.speech.downloading || state.speech.downloadPending) {
        d.status = "The dictation model is still downloading. Wait for it to finish, then dictate.";
      } else {
        d.status = "Download the dictation model in Settings to dictate.";
      }
      d.error = false;
      renderDictation();
      return;
    }
    d.busy = true;
    d.status = "";
    d.error = false;
    renderDictation();
    try {
      const status = await invokeCore("dictation_start", {});
      applySpeechStatus(status);
      state.speech.recording = true;
      d.recording = true;
    } catch (error) {
      d.recording = false;
      d.status = typeof speechErrorMessage === "function" ? speechErrorMessage(error) : formatError(error);
      d.error = true;
    } finally {
      d.busy = false;
      renderDictation();
      if (typeof renderSpeech === "function") renderSpeech();
    }
  }

  async function stopChatDictation() {
    const d = st.dictation;
    if (d.busy) return;
    d.busy = true;
    d.recording = false;
    d.transcribing = true;
    d.status = "Transcribing…";
    d.error = false;
    renderDictation();
    try {
      const result = await invokeCore("dictation_stop", {});
      const text = result && typeof result.text === "string" ? result.text.trim() : "";
      if (text) {
        d.status = "";
        appendInputText(text);
      } else {
        d.status = "No speech detected. Try again.";
      }
    } catch (error) {
      d.status = typeof speechErrorMessage === "function" ? speechErrorMessage(error) : formatError(error);
      d.error = true;
    } finally {
      d.transcribing = false;
      d.recording = false;
      d.busy = false;
      state.speech.recording = false;
      state.speech.transcribing = false;
      try {
        applySpeechStatus(await invokeCore("speech_model_status", {}));
      } catch (error) {
        // Keep the dictation result already shown.
      }
      renderDictation();
      renderSendState();
      if (typeof renderSpeech === "function") renderSpeech();
    }
  }

  async function cancelChatDictation() {
    const d = st.dictation;
    if (d.busy || !d.recording) return;
    d.busy = true;
    renderDictation();
    try {
      applySpeechStatus(await invokeCore("dictation_cancel", {}));
      d.recording = false;
      d.transcribing = false;
      d.status = "";
      d.error = false;
      state.speech.recording = false;
      state.speech.transcribing = false;
    } catch (error) {
      d.status = typeof speechErrorMessage === "function" ? speechErrorMessage(error) : formatError(error);
      d.error = true;
    } finally {
      d.busy = false;
      renderDictation();
      renderSendState();
      if (typeof renderSpeech === "function") renderSpeech();
    }
  }

  /* ---------- Assistant events ---------- */

  function bufferEvent(payload) {
    st.buffer.push(payload);
    if (st.buffer.length > MAX_BUFFERED_EVENTS) st.buffer.splice(0, st.buffer.length - MAX_BUFFERED_EVENTS);
  }

  function flushBuffered(conversationId) {
    if (!st.buffer.length) return;
    const matching = [];
    const rest = [];
    for (const payload of st.buffer) {
      if (payload && payload.conversation_id === conversationId) matching.push(payload);
      else rest.push(payload);
    }
    st.buffer = rest;
    for (const payload of matching) processRunEvent(payload);
  }

  function ensureLive(payload) {
    if (!st.live) st.live = { text: "", tools: [], startedAt: Date.now() };
    if (!st.live.startedAt) st.live.startedAt = Date.now();
    const wasActive = st.run.active;
    if (!st.run.active) {
      st.run = {
        active: true,
        runId: payload.run_id || null,
        conversationId: payload.conversation_id || st.conversationId,
        athleteIds: st.pending && Array.isArray(st.pending.athleteIds) ? st.pending.athleteIds.slice() : []
      };
    }
    if (!st.run.runId && payload.run_id) st.run.runId = payload.run_id;
    if (!st.run.conversationId && payload.conversation_id) st.run.conversationId = payload.conversation_id;
    if (!Array.isArray(st.run.athleteIds)) st.run.athleteIds = [];
    if (!wasActive) {
      if (st.run.conversationId) st.cancelledRunDurations.delete(st.run.conversationId);
      startToolClock();
      if (st.run.conversationId) setConversationRunning(st.run.conversationId, true);
      renderSendState();
      renderMessages({ forceScroll: false });
    }
  }

  function handleRunningEvent(payload) {
    if (!payload || !payload.type) return;
    if (payload.type === "text_delta") {
      ensureLive(payload);
      st.live.text = (st.live.text || "") + String(payload.delta || "");
      updateLiveTextDom();
      return;
    }
    if (payload.type === "tool_started") {
      ensureLive(payload);
      const existing = st.live.tools.find((tool) => tool.call_id === payload.call_id);
      if (existing) {
        existing.name = payload.name || existing.name;
        existing.summary = payload.summary || existing.summary;
        existing.progress = "";
        if (existing.state !== "done") {
          existing.state = "running";
          existing.ok = null;
        }
      } else {
        st.live.tools.push({
          call_id: payload.call_id,
          name: payload.name || "tool",
          summary: payload.summary || "",
          progress: "",
          state: "running",
          ok: null
        });
      }
      renderMessages({ forceScroll: false });
      return;
    }
    if (payload.type === "tool_progress") {
      ensureLive(payload);
      const progress = payload.summary ? String(payload.summary) : "";
      const existing = st.live.tools.find((tool) => tool.call_id === payload.call_id);
      if (existing) {
        existing.progress = progress;
        if (existing.state !== "done") {
          existing.state = "running";
          existing.ok = null;
        }
      } else {
        const stored = storedToolCall(payload.call_id);
        st.live.tools.push({
          call_id: payload.call_id,
          name: stored && stored.name ? stored.name : payload.name || "tool",
          input: stored ? stored.input : null,
          summary: "",
          progress,
          state: "running",
          ok: null
        });
      }
      updateLiveStepDom();
      return;
    }
    if (payload.type === "tool_finished") {
      ensureLive(payload);
      const existing = st.live.tools.find((tool) => tool.call_id === payload.call_id);
      if (existing) {
        existing.name = payload.name || existing.name;
        existing.summary = payload.summary || existing.summary;
        existing.state = "done";
        existing.ok = Boolean(payload.ok);
      } else {
        st.live.tools.push({
          call_id: payload.call_id,
          name: payload.name || "tool",
          summary: payload.summary || "",
          progress: "",
          state: "done",
          ok: Boolean(payload.ok)
        });
      }
      renderMessages({ forceScroll: false });
      return;
    }
    if (payload.type === "message") {
      const message = payload.message;
      if (!message) return;
      const added = addMessageIfNew(message);
      if (added && message.role === "assistant") {
        pruneLiveCoveredByMessage(message);
      }
      renderMessages({ forceScroll: false });
      return;
    }
    if (payload.type === "approval") {
      if (payload.approval) {
        upsertApproval(payload.approval);
        renderMessages({ forceScroll: false });
      }
      return;
    }
    if (payload.type === "artifact") {
      if (payload.artifact) {
        const isNew = !st.artifacts.some((item) => item && item.id === payload.artifact.id);
        noteArtifactUpdated(payload.artifact);
        updateArtifact(payload.artifact);
        renderMessages({ forceScroll: false });
        if (isNew) maybeAutoOpenArtifact(payload.artifact);
      }
      return;
    }
    if (payload.type === "done") {
      void finishRun(payload);
    }
  }

  function pruneLiveCoveredByMessage(message) {
    if (!st.live) return;
    const blocks = Array.isArray(message.blocks) ? message.blocks : [];
    const persistedText = blocks
      .filter((block) => block && block.type === "text" && typeof block.text === "string")
      .map((block) => block.text)
      .join("");
    const liveText = st.live.text || "";
    if (liveText && persistedText && (persistedText.includes(liveText) || liveText.includes(persistedText))) {
      st.live.text = "";
    }
    // Live tools stay in st.live.tools and are matched by call_id against stored tool calls on render.
  }

  function lastUserQuestionText() {
    if (st.pending && st.pending.text) return st.pending.text;
    const messages = st.messages
      .slice()
      .sort((a, b) => (Number(a && a.seq) || 0) - (Number(b && b.seq) || 0));
    for (let index = messages.length - 1; index >= 0; index -= 1) {
      const message = messages[index];
      if (!message || message.role !== "user") continue;
      const blocks = Array.isArray(message.blocks) ? message.blocks : [];
      const text = blocks
        .filter((block) => block && block.type === "text" && typeof block.text === "string")
        .map((block) => block.text)
        .join("\n")
        .trim();
      if (text) return text;
    }
    if (st.lastAttempt && st.lastAttempt.text) return st.lastAttempt.text;
    return "";
  }

  function failedReplyBanner(question) {
    return {
      text: "OpenPeaks couldn't finish this reply. Edit your question and try again.",
      retryKind: null,
      retryId: null,
      editText: question || ""
    };
  }

  async function finishRun(payload) {
    const conversationId = payload.conversation_id || st.conversationId;
    const epoch = st.epoch;
    const status = payload.status || "completed";
    const failedQuestion = status === "failed" ? lastUserQuestionText() : "";
    const liveStartedAt = st.live && st.live.startedAt ? st.live.startedAt : 0;
    st.sending = false;
    st.pending = null;
    st.run = freshRun();
    st.live = null;
    stopToolClock();
    if (conversationId && status === "cancelled") {
      if (liveStartedAt) {
        const duration = Math.max(1, Math.round((Date.now() - liveStartedAt) / 1000));
        if (Number.isFinite(duration)) st.cancelledRunDurations.set(conversationId, duration);
      } else {
        st.cancelledRunDurations.delete(conversationId);
      }
    }
    if (conversationId) setConversationRunning(conversationId, false);
    if (status === "failed") {
      st.banner = failedReplyBanner(failedQuestion);
    } else {
      // Cancelled runs persist an assistant message "Stopped by you." in the transcript.
      st.banner = { text: "", retryKind: null, retryId: null };
    }
    renderComposer();
    renderMessages({ forceScroll: false });
    renderBanner();
    void refreshConversations(false);
    if (conversationId && epoch === st.epoch && st.conversationId === conversationId) {
      await loadConversationDetail(conversationId, { keepLive: false, keepError: true });
      if (epoch === st.epoch) {
        renderHeader();
        renderComposer();
        renderMessages({ forceScroll: false });
        renderBanner();
        if (status === "failed") {
          // Keep the friendly banner even if the detail reload succeeded.
          st.banner = failedReplyBanner(failedQuestion);
          renderBanner();
        }
      }
    }
  }

  function processRunEvent(payload) {
    if (!payload || !payload.type) return;
    if (payload.conversation_id && st.conversationId !== payload.conversation_id) return;
    if (st.run.runId && payload.run_id && payload.run_id !== st.run.runId) return;
    if (st.run.active && payload.run_id && !st.run.runId) st.run.runId = payload.run_id;
    handleRunningEvent(payload);
  }

  function handleEvent(payload) {
    if (!payload || typeof payload !== "object") return;
    if (payload.type === "task_run") {
      if (window.OpenPeaksScheduled && typeof window.OpenPeaksScheduled.onTaskRun === "function") {
        window.OpenPeaksScheduled.onTaskRun(payload);
      }
      return;
    }
    if (payload.type === "conversation") {
      if (payload.conversation) {
        updateConversationLocal(payload.conversation);
        renderSidebar();
        renderHeader();
      }
      return;
    }
    const builderApprovalEvent = payload.type === "approval" && !payload.run_id;
    if (
      payload.conversation_id &&
      !builderApprovalEvent &&
      [
        "text_delta",
        "tool_started",
        "tool_progress",
        "tool_finished",
        "message",
        "approval",
        "artifact"
      ].includes(payload.type)
    ) {
      setConversationRunning(payload.conversation_id, true);
    }
    if (payload.type === "artifact" && payload.artifact) {
      const isNew = !st.artifacts.some((item) => item && item.id === payload.artifact.id);
      noteArtifactUpdated(payload.artifact);
      if (!payload.conversation_id || payload.conversation_id === st.conversationId) {
        updateArtifact(payload.artifact);
        renderMessages({ forceScroll: false });
        if (isNew) maybeAutoOpenArtifact(payload.artifact);
      }
      return;
    }
    if (payload.type === "approval" && payload.approval) {
      if (!payload.conversation_id || payload.conversation_id === st.conversationId) {
        upsertApproval(payload.approval);
        renderMessages({ forceScroll: false });
      }
      return;
    }
    if (payload.type === "done") {
      if (payload.conversation_id) setConversationRunning(payload.conversation_id, false);
      if (payload.conversation_id && st.conversationId !== payload.conversation_id) {
        if (st.sending && !st.conversationId) {
          bufferEvent(payload);
        } else {
          void refreshConversations(false);
        }
        return;
      }
      if (st.run.runId && payload.run_id && payload.run_id !== st.run.runId) return;
      void finishRun(payload);
      return;
    }
    if (
      payload.type === "text_delta" ||
      payload.type === "tool_started" ||
      payload.type === "tool_progress" ||
      payload.type === "tool_finished" ||
      payload.type === "message"
    ) {
      if (payload.conversation_id && st.conversationId !== payload.conversation_id) {
        if (st.sending && !st.conversationId) {
          bufferEvent(payload);
        } else if (payload.type === "message") {
          void refreshConversations(false);
        }
        return;
      }
      if (st.run.runId && payload.run_id && payload.run_id !== st.run.runId) return;
      if (payload.type === "message") {
        // Messages may arrive as part of a run; ignore if not active unless no run is active.
      }
      handleRunningEvent(payload);
    }
  }

  function installEventListener() {
    if (st.listenerInstalled) return;
    const tauri = window.__TAURI__;
    const listen = tauri && tauri.event && tauri.event.listen;
    if (typeof listen !== "function") return;
    st.listenerInstalled = true;
    try {
      const pending = listen("assistant-event", (event) => {
        handleEvent(event && event.payload);
      });
      if (pending && typeof pending.catch === "function") pending.catch(() => {});
    } catch (error) {
      // Event bridge is unavailable; the view still works without live events.
    }
  }

  /* ---------- Public artifact updates and status hooks ---------- */

  function maybeAutoOpenArtifact(artifact) {
    if (!artifact || st.autoOpenedArtifact) return;
    if (state.activeTab !== "chat") return;
    if (!st.conversationId) return;
    if (artifact.conversation_id && artifact.conversation_id !== st.conversationId) return;
    st.autoOpenedArtifact = true;
    openChatArtifact(artifact);
  }

  function updateArtifact(artifact) {
    if (!artifact || !artifact.id) return;
    let changed = false;
    if (st.artifacts.some((item) => item && item.id === artifact.id)) {
      st.artifacts = st.artifacts.map((item) => (item && item.id === artifact.id ? artifact : item));
      changed = true;
    } else if (artifact.conversation_id && artifact.conversation_id === st.conversationId) {
      st.artifacts.push(artifact);
      changed = true;
    }
    if (changed) renderHeader();
  }

  function removeArtifact(id) {
    if (!id) return;
    const next = st.artifacts.filter((item) => item && item.id !== id);
    if (next.length !== st.artifacts.length) {
      st.artifacts = next;
      renderHeader();
    }
  }

  function onStatusChanged() {
    if (!st.initialized) return;
    renderComposer();
    renderHeader();
  }

  function refreshProjects() {
    st.projectsLoaded = false;
    st.projectsError = "";
    void loadProjects();
  }

  function bindDom() {
    const newChatBtn = $("new-chat");
    if (newChatBtn) {
      newChatBtn.addEventListener("click", () => {
        newChat();
        if (state.activeTab !== "chat") switchTab("chat");
      });
    }
    const titleInput = $("chat-title-input");
    if (titleInput) {
      titleInput.addEventListener("keydown", (event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          titleInput.blur();
        } else if (event.key === "Escape") {
          event.preventDefault();
          const convo = currentConversation();
          titleInput.value = convo && convo.title ? convo.title : "";
          titleInput.blur();
        }
      });
      titleInput.addEventListener("change", () => {
        void onTitleCommit();
      });
      titleInput.addEventListener("blur", () => {
        void onTitleCommit();
      });
    }
    const projectSelect = $("chat-project-select");
    if (projectSelect) {
      projectSelect.addEventListener("change", () => {
        void onProjectChange();
      });
    }
    const deleteBtn = $("chat-delete");
    if (deleteBtn) deleteBtn.addEventListener("click", () => void onDeleteConversation());

    window.addEventListener("resize", () => autoGrowInput());
    const input = $("chat-input");
    if (input) {
      input.addEventListener("input", () => {
        autoGrowInput();
        persistDraft();
        renderSendState();
        updateStartersVisibility();
      });
      input.addEventListener("keydown", (event) => {
        if (event.key !== "Enter") return;
        if (event.isComposing || event.keyCode === 229) return;
        if (event.shiftKey) return;
        event.preventDefault();
        void sendMessage();
      });
    }
    document.addEventListener("click", (event) => {
      if (!st.menuConversationId) return;
      const target = event.target;
      if (target && typeof target.closest === "function" && target.closest(".sidebar-conv-row")) return;
      st.menuConversationId = null;
      renderSidebar();
    });
    const conversationList = $("sidebar-conversation-list");
    if (conversationList) {
      conversationList.addEventListener("scroll", dismissRowMenuOnMove, { passive: true });
    }
    window.addEventListener("resize", dismissRowMenuOnMove);
    const form = $("chat-composer");
    if (form) {
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        void sendMessage();
      });
    }
    const stopBtn = $("chat-stop");
    if (stopBtn) stopBtn.addEventListener("click", () => void stopRun());
    const retryBtn = $("chat-retry");
    if (retryBtn) retryBtn.addEventListener("click", retryBanner);
    const editResendBtn = $("chat-edit-resend");
    if (editResendBtn) editResendBtn.addEventListener("click", editFailedQuestion);
    const modelSelect = $("chat-provider");
    if (modelSelect) {
      modelSelect.addEventListener("change", () => {
        const value = modelSelect.value;
        const match = enabledModels().find(
          (option) => modelKey(option.provider, option.id) === value
        );
        if (match) {
          st.model = { provider: match.provider, id: match.id };
          renderSendState();
        }
      });
    }
    const micBtn = $("chat-mic");
    if (micBtn) micBtn.addEventListener("click", () => void onMicClick());
    const micCancel = $("chat-mic-cancel");
    if (micCancel) micCancel.addEventListener("click", () => void cancelChatDictation());
    installChatScrollPin();
  }

  function watchActiveTab() {
    const chatTab = $("tab-chat");
    if (!chatTab || typeof MutationObserver !== "function") return;
    try {
      const observer = new MutationObserver(() => renderSidebar());
      observer.observe(chatTab, { attributes: true, attributeFilter: ["aria-selected"] });
    } catch (error) {
      // Without the observer the sidebar still updates on the next chat render.
    }
  }

  function init() {
    if (st.initialized) return;
    st.initialized = true;
    bindDom();
    watchActiveTab();
    installEventListener();
    const key = newChatKey(null);
    restoreSelection(key);
    restoreDraft(key);
    renderSidebar();
    renderHeader();
    renderComposer();
    renderMessages({ forceScroll: false });
    renderBanner();
    if (document.readyState === "loading") {
      document.addEventListener("DOMContentLoaded", () => {
        void refreshConversations(true);
        void loadProjects();
      });
    } else {
      void refreshConversations(true);
      void loadProjects();
    }
  }

  window.OpenPeaksChat = {
    init,
    render,
    newChat,
    openConversation,
    refreshConversations,
    refreshProjects,
    onStatusChanged,
    updateArtifact,
    removeArtifact,
    notifyApprovalUploadedFromBuilder
  };
})();
