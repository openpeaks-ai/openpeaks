/*
 * OpenPeaksDialog — in-app confirmation dialog.
 * WKWebView never answers window.confirm(), so destructive actions use the
 * same show() + #app.inert pattern as the restart dialog.
 */
"use strict";

(function () {
  const active = { resolve: null, opener: null };

  function el(tag, props, children) {
    const node = document.createElement(tag);
    if (props) {
      for (const key of Object.keys(props)) {
        const value = props[key];
        if (value === undefined || value === null) continue;
        if (key === "text") node.textContent = String(value);
        else if (key === "class") node.className = value;
        else node.setAttribute(key, String(value));
      }
    }
    for (const child of children || []) if (child) node.appendChild(child);
    return node;
  }

  function finish(result) {
    const dialog = document.getElementById("confirm-dialog");
    const pending = active.resolve;
    const opener = active.opener;
    active.resolve = null;
    active.opener = null;
    if (dialog && dialog.open) dialog.close();
    const app = document.getElementById("app");
    if (app) app.inert = false;
    if (pending) pending(result);
    if (opener && typeof opener.focus === "function" && opener.isConnected) {
      try {
        opener.focus();
      } catch (error) {
        // The opener may be gone after a delete re-render.
      }
    }
  }

  function onKeyDown(event) {
    if (!active.resolve) return;
    const dialog = document.getElementById("confirm-dialog");
    if (!dialog || !dialog.open) return;
    if (event.key === "Escape") {
      event.preventDefault();
      finish(false);
      return;
    }
    if (event.key !== "Tab") return;
    const buttons = Array.from(dialog.querySelectorAll("button"));
    if (!buttons.length) return;
    const first = buttons[0];
    const last = buttons[buttons.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  /*
   * options: { title, message, detail?, confirmLabel = "Delete",
   *            cancelLabel = "Cancel", danger = true, opener? }
   * Resolves true when confirmed, false when cancelled or dismissed.
   */
  function confirm(options) {
    const opts = options || {};
    const dialog = document.getElementById("confirm-dialog");
    if (!dialog) return Promise.resolve(false);
    if (active.resolve) finish(false);
    if (!dialog.dataset.bound) {
      dialog.dataset.bound = "1";
      dialog.addEventListener("keydown", onKeyDown);
      document.addEventListener(
        "keydown",
        (event) => {
          if (event.key === "Escape" && active.resolve && dialog.open) {
            event.preventDefault();
            finish(false);
          }
        },
        true
      );
    }
    active.opener = opts.opener || document.activeElement || null;
    const titleId = "confirm-dialog-title";
    const confirmBtn = el("button", {
      id: "confirm-dialog-confirm",
      class: opts.danger === false ? "btn primary" : "btn danger",
      type: "button",
      text: opts.confirmLabel || "Delete"
    });
    confirmBtn.addEventListener("click", () => finish(true));
    const cancelBtn = el("button", {
      id: "confirm-dialog-cancel",
      class: "btn",
      type: "button",
      text: opts.cancelLabel || "Cancel"
    });
    cancelBtn.addEventListener("click", () => finish(false));
    const actions = el("div", {
      class: "row compact day-dialog-actions confirm-dialog-actions"
    }, [cancelBtn, confirmBtn]);
    const body = [el("h2", { id: titleId, text: opts.title || "Are you sure?" })];
    if (opts.message) body.push(el("p", { class: "confirm-dialog-message", text: opts.message }));
    if (opts.detail) body.push(el("p", { class: "muted confirm-dialog-detail", text: opts.detail }));
    body.push(actions);
    dialog.replaceChildren(el("div", { class: "day-dialog-body" }, body));
    const promise = new Promise((resolve) => {
      active.resolve = resolve;
    });
    dialog.show();
    const app = document.getElementById("app");
    if (app) app.inert = true;
    cancelBtn.focus();
    return promise;
  }

  window.OpenPeaksDialog = { confirm };
})();
