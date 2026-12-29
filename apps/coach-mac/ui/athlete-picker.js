/*
 * OpenPeaksAthletes — searchable, keyboard-driven athlete picker.
 * One context row: removable chips for selected athletes (max 3, then +N) and
 * an "Add athlete" button that opens a searchable popover (Selected, Project,
 * Recent, All A–Z). Used by the chat composer and by project/task forms.
 * Standalone: no dependency on app.js globals.
 */
"use strict";

(function () {
  const RECENT_KEY = "openpeaks.athletes.recent";
  const RECENT_LIMIT = 8;
  let instanceSeq = 0;

  function normalize(value) {
    return String(value === undefined || value === null ? "" : value)
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase()
      .trim();
  }

  function athleteName(athlete) {
    if (!athlete) return "Unnamed athlete";
    const name = String(athlete.display_name || athlete.name || "").trim();
    return name || "Unnamed athlete";
  }

  function readRecent() {
    try {
      const raw = JSON.parse(window.localStorage.getItem(RECENT_KEY) || "[]");
      return Array.isArray(raw) ? raw.filter((id) => typeof id === "number") : [];
    } catch (error) {
      return [];
    }
  }

  function rememberRecent(id) {
    try {
      const recent = readRecent().filter((item) => item !== id);
      recent.unshift(id);
      window.localStorage.setItem(RECENT_KEY, JSON.stringify(recent.slice(0, RECENT_LIMIT)));
    } catch (error) {
      // Recent history is a convenience only.
    }
  }

  function toIdSet(value) {
    const ids = new Set();
    if (value instanceof Set) {
      for (const id of value) if (typeof id === "number") ids.add(id);
      return ids;
    }
    if (Array.isArray(value)) {
      for (const id of value) if (typeof id === "number") ids.add(id);
    }
    return ids;
  }

  /*
   * container: element that receives the picker
   * options: {
   *   athletes: [{id, display_name}],
   *   selected: number[] | Set<number>,
   *   projectIds?: number[],
   *   emptyText?: string,
   *   maxChips?: number (default 3),
   *   label?: string (aria-label, default "Athletes"),
   *   onChange?: (ids: number[]) => void
   * }
   * Returns { setSelected, setAthletes, setProjectIds, focusAdd, close, destroy }.
   */
  function mount(container, options) {
    const opts = options || {};
    let athletes = Array.isArray(opts.athletes) ? opts.athletes.slice() : [];
    let selected = toIdSet(opts.selected);
    let projectIds = Array.isArray(opts.projectIds) ? opts.projectIds.slice() : [];
    const maxChips = typeof opts.maxChips === "number" ? opts.maxChips : 3;
    const emptyText = opts.emptyText || "No athlete selected";
    const onChange = typeof opts.onChange === "function" ? opts.onChange : null;
    const idPrefix = "athlete-picker-" + ++instanceSeq;
    const listId = idPrefix + "-list";
    const searchId = idPrefix + "-search";
    let open = false;
    let query = "";
    let activeId = null;
    let visibleOptions = [];

    container.replaceChildren();
    container.classList.add("athlete-picker");
    if (opts.label) container.setAttribute("aria-label", opts.label);

    const row = document.createElement("div");
    row.className = "athlete-picker-row";
    const popover = document.createElement("div");
    popover.className = "athlete-picker-popover";
    popover.hidden = true;

    const search = document.createElement("input");
    search.type = "search";
    search.id = searchId;
    search.className = "athlete-picker-search";
    search.placeholder = "Search athletes…";
    search.setAttribute("role", "combobox");
    search.setAttribute("aria-label", "Search athletes");
    search.setAttribute("aria-autocomplete", "list");
    search.setAttribute("aria-controls", listId);
    search.setAttribute("aria-expanded", "false");
    search.autocomplete = "off";
    search.spellcheck = false;

    const list = document.createElement("div");
    list.id = listId;
    list.className = "athlete-picker-list";
    list.setAttribute("role", "listbox");
    list.setAttribute("aria-multiselectable", "true");
    list.setAttribute("aria-label", "Athletes");

    popover.appendChild(search);
    popover.appendChild(list);

    let addButton = null;

    function byId(id) {
      return athletes.find((athlete) => athlete && athlete.id === id) || null;
    }

    function selectedIds() {
      const ids = [];
      for (const athlete of athletes) {
        if (selected.has(athlete.id)) ids.push(athlete.id);
      }
      for (const id of selected) if (!byId(id)) ids.push(id); // stale ids dropped by the caller on refresh
      return ids;
    }

    function changed(id, added) {
      if (added) rememberRecent(id);
      if (onChange) onChange(selectedIds());
    }

    function renderRow() {
      row.replaceChildren();
      const chosen = athletes.filter((athlete) => selected.has(athlete.id));
      const shown = chosen.slice(0, maxChips);
      for (const athlete of shown) {
        const chip = document.createElement("span");
        chip.className = "athlete-picker-chip";
        chip.dataset.athleteId = String(athlete.id);
        const name = document.createElement("span");
        name.className = "athlete-picker-chip-name";
        name.textContent = athleteName(athlete);
        const remove = document.createElement("button");
        remove.type = "button";
        remove.className = "athlete-picker-chip-remove";
        remove.textContent = "×";
        remove.setAttribute("aria-label", "Remove " + athleteName(athlete));
        remove.title = "Remove " + athleteName(athlete);
        remove.addEventListener("click", () => {
          selected.delete(athlete.id);
          changed(athlete.id, false);
          renderRow();
          renderList();
          if (addButton) addButton.focus();
        });
        chip.appendChild(name);
        chip.appendChild(remove);
        row.appendChild(chip);
      }
      if (chosen.length > maxChips) {
        const more = document.createElement("button");
        more.type = "button";
        more.className = "athlete-picker-more";
        const extra = chosen.length - maxChips;
        more.textContent = "+" + extra;
        more.setAttribute("aria-label", "Show all " + chosen.length + " selected athletes");
        more.addEventListener("click", () => openPopover());
        row.appendChild(more);
      }
      if (chosen.length === 0) {
        const empty = document.createElement("span");
        empty.className = "athlete-picker-empty";
        empty.textContent = emptyText;
        row.appendChild(empty);
      }
      addButton = document.createElement("button");
      addButton.type = "button";
      addButton.className = "btn small athlete-picker-add";
      addButton.textContent = "Add athlete";
      addButton.setAttribute("aria-haspopup", "listbox");
      addButton.setAttribute("aria-expanded", open ? "true" : "false");
      addButton.addEventListener("click", () => (open ? closePopover(true) : openPopover()));
      row.appendChild(addButton);
    }

    function optionRow(athlete) {
      const isSelected = selected.has(athlete.id);
      const option = document.createElement("button");
      option.type = "button";
      option.className = "athlete-picker-option";
      option.dataset.athleteId = String(athlete.id);
      option.id = idPrefix + "-opt-" + athlete.id;
      option.setAttribute("role", "option");
      option.setAttribute("aria-selected", isSelected ? "true" : "false");
      option.tabIndex = -1;
      if (activeId === athlete.id) option.classList.add("is-active");
      const name = document.createElement("span");
      name.textContent = athleteName(athlete);
      option.appendChild(name);
      if (isSelected) {
        const check = document.createElement("span");
        check.className = "athlete-picker-option-check";
        check.textContent = "✓";
        check.setAttribute("aria-hidden", "true");
        option.appendChild(check);
      }
      option.addEventListener("click", () => toggle(athlete.id));
      option.addEventListener("mousemove", () => {
        if (activeId !== athlete.id) setActive(athlete.id, false);
      });
      return option;
    }

    function section(title, items) {
      if (!items.length) return;
      const head = document.createElement("div");
      head.className = "athlete-picker-section";
      head.setAttribute("role", "presentation");
      head.textContent = title;
      list.appendChild(head);
      for (const athlete of items) list.appendChild(optionRow(athlete));
    }

    function renderList() {
      list.replaceChildren();
      visibleOptions = [];
      const needle = normalize(query);
      const sorted = athletes
        .filter((athlete) => athlete && athlete.id !== undefined && athlete.id !== null)
        .slice()
        .sort((a, b) => normalize(athleteName(a)).localeCompare(normalize(athleteName(b))));
      if (needle) {
        const matches = sorted.filter((athlete) => normalize(athleteName(athlete)).includes(needle));
        section("Matching", matches);
        visibleOptions = matches;
      } else {
        const selectedItems = sorted.filter((athlete) => selected.has(athlete.id));
        const seen = new Set(selectedItems.map((athlete) => athlete.id));
        const projectItems = sorted.filter((athlete) => projectIds.includes(athlete.id) && !seen.has(athlete.id));
        for (const athlete of projectItems) seen.add(athlete.id);
        const recentIds = readRecent();
        const recentItems = recentIds
          .map((id) => sorted.find((athlete) => athlete.id === id))
          .filter((athlete) => athlete && !seen.has(athlete.id));
        for (const athlete of recentItems) seen.add(athlete.id);
        const rest = sorted.filter((athlete) => !seen.has(athlete.id));
        section("Selected", selectedItems);
        section("Project", projectItems);
        section("Recent", recentItems);
        section("All athletes", rest);
        visibleOptions = selectedItems.concat(projectItems, recentItems, rest);
      }
      if (!visibleOptions.length) {
        const none = document.createElement("div");
        none.className = "athlete-picker-empty-list";
        none.textContent = athletes.length ? "No matching athletes" : "No athletes loaded";
        list.appendChild(none);
      }
      if (activeId === null || !visibleOptions.some((athlete) => athlete.id === activeId)) {
        activeId = visibleOptions.length ? visibleOptions[0].id : null;
      }
      highlight();
    }

    function highlight() {
      for (const option of list.querySelectorAll(".athlete-picker-option")) {
        const id = Number(option.dataset.athleteId);
        option.classList.toggle("is-active", id === activeId);
      }
      if (activeId === null) search.removeAttribute("aria-activedescendant");
      else search.setAttribute("aria-activedescendant", idPrefix + "-opt-" + activeId);
      const activeEl = activeId === null ? null : list.querySelector('[data-athlete-id="' + activeId + '"]');
      if (activeEl && typeof activeEl.scrollIntoView === "function") {
        activeEl.scrollIntoView({ block: "nearest" });
      }
    }

    function setActive(id) {
      activeId = id;
      highlight();
    }

    function toggle(id) {
      const adding = !selected.has(id);
      if (adding) selected.add(id);
      else selected.delete(id);
      changed(id, adding);
      renderRow();
      renderList();
      // Keep keyboard focus where the coach is working.
      if (open) search.focus();
    }

    function move(delta) {
      if (!visibleOptions.length) return;
      let index = visibleOptions.findIndex((athlete) => athlete.id === activeId);
      if (index < 0) index = 0;
      const next = (index + delta + visibleOptions.length) % visibleOptions.length;
      setActive(visibleOptions[next].id);
    }

    // The composer sits at the bottom of the window: open above it when there
    // is more room there, and cap the list to the room actually available.
    function positionPopover() {
      popover.classList.remove("athlete-picker-popover-above");
      list.style.height = "";
      const rowRect = row.getBoundingClientRect();
      const below = window.innerHeight - rowRect.bottom - 12;
      const above = rowRect.top - 12;
      // Lie about the height only enough to decide the side, then fix the
      // list height so filtering rows never moves the search box.
      const wanted = Math.min(360, list.scrollHeight + 64);
      if (below < wanted && above > below) {
        popover.classList.add("athlete-picker-popover-above");
      }
      const room = popover.classList.contains("athlete-picker-popover-above") ? above : below;
      const available = Math.max(120, Math.min(300, room - 64));
      const height = Math.min(available, Math.max(24, list.scrollHeight));
      list.style.height = height + "px";
    }

    function openPopover() {
      if (open) return;
      open = true;
      popover.hidden = false;
      if (addButton) addButton.setAttribute("aria-expanded", "true");
      search.value = query;
      search.setAttribute("aria-expanded", "true");
      renderList();
      positionPopover();
      search.focus();
    }

    function closePopover(focusButton) {
      if (!open) return;
      open = false;
      popover.hidden = true;
      query = "";
      search.value = "";
      popover.classList.remove("athlete-picker-popover-above");
      list.style.height = "";
      if (addButton) {
        addButton.setAttribute("aria-expanded", "false");
        if (focusButton) addButton.focus();
      }
      search.setAttribute("aria-expanded", "false");
    }

    search.addEventListener("input", () => {
      query = search.value;
      activeId = null;
      renderList();
    });
    search.addEventListener("keydown", (event) => {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        move(1);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        move(-1);
      } else if (event.key === "Enter") {
        event.preventDefault();
        if (activeId !== null) toggle(activeId);
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closePopover(true);
      } else if (event.key === "Tab") {
        closePopover(false);
      }
    });

    function onDocumentMouseDown(event) {
      if (!open) return;
      if (container.contains(event.target)) return;
      closePopover(false);
    }
    document.addEventListener("mousedown", onDocumentMouseDown, true);

    container.appendChild(row);
    container.appendChild(popover);
    renderRow();
    renderList();

    return {
      setSelected(ids) {
        selected = toIdSet(ids);
        renderRow();
        renderList();
      },
      setAthletes(list2) {
        athletes = Array.isArray(list2) ? list2.slice() : [];
        // Drop ids that are no longer in the roster.
        const known = new Set(athletes.map((athlete) => athlete && athlete.id));
        const before = Array.from(selected);
        for (const id of before) if (!known.has(id)) selected.delete(id);
        renderRow();
        renderList();
        if (before.length !== selected.size && onChange) onChange(selectedIds());
      },
      setProjectIds(ids) {
        projectIds = Array.isArray(ids) ? ids.slice() : [];
        renderList();
      },
      focusAdd() {
        if (addButton) addButton.focus();
      },
      close() {
        closePopover(false);
      },
      destroy() {
        document.removeEventListener("mousedown", onDocumentMouseDown, true);
        container.replaceChildren();
        container.classList.remove("athlete-picker");
      }
    };
  }

  window.OpenPeaksAthletes = {
    mount,
    normalize,
    matches(name, query) {
      return normalize(name).includes(normalize(query));
    }
  };
})();
