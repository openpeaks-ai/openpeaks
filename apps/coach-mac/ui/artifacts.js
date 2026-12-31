/*
 * OpenPeaksArtifacts — renders chart, dashboard and report artifacts.
 */
(function () {
  "use strict";

  var openTables = {};
  var EXPORT_CSS = [
    ":root{color-scheme:light dark;--bg:#f5f5f7;--panel:#ffffff;--panel-2:#f7f7f9;--border:rgba(0,0,0,0.12);--text:#1d1d1f;--muted:#6e6e73;--focus:#0b7a5c;--danger:#b42318;--danger-bg:#fdecea;--est:#5c4aa8;--est-bg:#f1eefb;--radius:12px;--radius-sm:8px;--mono:ui-monospace,SFMono-Regular,Menlo,Monaco,Consolas,monospace;--c1:#2563eb;--c2:#d97706;--c3:#0b8f6a;--c4:#7c3aed;--c5:#dc2626;--c6:#0891b2}",
    "@media (prefers-color-scheme:dark){:root{--bg:#161618;--panel:#1e1e20;--panel-2:#262628;--border:rgba(255,255,255,0.14);--text:#f2f2f4;--muted:#a1a1a8;--focus:#1ecc96;--danger:#ff8a80;--danger-bg:#3a1f1d;--est:#c4b0ff;--est-bg:#2c2440;--c1:#6ea8ff;--c2:#ffb454;--c3:#3ddc97;--c4:#b794ff;--c5:#ff7b72;--c6:#4dd4e8}}",
    "*{box-sizing:border-box}",
    "html,body{margin:0;padding:0}",
    "body{background:var(--bg);color:var(--text);font-family:-apple-system,BlinkMacSystemFont,'SF Pro Text','Helvetica Neue',Helvetica,Arial,sans-serif;font-size:13px;line-height:1.5;-webkit-font-smoothing:antialiased}",
    ".export-doc{max-width:900px;margin:0 auto;padding:24px 20px 40px;display:flex;flex-direction:column;gap:18px;min-width:0}",
    ".export-head{display:flex;flex-direction:column;gap:4px}",
    ".export-head h1{margin:0;font-size:20px;font-weight:650;letter-spacing:-0.01em}",
    ".export-meta{margin:0;font-size:12px;color:var(--muted)}",
    ".artifact-actions,.chart-toolbar{display:none!important}",
    ".md-root{color:var(--text);font-size:13px;line-height:1.55;word-break:break-word;min-width:0}",
    ".md-root>:first-child{margin-top:0}.md-root>:last-child{margin-bottom:0}",
    ".md-heading{font-weight:650;letter-spacing:-0.01em;line-height:1.3;margin:14px 0 6px}.md-h1{font-size:18px}.md-h2{font-size:15px}.md-h3{font-size:13px}.md-h4{font-size:13px;color:var(--muted)}",
    ".md-paragraph{margin:8px 0}",
    ".md-inline-code{font-family:var(--mono);font-size:12px;background:var(--panel-2);border:1px solid var(--border);border-radius:4px;padding:1px 4px}",
    ".md-code-block{font-family:var(--mono);font-size:12px;line-height:1.45;background:var(--panel-2);border:1px solid var(--border);border-radius:var(--radius-sm);padding:10px 12px;margin:10px 0;overflow-x:auto;white-space:pre}",
    ".md-link{color:var(--focus);text-decoration:underline}",
    ".md-list{margin:8px 0;padding-left:22px}.md-list-item{margin:3px 0}.md-list-nested{margin:4px 0 2px;padding-left:20px}",
    ".md-blockquote{margin:10px 0;padding:2px 12px;border-left:3px solid var(--border);color:var(--muted)}",
    ".md-hr{border:0;border-top:1px solid var(--border);margin:14px 0}",
    ".md-table-wrap{margin:10px 0;overflow-x:auto;border:1px solid var(--border);border-radius:var(--radius-sm)}",
    ".md-table{border-collapse:collapse;width:100%;font-size:12px}",
    ".md-table th,.md-table td{padding:6px 10px;border-bottom:1px solid var(--border);vertical-align:top;text-align:left}",
    ".md-table th{background:var(--panel-2);font-weight:600;white-space:nowrap}",
    ".md-table tr:last-child td{border-bottom:0}",
    ".chart{margin:0;padding:12px 14px 10px;background:var(--panel);border:1px solid var(--border);border-radius:var(--radius);color:var(--text);display:flex;flex-direction:column;gap:8px;min-width:0}",
    ".chart-title{font-size:13px;font-weight:650;margin:0}",
    ".chart-subtitle{font-size:11.5px;color:var(--muted);margin:0;line-height:1.4}",
    ".chart-error{font-size:12px;color:var(--danger);background:var(--danger-bg);border-radius:var(--radius-sm);padding:6px 10px}",
    ".chart-empty{font-size:12px;color:var(--muted);padding:16px 0;text-align:center}",
    ".chart-plots{display:flex;flex-direction:column;gap:10px;min-width:0}",
    ".chart-subplot{display:flex;flex-direction:column;gap:4px;min-width:0}",
    ".chart-unit-label{font-size:11.5px;font-weight:600;color:var(--muted)}",
    ".chart-plot{position:relative;min-width:0}",
    ".chart-svg{display:block;width:100%;height:auto}",
    ".chart-grid-line{stroke:var(--border);stroke-width:1}",
    ".chart-axis-line{stroke:var(--border);stroke-width:1}",
    ".chart-axis-series{stroke:var(--series-color);stroke-width:2}",
    ".chart-axis-text{fill:var(--muted);font-family:inherit;font-size:12px}",
    ".chart-axis-title{font-weight:600}",
    ".chart-ref-line{stroke:var(--muted);stroke-width:1;stroke-dasharray:4 3;pointer-events:none}",
    ".chart-ref-label{fill:var(--muted);font-family:inherit;font-size:11px;pointer-events:none}",
    ".chart-series-1{--series-color:var(--c1)}.chart-series-2{--series-color:var(--c2)}.chart-series-3{--series-color:var(--c3)}.chart-series-4{--series-color:var(--c4)}.chart-series-5{--series-color:var(--c5)}.chart-series-6{--series-color:var(--c6)}",
    ".chart-line.chart-dash-1,.chart-dash-1 .chart-line{stroke-dasharray:7 4}.chart-line.chart-dash-2,.chart-dash-2 .chart-line{stroke-dasharray:2 3}.chart-line.chart-dash-3,.chart-dash-3 .chart-line{stroke-dasharray:9 3 2 3}.chart-line.chart-dash-4,.chart-dash-4 .chart-line{stroke-dasharray:1 3}",
    ".chart-swatch.chart-dash-1{background:repeating-linear-gradient(90deg,var(--series-color) 0 3px,transparent 3px 5px)}.chart-swatch.chart-dash-2{background:repeating-linear-gradient(90deg,var(--series-color) 0 1px,transparent 1px 3px)}.chart-swatch.chart-dash-3{background:repeating-linear-gradient(90deg,var(--series-color) 0 4px,transparent 4px 6px)}.chart-swatch.chart-dash-4{background:repeating-linear-gradient(90deg,var(--series-color) 0 2px,transparent 2px 4px)}",
    ".chart-bar.chart-dash-1,.chart-zero.chart-dash-1{stroke-dasharray:4 2}.chart-bar.chart-dash-2,.chart-zero.chart-dash-2{stroke-dasharray:1 2}.chart-bar.chart-dash-3,.chart-zero.chart-dash-3{stroke-dasharray:6 2 1 2}.chart-bar.chart-dash-4,.chart-zero.chart-dash-4{stroke-dasharray:2 4}.chart-bar.chart-dash-1,.chart-bar.chart-dash-2,.chart-bar.chart-dash-3,.chart-bar.chart-dash-4{stroke:var(--series-color);stroke-width:1;fill-opacity:0.65}",
    ".chart-live{position:absolute;width:1px;height:1px;margin:-1px;padding:0;overflow:hidden;clip:rect(0 0 0 0);clip-path:inset(50%);white-space:nowrap;border:0}",
    ".chart-line{fill:none;stroke:var(--series-color);stroke-width:2;stroke-linejoin:round;stroke-linecap:round}",
    ".chart-area{fill:var(--series-color);fill-opacity:0.16;stroke:none}",
    ".chart-dot{fill:var(--series-color)}.chart-dot-planned{fill:var(--panel);stroke:var(--series-color);stroke-width:1.5}",
    ".chart-bar{fill:var(--series-color)}.chart-bar-planned{fill:none;stroke:var(--series-color);stroke-width:1.5}",
    ".chart-zero{stroke:var(--series-color);stroke-width:2}",
    ".chart-missing-mark{fill:var(--muted);font-family:inherit;font-size:12px}",
    ".chart-missing-dot{fill:none;stroke:var(--muted);stroke-width:1.2;stroke-dasharray:2 1.5}",
    ".chart-partial-overlay{pointer-events:none}",
    ".chart-partial-stripe{stroke:var(--text);stroke-width:2;stroke-opacity:0.45}",
    ".chart-hover-line{stroke:var(--muted);stroke-width:1;stroke-dasharray:3 3}",
    ".chart-legend{display:flex;flex-wrap:wrap;gap:6px 14px;font-size:11.5px;color:var(--muted)}",
    ".chart-legend-item{display:inline-flex;align-items:center;gap:6px;min-width:0}",
    ".chart-swatch{width:10px;height:10px;border-radius:3px;background:var(--series-color);flex:none}",
    ".chart-swatch-planned{background:transparent;border:2px solid var(--series-color)}",
    ".chart-swatch-meaning{background:var(--muted)}.chart-swatch-meaning.chart-swatch-planned{background:transparent;border:2px solid var(--muted)}",
    ".chart-swatch-missing{background:transparent;border:1.5px dashed var(--muted);border-radius:50%}",
    ".chart-swatch.chart-swatch-line{width:20px;height:8px;border-radius:0;background:transparent;flex:none;overflow:visible}.chart-swatch-line .chart-line{stroke:var(--series-color);stroke-width:2}",
    ".chart-notes{display:flex;flex-direction:column;gap:3px}",
    ".chart-note{font-size:11.5px;color:var(--muted);line-height:1.4}",
    ".chart-note::before{content:'\\2022 '}",
    ".chart-note[hidden],.chart-notes-toggle{display:none}",
    ".chart-toggle{appearance:none;font:inherit;font-size:11.5px;font-weight:550;color:var(--muted);background:transparent;border:1px solid var(--border);border-radius:var(--radius-sm);padding:3px 8px;cursor:pointer}",
    ".chart-data{overflow-x:auto;max-height:260px;overflow-y:auto;border:1px solid var(--border);border-radius:var(--radius-sm);max-width:100%}",
    ".chart-data{max-height:none;max-width:100%;overflow-x:auto;overflow-y:visible}",
    ".chart-data[hidden]{display:none}",
    ".chart-data-block{display:flex;flex-direction:column;gap:6px;min-width:0}",
    ".chart-data-caption,.chart-data-footer{font-size:11.5px;color:var(--muted);line-height:1.4}",
    ".chart-data-panel + .chart-data-panel{border-top:1px solid var(--border)}",
    ".chart-data-title{padding:6px 10px;background:var(--panel-2);border-bottom:1px solid var(--border);font-size:11.5px;font-weight:600;color:var(--text)}",
    ".chart-data-table{border-collapse:collapse;width:100%;font-size:12px;table-layout:auto}",
    ".chart-data-table th,.chart-data-table td{padding:5px 10px;border-bottom:1px solid var(--border);text-align:right;font-variant-numeric:tabular-nums;vertical-align:top}",
    ".chart-data-table td{white-space:nowrap}",
    ".chart-data-table th:first-child,.chart-data-table td:first-child{text-align:left;white-space:nowrap}",
    ".chart-data-table .chart-data-text{min-width:90px;text-align:left;white-space:normal}",
    ".chart-data-table thead th{position:sticky;top:0;background:var(--panel-2);font-weight:600;color:var(--text)}",
    ".chart-data-table tbody th{font-weight:500;color:var(--muted);background:transparent}",
    ".chart-data-table tr:last-child th,.chart-data-table tr:last-child td{border-bottom:0}",
    ".chart-stat-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(140px,1fr));gap:10px}",
    ".chart-stat{background:var(--panel-2);border:1px solid var(--border);border-radius:var(--radius-sm);padding:10px 12px;min-width:0}",
    ".chart-stat-label{font-size:11.5px;color:var(--muted);overflow-wrap:anywhere}",
    ".chart-stat-value{font-size:22px;font-weight:650;margin-top:2px;font-variant-numeric:tabular-nums}",
    ".chart-stat-partial{text-decoration:underline dotted;text-underline-offset:4px}",
    ".artifact{margin:0;padding:0;background:transparent;border:0;border-radius:0;color:var(--text);display:flex;flex-direction:column;gap:10px;min-width:0}",
    ".artifact-body{min-width:0}",
    ".artifact-body .chart{margin:0;background:var(--panel-2)}",
    ".artifact-report{display:flex;flex-direction:column;gap:10px;min-width:0}",
    ".artifact-md,.artifact-visual{min-width:0}",
    ".artifact-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,360px),1fr));gap:10px}",
    ".artifact-visual-wide{grid-column:1 / -1}",
    ".artifact-grid .chart{height:100%}",
    ".artifact-missing,.artifact-empty{font-size:12px;color:var(--muted);padding:12px;text-align:center;border:1px dashed var(--border);border-radius:var(--radius-sm)}",
    "@media print{:root{color-scheme:light;--bg:#ffffff;--panel:#ffffff;--panel-2:#f7f7f9;--border:rgba(0,0,0,0.12);--text:#1d1d1f;--muted:#6e6e73;--focus:#0b7a5c;--danger:#b42318;--danger-bg:#fdecea;--est:#5c4aa8;--est-bg:#f1eefb;--c1:#2563eb;--c2:#d97706;--c3:#0b8f6a;--c4:#7c3aed;--c5:#dc2626;--c6:#0891b2}.artifact-grid{grid-template-columns:1fr}.artifact-visual-wide{grid-column:auto}.chart-data-table th,.chart-data-table td{white-space:normal;overflow-wrap:anywhere}body{background:#ffffff}*{-webkit-print-color-adjust:exact;print-color-adjust:exact}}",
  ].join("\n");

  function make(tag, className, text) {
    var node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) {
      node.appendChild(document.createTextNode(String(text)));
    }
    return node;
  }

  function clear(node) {
    while (node.firstChild) node.removeChild(node.firstChild);
  }

  function formatTime(value) {
    if (value === null || value === undefined || value === "") return "";
    var date = new Date(value);
    if (isNaN(date.getTime())) return String(value);
    try {
      return date.toLocaleString(undefined, {
        year: "numeric",
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch (err) {
      return date.toISOString();
    }
  }

  function escapeHtml(value) {
    return String(value === undefined || value === null ? "" : value)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function tableKey(artifactId, visualIndex) {
    return String(artifactId) + ":" + String(visualIndex);
  }

  function isTableOpen(artifactId, visualIndex) {
    if (artifactId === undefined || artifactId === null) return false;
    return Boolean(openTables[tableKey(artifactId, visualIndex)]);
  }

  function setTableOpen(artifactId, visualIndex, open) {
    if (artifactId === undefined || artifactId === null) return;
    var key = tableKey(artifactId, visualIndex);
    if (open) openTables[key] = true;
    else delete openTables[key];
  }

  function clearWithCharts(node) {
    if (!node) return;
    var charts = window.OpenPeaksCharts;
    if (charts && typeof charts.destroy === "function") {
      var slots = node.querySelectorAll(".artifact-visual");
      for (var i = 0; i < slots.length; i++) charts.destroy(slots[i]);
    }
    clear(node);
  }

  function renderVisual(slot, resolved, artifactId, visualIndex, colorMap) {
    var charts = window.OpenPeaksCharts;
    if (charts && typeof charts.render === "function") {
      var options = {};
      if (colorMap) options.colorMap = colorMap;
      if (artifactId !== undefined && artifactId !== null) {
        options.tableOpen = isTableOpen(artifactId, visualIndex);
        options.onTableToggle = function (open) {
          setTableOpen(artifactId, visualIndex, open);
        };
      }
      charts.render(slot, resolved, options);
    } else {
      slot.appendChild(
        make("div", "chart-empty", resolved && resolved.title ? resolved.title : "Chart unavailable")
      );
    }
  }

  function dataVisualValueColumnCount(resolved) {
    var table = resolved && resolved.table;
    var encoding =
      resolved && resolved.encoding && typeof resolved.encoding === "object"
        ? resolved.encoding
        : {};
    if (!table || !Array.isArray(table.columns)) return 0;
    var yCount = Array.isArray(encoding.y) ? encoding.y.length : 0;
    if (!yCount) {
      var xName = typeof encoding.x === "string" ? encoding.x : "";
      var seriesName = typeof encoding.series === "string" ? encoding.series : "";
      table.columns.forEach(function (column) {
        if (!column || typeof column !== "object") return;
        var name = column.name !== null && column.name !== undefined ? String(column.name) : "";
        if (name === xName || (seriesName && name === seriesName)) return;
        if (column.kind === "number") yCount++;
      });
    }
    var seriesCount = 1;
    if (typeof encoding.series === "string" && encoding.series) {
      var seriesIndex = -1;
      for (var i = 0; i < table.columns.length; i++) {
        if (table.columns[i] && String(table.columns[i].name) === encoding.series) {
          seriesIndex = i;
          break;
        }
      }
      if (seriesIndex >= 0 && Array.isArray(table.rows)) {
        var seen = {};
        var count = 0;
        table.rows.forEach(function (row) {
          var cell = Array.isArray(row) ? row[seriesIndex] : null;
          var key = cell === null || cell === undefined || cell === "" ? "(none)" : String(cell);
          if (!seen[key]) {
            seen[key] = true;
            count++;
          }
        });
        seriesCount = count || 1;
      }
    }
    return yCount * seriesCount;
  }

  function markWideIfNeeded(slot, resolved) {
    if (!slot) return;
    if (resolved && resolved.table && typeof resolved.table === "object") {
      if (dataVisualValueColumnCount(resolved) > 2 && slot.classList) {
        slot.classList.add("artifact-visual-wide");
      }
      return;
    }
    if (!slot.querySelectorAll) return;
    var tables = slot.querySelectorAll(".chart-data-table");
    for (var i = 0; i < tables.length; i++) {
      var headRow = tables[i].querySelector("thead tr");
      if (!headRow) continue;
      var valueCols = headRow.querySelectorAll("th").length - 1;
      if (valueCols > 2) {
        if (slot.classList) slot.classList.add("artifact-visual-wide");
        return;
      }
    }
  }

  function buildActions(artifact, actions) {
    if (!actions || typeof actions !== "object") return null;
    var bar = make("div", "artifact-actions");
    var defs = [
      { key: "onRefresh", label: "Refresh", className: "artifact-btn" },
      { key: "onExport", label: "Export", className: "artifact-btn" },
      { key: "onDelete", label: "Delete", className: "artifact-btn artifact-btn-danger" },
    ];
    defs.forEach(function (def) {
      var callback = actions[def.key];
      if (typeof callback !== "function") return;
      var button = make("button", def.className, def.label);
      button.type = "button";
      button.dataset.artifactAction = def.key;
      button.addEventListener("click", function (event) {
        event.preventDefault();
        callback(artifact);
      });
      bar.appendChild(button);
    });
    return bar.firstChild ? bar : null;
  }

  function renderReport(body, artifact, resolvedList, colorMap) {
    var spec = artifact.spec || {};
    var markdown = typeof spec.markdown === "string" ? spec.markdown : "";
    var report = make("div", "artifact-report");
    body.appendChild(report);

    var lines = markdown.replace(/\r\n?/g, "\n").split("\n");
    var buffer = [];

    function flush() {
      if (!buffer.length) return;
      var chunk = make("div", "artifact-md");
      var md = window.OpenPeaksMarkdown;
      if (md && typeof md.render === "function") {
        md.render(chunk, buffer.join("\n"));
      } else {
        chunk.appendChild(make("p", "md-paragraph", buffer.join("\n")));
      }
      report.appendChild(chunk);
      buffer = [];
    }

    lines.forEach(function (line) {
      var match = /^\{\{visual:(\d+)\}\}$/.exec(line);
      if (match) {
        flush();
        var index = parseInt(match[1], 10);
        var resolved = resolvedList[index];
        if (resolved) {
          var slot = make("div", "artifact-visual");
          report.appendChild(slot);
          renderVisual(slot, resolved, artifact.id, index, colorMap);
          markWideIfNeeded(slot, resolved);
        } else {
          report.appendChild(
            make("div", "artifact-missing", "Visual " + index + " is not available.")
          );
        }
      } else {
        buffer.push(line);
      }
    });
    flush();
  }

  function render(container, artifact, actions) {
    if (!container) return;
    clearWithCharts(container);
    artifact = artifact && typeof artifact === "object" ? artifact : {};
    var spec = artifact.spec && typeof artifact.spec === "object" ? artifact.spec : {};
    var resolvedList = Array.isArray(artifact.resolved) ? artifact.resolved : [];
    var colorMap = null;
    var chartsApi = window.OpenPeaksCharts;
    if (chartsApi && typeof chartsApi.colorMap === "function") {
      colorMap = chartsApi.colorMap(resolvedList);
    }

    var root = make("article", "artifact");
    if (artifact.id !== undefined && artifact.id !== null) {
      root.dataset.artifactId = String(artifact.id);
    }
    if (spec.kind) root.dataset.artifactKind = String(spec.kind);

    var actionBar = buildActions(artifact, actions);
    if (actionBar) root.appendChild(actionBar);

    var body = make("div", "artifact-body");
    root.appendChild(body);

    if (spec.kind === "chart") {
      if (resolvedList[0]) {
        var chartSlot = make("div", "artifact-visual");
        body.appendChild(chartSlot);
        renderVisual(chartSlot, resolvedList[0], artifact.id, 0, colorMap);
        markWideIfNeeded(chartSlot, resolvedList[0]);
      } else {
        body.appendChild(make("div", "artifact-empty", "This chart has not been resolved yet."));
      }
    } else if (spec.kind === "dashboard" || spec.kind === "athlete_dashboard") {
      if (resolvedList.length) {
        var grid = make("div", "artifact-grid");
        resolvedList.forEach(function (resolved, index) {
          if (!resolved) return;
          var cell = make("div", "artifact-visual");
          grid.appendChild(cell);
          renderVisual(cell, resolved, artifact.id, index, colorMap);
          markWideIfNeeded(cell, resolved);
        });
        body.appendChild(grid);
      } else {
        body.appendChild(
          make("div", "artifact-empty", "This dashboard has no resolved visuals yet.")
        );
      }
    } else if (spec.kind === "report") {
      renderReport(body, artifact, resolvedList, colorMap);
    } else {
      body.appendChild(make("div", "artifact-empty", "This artifact type cannot be displayed."));
    }

    container.appendChild(root);
  }

  function exportable(artifact, container) {
    artifact = artifact && typeof artifact === "object" ? artifact : {};
    var spec = artifact.spec && typeof artifact.spec === "object" ? artifact.spec : {};
    var title = artifact.title || "Untitled artifact";
    var bodyHtml = "";
    if (container) {
      var clone = container.cloneNode(true);
      var toolbars = clone.querySelectorAll(".chart-toolbar");
      for (var t = 0; t < toolbars.length; t++) {
        if (toolbars[t].parentNode) toolbars[t].parentNode.removeChild(toolbars[t]);
      }
      var tables = clone.querySelectorAll(".chart-data[hidden], .chart-data-block[hidden]");
      for (var i = 0; i < tables.length; i++) tables[i].removeAttribute("hidden");
      var noteRows = clone.querySelectorAll(".chart-note[hidden]");
      for (var n = 0; n < noteRows.length; n++) noteRows[n].removeAttribute("hidden");
      // Buttons do nothing in the file; say where the remaining rows are.
      var more = clone.querySelectorAll(".chart-data-more");
      for (var m = 0; m < more.length; m++) {
        more[m].parentNode.replaceChild(
          document.createTextNode(". The CSV or Markdown export has every row."),
          more[m]
        );
      }
      bodyHtml = clone.innerHTML;
    }
    var metaParts = [];
    if (
      spec.kind === "athlete_dashboard" &&
      spec.athlete &&
      typeof spec.athlete.display_name === "string" &&
      spec.athlete.display_name
    ) {
      metaParts.push(spec.athlete.display_name);
    }
    if (artifact.version !== null && artifact.version !== undefined && artifact.version !== "") {
      metaParts.push("v" + artifact.version);
    }
    var rawTime = artifact.updated_at || artifact.resolved_at;
    if (rawTime) {
      metaParts.push("Updated " + formatTime(rawTime));
    }
    var header =
      '<header class="export-head"><h1>' + escapeHtml(title) + "</h1>" +
      (metaParts.length ? '<p class="export-meta">' + escapeHtml(metaParts.join(" · ")) + "</p>" : "") +
      "</header>";
    return [
      "<!DOCTYPE html>",
      '<html lang="en">',
      "<head>",
      '<meta charset="utf-8">',
      '<meta name="viewport" content="width=device-width, initial-scale=1">',
      "<title>" + escapeHtml(title) + "</title>",
      "<style>",
      EXPORT_CSS,
      "</style>",
      "</head>",
      "<body>",
      '<main class="export-doc">',
      header,
      bodyHtml,
      "</main>",
      "</body>",
      "</html>",
    ].join("\n");
  }

  window.OpenPeaksArtifacts = { render: render, exportable: exportable };
})();
