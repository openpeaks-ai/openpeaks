"use strict";

(function () {
  const DELETE_CONFIRM =
    "Deleting this project removes its artifacts and scheduled tasks. Its chats are kept, but they leave this project.";

  const st = {
    initialized: false,
    items: null,
    loading: false,
    loaded: false,
    error: "",
    status: "",
    selectedId: null,
    formOpen: false,
    editingId: null,
    draft: emptyDraft(),
    saving: false,
    formError: "",
    picker: null,
    pickerEl: null,
    pickerSig: "",
    athleteHintEl: null,
    detail: {
      loading: false,
      error: "",
      conversations: null,
      tasks: null,
      artifacts: null,
      seq: 0
    }
  };

  function emptyDraft() {
    return { name: "", instructions: "", athletes: new Set() };
  }

  function $(id) {
    return document.getElementById(id);
  }

  const actionUi = { root: null, refreshBtn: null, newBtn: null };

  function ensureActionGroup() {
    let group =
      actionUi.root && actionUi.root.isConnected
        ? actionUi.root
        : document.querySelector(".page-head .projects-actions");
    if (!group) {
      const pageHead = document.querySelector(".page-head");
      if (!pageHead) return;
      group = h("div", { class: "page-action-group projects-actions" });
      pageHead.appendChild(group);
    }
    if (actionUi.root !== group) {
      group.replaceChildren();
      const refreshBtn = h("button", {
        class: "btn small project-refresh-btn",
        type: "button",
        text: "Refresh"
      });
      refreshBtn.addEventListener("click", () => void refresh());
      const newBtn = h("button", {
        class: "btn primary small project-new-btn",
        type: "button",
        text: "New project"
      });
      newBtn.addEventListener("click", () => openForm(null));
      group.appendChild(refreshBtn);
      group.appendChild(newBtn);
      actionUi.root = group;
      actionUi.refreshBtn = refreshBtn;
      actionUi.newBtn = newBtn;
    }
    actionUi.refreshBtn.disabled = st.loading;
  }

  function setStatus(text) {
    st.status = text || "";
    renderView();
  }

  function init() {
    if (st.initialized) return;
    st.initialized = true;
    renderView();
  }

  async function refresh() {
    st.loading = true;
    st.error = "";
    renderView();
    try {
      const list = await invokeCore("project_list", {});
      st.items = Array.isArray(list) ? list : [];
      st.loaded = true;
      if (st.selectedId && !st.items.some((item) => item && item.id === st.selectedId)) {
        st.selectedId = null;
        clearDetail();
      }
    } catch (error) {
      st.error = formatError(error);
      if (!st.items) st.items = [];
      st.loaded = true;
    } finally {
      st.loading = false;
      renderView();
    }
  }

  function clearDetail() {
    st.detail.loading = false;
    st.detail.error = "";
    st.detail.conversations = null;
    st.detail.tasks = null;
    st.detail.artifacts = null;
    st.detail.seq += 1;
  }

  function selectedProject() {
    if (!st.selectedId || !Array.isArray(st.items)) return null;
    return st.items.find((item) => item && item.id === st.selectedId) || null;
  }

  async function loadDetail(projectId) {
    if (!projectId) return;
    const seq = ++st.detail.seq;
    st.detail.loading = true;
    st.detail.error = "";
    st.detail.conversations = null;
    st.detail.tasks = null;
    st.detail.artifacts = null;
    renderView();
    try {
      const [conversations, tasks, artifacts] = await Promise.all([
        invokeCore("conversation_list", {}),
        invokeCore("task_list", {}),
        invokeCore("artifact_list", { projectId: projectId })
      ]);
      if (seq !== st.detail.seq || st.selectedId !== projectId) return;
      st.detail.conversations = Array.isArray(conversations)
        ? conversations.filter((item) => item && item.project_id === projectId)
        : [];
      st.detail.tasks = Array.isArray(tasks)
        ? tasks.filter((item) => item && item.project_id === projectId)
        : [];
      st.detail.artifacts = Array.isArray(artifacts) ? artifacts : [];
    } catch (error) {
      if (seq !== st.detail.seq || st.selectedId !== projectId) return;
      st.detail.error = formatError(error);
    } finally {
      if (seq === st.detail.seq && st.selectedId === projectId) {
        st.detail.loading = false;
        renderView();
      }
    }
  }

  function openProjectDetail(projectId) {
    if (!projectId) return;
    st.selectedId = projectId;
    st.formOpen = false;
    st.editingId = null;
    st.formError = "";
    if (!st.loaded && !st.loading) {
      void refresh().then(() => {
        if (st.selectedId === projectId) void loadDetail(projectId);
      });
    } else {
      void loadDetail(projectId);
    }
    renderView();
  }

  function openForm(project) {
    st.formOpen = true;
    st.formError = "";
    if (project) {
      st.editingId = project.id;
      st.draft = {
        name: project.name || "",
        instructions: project.instructions || "",
        athletes: new Set(
          (Array.isArray(project.athletes) ? project.athletes : [])
            .map((athlete) => athlete && athlete.athlete_id)
            .filter((id) => id !== undefined && id !== null)
        )
      };
    } else {
      st.editingId = null;
      st.draft = emptyDraft();
    }
    renderView();
    const nameInput = $("project-name");
    if (nameInput) nameInput.focus();
  }

  function closeForm() {
    destroyPicker();
    st.formOpen = false;
    st.editingId = null;
    st.formError = "";
    st.draft = emptyDraft();
    renderView();
  }

  function destroyPicker() {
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
  }

  function pickerAthleteList() {
    return projectAthleteOptions().map((option) => ({
      id: option.athlete_id,
      display_name: option.display_name
    }));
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

  function updatePickerInPlace() {
    if (!st.formOpen || !st.picker) return;
    const list = pickerAthleteList();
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

  function projectAthleteOptions() {
    const options = [];
    const seen = new Set();
    const roster = Array.isArray(state.tp.athletes) ? state.tp.athletes : [];
    for (const athlete of roster) {
      if (!athlete || athlete.id === undefined || athlete.id === null) continue;
      if (seen.has(athlete.id)) continue;
      seen.add(athlete.id);
      options.push({ athlete_id: athlete.id, display_name: athlete.display_name || `Athlete ${athlete.id}` });
    }
    if (st.editingId && Array.isArray(st.items)) {
      const editing = st.items.find((item) => item && item.id === st.editingId);
      if (editing && Array.isArray(editing.athletes)) {
        for (const athlete of editing.athletes) {
          if (!athlete || seen.has(athlete.athlete_id)) continue;
          seen.add(athlete.athlete_id);
          options.push({
            athlete_id: athlete.athlete_id,
            display_name: athlete.display_name || `Athlete ${athlete.athlete_id}`
          });
        }
      }
    }
    return options;
  }

  async function saveForm() {
    if (st.saving) return;
    const name = st.draft.name.trim();
    if (!name) {
      st.formError = "Enter a project name.";
      renderView();
      const input = $("project-name");
      if (input) input.focus();
      return;
    }
    const options = projectAthleteOptions();
    const athletes = [];
    for (const option of options) {
      if (st.draft.athletes.has(option.athlete_id)) {
        athletes.push({ athlete_id: option.athlete_id, display_name: option.display_name });
      }
    }
    st.saving = true;
    st.formError = "";
    renderView();
    try {
      const saved = await invokeCore("project_save", {
        id: st.editingId,
        input: {
          name,
          instructions: st.draft.instructions,
          athletes
        }
      });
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
        st.selectedId = saved.id;
        destroyPicker();
        st.formOpen = false;
        st.editingId = null;
        st.draft = emptyDraft();
        st.status = "Project saved.";
        if (window.OpenPeaksChat && typeof window.OpenPeaksChat.refreshProjects === "function") {
          window.OpenPeaksChat.refreshProjects();
        }
        void loadDetail(saved.id);
      }
    } catch (error) {
      st.formError = formatError(error);
    } finally {
      st.saving = false;
      renderView();
    }
  }

  function focusProjectList() {
    const firstTitle = document.querySelector("#projects-view .project-row-title");
    if (firstTitle) {
      firstTitle.focus();
      return;
    }
    const newBtn = document.querySelector(".page-head .projects-actions .project-new-btn");
    if (newBtn) newBtn.focus();
  }

  async function deleteProject(project, opener) {
    if (!project || !project.id) return;
    const name = project.name || "Untitled project";
    const confirmed = await window.OpenPeaksDialog.confirm({
      title: `Delete project “${name}”?`,
      message: DELETE_CONFIRM,
      confirmLabel: "Delete",
      danger: true,
      opener: opener || document.activeElement
    });
    if (!confirmed) return;
    st.error = "";
    try {
      await invokeCore("project_delete", { id: project.id });
      if (Array.isArray(st.items)) {
        st.items = st.items.filter((item) => item && item.id !== project.id);
      }
      if (st.selectedId === project.id) {
        st.selectedId = null;
        clearDetail();
        if (st.formOpen && st.editingId === project.id) {
          destroyPicker();
          st.formOpen = false;
          st.editingId = null;
          st.draft = emptyDraft();
        }
      }
      st.status = "Project deleted.";
      if (window.OpenPeaksChat) {
        if (typeof window.OpenPeaksChat.refreshProjects === "function") {
          window.OpenPeaksChat.refreshProjects();
        }
        if (typeof window.OpenPeaksChat.refreshConversations === "function") {
          void window.OpenPeaksChat.refreshConversations(false);
        }
      }
      renderView();
      focusProjectList();
    } catch (error) {
      st.error = formatError(error);
      renderView();
    }
  }

  function buildFormPanel() {
    destroyPicker();
    const panel = h("section", { class: "panel project-form-panel", "aria-label": st.editingId ? "Edit project" : "New project" });
    const head = h("div", { class: "section-head" });
    head.appendChild(h("h2", { text: st.editingId ? "Edit project" : "New project" }));
    panel.appendChild(head);

    const nameInput = h("input", {
      id: "project-name",
      type: "text",
      value: st.draft.name,
      placeholder: "Project name",
      "aria-label": "Project name",
      maxlength: "200"
    });
    nameInput.addEventListener("input", () => {
      st.draft.name = nameInput.value;
      if (st.formError) {
        st.formError = "";
        const errorEl = panel.querySelector(".form-error");
        if (errorEl) errorEl.textContent = "";
      }
    });
    panel.appendChild(
      h("label", { class: "field", for: "project-name" }, h("span", { class: "field-label", text: "Name" }), nameInput)
    );

    const instructionsInput = h("textarea", {
      id: "project-instructions",
      rows: "4",
      placeholder: "Instructions the assistant should follow for this project…",
      "aria-label": "Project instructions"
    });
    instructionsInput.value = st.draft.instructions;
    instructionsInput.addEventListener("input", () => {
      st.draft.instructions = instructionsInput.value;
    });
    panel.appendChild(
      h(
        "label",
        { class: "field", for: "project-instructions" },
        h("span", { class: "field-label", text: "Instructions" }),
        instructionsInput
      )
    );

    const athleteGroup = h("div", { class: "field" });
    athleteGroup.appendChild(h("span", { class: "field-label", text: "Athletes" }));
    const pickerEl = h("div");
    athleteGroup.appendChild(pickerEl);
    const hintEl = h("p", { class: "hint", text: "" });
    athleteGroup.appendChild(hintEl);
    panel.appendChild(athleteGroup);

    const athletes = pickerAthleteList();
    st.pickerEl = pickerEl;
    st.pickerSig = athleteSig(athletes);
    st.athleteHintEl = hintEl;
    st.picker = window.OpenPeaksAthletes.mount(pickerEl, {
      athletes,
      selected: Array.from(st.draft.athletes),
      maxChips: 3,
      label: "Project athletes",
      emptyText: "No athletes selected",
      onChange(ids) {
        st.draft.athletes = new Set(ids);
      }
    });
    updateAthleteHint();

    panel.appendChild(h("p", { class: "error form-error", role: "alert", text: st.formError || "" }));

    const actions = h("div", { class: "row compact" });
    const saveBtn = h("button", {
      class: "btn primary",
      type: "button",
      text: st.saving ? "Saving…" : "Save project",
      disabled: st.saving
    });
    saveBtn.addEventListener("click", () => void saveForm());
    const cancelBtn = h("button", { class: "btn", type: "button", text: "Cancel", disabled: st.saving });
    cancelBtn.addEventListener("click", closeForm);
    actions.appendChild(saveBtn);
    actions.appendChild(cancelBtn);
    panel.appendChild(actions);

    return panel;
  }

  function buildProjectRow(project) {
    const active = project.id === st.selectedId;
    const athletes = Array.isArray(project.athletes) ? project.athletes : [];
    const row = h("article", {
      class: `project-row${active ? " selected" : ""}`,
      dataset: { projectId: project.id }
    });
    const main = h("div", { class: "project-row-main" });
    const titleBtn = h("button", {
      class: "project-row-title link-btn",
      type: "button",
      text: project.name || "Untitled project"
    });
    titleBtn.addEventListener("click", () => openProjectDetail(project.id));
    main.appendChild(titleBtn);
    main.appendChild(
      h("p", {
        class: "muted project-row-meta",
        text: `${athletes.length} athlete${athletes.length === 1 ? "" : "s"} · Updated ${uiFormatDateTime(project.updated_at)}`
      })
    );
    row.appendChild(main);

    const actions = h("div", { class: "row compact" });
    const openBtn = h("button", { class: "btn small", type: "button", text: "Open" });
    openBtn.addEventListener("click", () => openProjectDetail(project.id));
    const editBtn = h("button", { class: "btn small", type: "button", text: "Edit" });
    editBtn.addEventListener("click", () => {
      st.selectedId = project.id;
      openForm(project);
    });
    const deleteBtn = h("button", { class: "btn small", type: "button", text: "Delete" });
    deleteBtn.addEventListener("click", () => void deleteProject(project, deleteBtn));
    actions.appendChild(openBtn);
    actions.appendChild(editBtn);
    actions.appendChild(deleteBtn);
    row.appendChild(actions);
    return row;
  }

  function buildDetailPanel(project) {
    const panel = h("section", { class: "panel project-detail-panel", "aria-label": `Project ${project.name || ""}` });
    const head = h("div", { class: "section-head" });
    head.appendChild(h("h2", { text: project.name || "Untitled project" }));
    const headActions = h("div", { class: "row compact" });
    const newChatBtn = h("button", { class: "btn primary small", type: "button", text: "New chat in project" });
    newChatBtn.addEventListener("click", () => {
      if (window.OpenPeaksChat) window.OpenPeaksChat.newChat(project.id);
      switchTab("chat");
    });
    const editBtn = h("button", { class: "btn small", type: "button", text: "Edit" });
    editBtn.addEventListener("click", () => openForm(project));
    const deleteBtn = h("button", { class: "btn small", type: "button", text: "Delete" });
    deleteBtn.addEventListener("click", () => void deleteProject(project, deleteBtn));
    headActions.appendChild(newChatBtn);
    headActions.appendChild(editBtn);
    headActions.appendChild(deleteBtn);
    head.appendChild(headActions);
    panel.appendChild(head);

    const instructions = h("p", {
      class: project.instructions ? "project-instructions" : "muted",
      text: project.instructions || "No instructions."
    });
    panel.appendChild(instructions);

    const athletes = Array.isArray(project.athletes) ? project.athletes : [];
    const athleteRow = h("div", { class: "chip-row project-athletes" });
    if (athletes.length === 0) {
      athleteRow.appendChild(h("span", { class: "muted", text: "No linked athletes." }));
    } else {
      for (const athlete of athletes) {
        athleteRow.appendChild(
          h("span", {
            class: "chip chip-static",
            text: athlete.display_name || `Athlete ${athlete.athlete_id}`
          })
        );
      }
    }
    panel.appendChild(athleteRow);

    if (st.detail.loading) {
      panel.appendChild(h("p", { class: "muted", text: "Loading project details…" }));
      return panel;
    }
    if (st.detail.error) {
      const retry = h("button", { class: "btn small", type: "button", text: "Try again" });
      retry.addEventListener("click", () => void loadDetail(project.id));
      panel.appendChild(
        h("div", { class: "detail-error" }, h("p", { class: "error", text: st.detail.error }), retry)
      );
      return panel;
    }

    // Chats
    const chatsSection = h("section", { class: "detail-section" });
    chatsSection.appendChild(h("h3", { text: "Chats" }));
    const chats = Array.isArray(st.detail.conversations) ? st.detail.conversations : [];
    if (chats.length === 0) {
      chatsSection.appendChild(h("p", { class: "muted", text: "No chats in this project yet." }));
    } else {
      const list = h("div", { class: "detail-list" });
      for (const convo of chats) {
        if (!convo) continue;
        const btn = h(
          "button",
          { class: "detail-row-btn", type: "button" },
          h("span", { class: "detail-row-title", text: convo.title || "Untitled chat" }),
          h("span", {
            class: "detail-row-meta muted",
            text: `Updated ${uiFormatDateTime(convo.updated_at)}`
          })
        );
        btn.addEventListener("click", () => {
          if (window.OpenPeaksChat) void window.OpenPeaksChat.openConversation(convo.id);
          switchTab("chat");
        });
        list.appendChild(btn);
      }
      chatsSection.appendChild(list);
    }
    panel.appendChild(chatsSection);

    // Scheduled tasks
    const tasksSection = h("section", { class: "detail-section" });
    tasksSection.appendChild(h("h3", { text: "Scheduled tasks" }));
    const tasks = Array.isArray(st.detail.tasks) ? st.detail.tasks : [];
    if (tasks.length === 0) {
      tasksSection.appendChild(h("p", { class: "muted", text: "No scheduled tasks in this project." }));
    } else {
      const list = h("div", { class: "detail-list" });
      for (const task of tasks) {
        if (!task) continue;
        const scheduleText =
          window.OpenPeaksScheduled && typeof window.OpenPeaksScheduled.describeSchedule === "function"
            ? window.OpenPeaksScheduled.describeSchedule(task.schedule)
            : "Scheduled";
        const btn = h(
          "button",
          { class: "detail-row-btn", type: "button" },
          h("span", { class: "detail-row-title", text: task.title || "Untitled task" }),
          h("span", {
            class: "detail-row-meta muted",
            text: `${scheduleText}${task.enabled ? "" : " · Disabled"}`
          })
        );
        btn.addEventListener("click", () => {
          if (window.OpenPeaksScheduled && typeof window.OpenPeaksScheduled.openTask === "function") {
            window.OpenPeaksScheduled.openTask(task.id);
          }
          switchTab("scheduled");
        });
        list.appendChild(btn);
      }
      tasksSection.appendChild(list);
    }
    panel.appendChild(tasksSection);

    // Artifacts
    const artifactsSection = h("section", { class: "detail-section" });
    artifactsSection.appendChild(h("h3", { text: "Artifacts" }));
    const artifacts = Array.isArray(st.detail.artifacts) ? st.detail.artifacts : [];
    if (artifacts.length === 0) {
      artifactsSection.appendChild(h("p", { class: "muted", text: "No artifacts in this project yet." }));
    } else {
      const list = h("div", { class: "detail-list" });
      for (const artifact of artifacts) {
        if (!artifact) continue;
        const kind = artifact.spec && artifact.spec.kind ? artifact.spec.kind : "";
        const btn = h(
          "button",
          { class: "detail-row-btn", type: "button" },
          h("span", { class: "detail-row-title", text: artifact.title || "Untitled artifact" }),
          h("span", {
            class: "detail-row-meta muted",
            text: `${uiKindLabel(kind)} · v${artifact.version != null ? artifact.version : "—"} · Updated ${uiFormatDateTime(artifact.updated_at)}`
          })
        );
        btn.addEventListener("click", () => openArtifactPane(artifact));
        list.appendChild(btn);
      }
      artifactsSection.appendChild(list);
    }
    panel.appendChild(artifactsSection);
    return panel;
  }

  function renderView() {
    ensureActionGroup();
    const root = $("projects-view");
    if (!root) return;
    root.replaceChildren();

    if (st.status || st.error) {
      const notes = h("div", { class: "view-notes" });
      if (st.status) notes.appendChild(h("p", { class: "muted", role: "status", text: st.status }));
      if (st.error) notes.appendChild(h("p", { class: "error", role: "alert", text: st.error }));
      root.appendChild(notes);
    }

    if (st.formOpen) root.appendChild(buildFormPanel());

    if (st.loading && !st.items) {
      root.appendChild(h("section", { class: "panel" }, h("p", { class: "muted empty-state", text: "Loading projects…" })));
      return;
    }
    if (st.error && (!st.items || st.items.length === 0)) {
      const retry = h("button", { class: "btn small", type: "button", text: "Try again" });
      retry.addEventListener("click", () => void refresh());
      root.appendChild(
        h("section", { class: "panel" }, h("p", { class: "error", text: st.error }), retry)
      );
      return;
    }

    const project = selectedProject();
    if (project) root.appendChild(buildDetailPanel(project));

    const listPanel = h("section", { class: "panel", "aria-label": "Project list" });
    if (!Array.isArray(st.items) || st.items.length === 0) {
      listPanel.appendChild(
        h("p", {
          class: "muted empty-state",
          text: "No projects yet. Create one to group chats, artifacts and scheduled tasks."
        })
      );
    } else {
      const list = h("div", { class: "project-list" });
      for (const item of st.items) {
        if (item) list.appendChild(buildProjectRow(item));
      }
      listPanel.appendChild(list);
    }
    root.appendChild(listPanel);
  }

  function render() {
    if (!st.initialized) init();
    if (!st.loaded && !st.loading) {
      void refresh();
      return;
    }
    renderView();
    if (st.selectedId && !st.detail.loading && st.detail.conversations === null && !st.detail.error) {
      void loadDetail(st.selectedId);
    }
  }

  function onStatusChanged() {
    if (!st.initialized) return;
    if (st.formOpen) updatePickerInPlace();
  }

  window.OpenPeaksProjects = {
    init,
    render,
    openProject: openProjectDetail,
    onStatusChanged
  };
})();
