/*
 * OpenPeaksMarkdown — safe, dependency-free Markdown renderer for the Coach UI.
 *
 * Every node is built with createElement/createTextNode; raw HTML in the source
 * is rendered as literal text. Only https:// links become activatable buttons.
 */
(function () {
  "use strict";

  var SAFE_URL = /^https:\/\/\S+$/i;
  var LIST_RE = /^(\s*)([-+*]|\d{1,9}[.)])\s+(.*)$/;
  var HR_RE = /^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/;
  var HEADING_RE = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
  var FENCE_RE = /^\s*(```+|~~~+)\s*([^\s`]*)\s*$/;
  var CLOSE_FENCE_RE = /^\s*(```+|~~~+)\s*$/;
  var BLOCKQUOTE_RE = /^\s{0,3}>/;

  function make(tag, className, text) {
    var node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) {
      node.appendChild(document.createTextNode(String(text)));
    }
    return node;
  }

  function wrap(tag, child) {
    var node = document.createElement(tag);
    node.appendChild(child);
    return node;
  }

  function makeLinkButton(url, labelFragment) {
    var button = make("button", "md-link");
    button.type = "button";
    button.dataset.url = url;
    button.title = url;
    button.appendChild(labelFragment);
    button.addEventListener("click", function (event) {
      event.preventDefault();
      var api = window.OpenPeaksMarkdown;
      if (api && typeof api.onLink === "function") api.onLink(url);
    });
    return button;
  }

  function parseInline(source) {
    var frag = document.createDocumentFragment();
    var text = String(source === undefined || source === null ? "" : source);
    var buf = "";
    var i = 0;

    function flush() {
      if (buf) {
        frag.appendChild(document.createTextNode(buf));
        buf = "";
      }
    }

    while (i < text.length) {
      var ch = text[i];

      if (ch === "\n") {
        flush();
        frag.appendChild(document.createElement("br"));
        i += 1;
        continue;
      }

      if (ch === "`") {
        var close = text.indexOf("`", i + 1);
        if (close > i) {
          flush();
          frag.appendChild(
            make("code", "md-inline-code", text.slice(i + 1, close).replace(/\n/g, " "))
          );
          i = close + 1;
          continue;
        }
      }

      if (ch === "[") {
        var link = /^\[([^\]\n]*)\]\(([^)\s]+)\)/.exec(text.slice(i));
        if (link) {
          flush();
          var label = link[1];
          var url = link[2];
          if (SAFE_URL.test(url)) {
            frag.appendChild(makeLinkButton(url, parseInline(label)));
          } else {
            frag.appendChild(document.createTextNode(label || url));
          }
          i += link[0].length;
          continue;
        }
      }

      if (ch === "*" || ch === "_") {
        var prevWord = i > 0 && /[A-Za-z0-9]/.test(text[i - 1]);
        if (ch === "_" && prevWord) {
          // Keep snake_case words intact.
          buf += ch;
          i += 1;
          continue;
        }
        var triple = text[i + 1] === ch && text[i + 2] === ch;
        if (triple) {
          var closeTriple = text.indexOf(ch + ch + ch, i + 3);
          if (closeTriple > i + 2) {
            var innerTriple = text.slice(i + 3, closeTriple);
            if (innerTriple.trim()) {
              flush();
              frag.appendChild(wrap("strong", wrap("em", parseInline(innerTriple))));
              i = closeTriple + 3;
              continue;
            }
          }
        }
        var double = text[i + 1] === ch;
        if (double) {
          var closeBold = text.indexOf(ch + ch, i + 2);
          if (closeBold > i + 1) {
            var innerBold = text.slice(i + 2, closeBold);
            if (innerBold.trim()) {
              flush();
              frag.appendChild(wrap("strong", parseInline(innerBold)));
              i = closeBold + 2;
              continue;
            }
          }
        } else {
          var closeItalic = text.indexOf(ch, i + 1);
          if (closeItalic > i + 1) {
            var innerItalic = text.slice(i + 1, closeItalic);
            if (
              innerItalic.trim() &&
              !/\s/.test(innerItalic[0]) &&
              !/\s/.test(innerItalic[innerItalic.length - 1])
            ) {
              flush();
              frag.appendChild(wrap("em", parseInline(innerItalic)));
              i = closeItalic + 1;
              continue;
            }
          }
        }
      }

      buf += ch;
      i += 1;
    }

    flush();
    return frag;
  }

  function indentOf(s) {
    var width = 0;
    for (var i = 0; i < s.length; i++) width += s[i] === "\t" ? 4 : 1;
    return width;
  }

  function splitPipeRow(line) {
    var text = line.trim();
    if (text.charAt(0) === "|") text = text.slice(1);
    if (
      text.length &&
      text.charAt(text.length - 1) === "|" &&
      text.charAt(text.length - 2) !== "\\"
    ) {
      text = text.slice(0, -1);
    }
    var cells = [];
    var cur = "";
    for (var i = 0; i < text.length; i++) {
      var ch = text[i];
      if (ch === "\\" && text[i + 1] === "|") {
        cur += "|";
        i += 1;
        continue;
      }
      if (ch === "|") {
        cells.push(cur.trim());
        cur = "";
        continue;
      }
      cur += ch;
    }
    cells.push(cur.trim());
    return cells;
  }

  function isTableStart(lines, idx) {
    if (idx + 1 >= lines.length) return false;
    var head = lines[idx];
    if (head.indexOf("|") === -1) return false;
    var headCells = splitPipeRow(head);
    var sepCells = splitPipeRow(lines[idx + 1]);
    if (!headCells.length || sepCells.length !== headCells.length) return false;
    return sepCells.every(function (cell) {
      return /^:?-{1,}:?$/.test(cell);
    });
  }

  function startsBlock(lines, idx) {
    var line = lines[idx];
    return (
      FENCE_RE.test(line) ||
      HEADING_RE.test(line) ||
      HR_RE.test(line) ||
      BLOCKQUOTE_RE.test(line) ||
      LIST_RE.test(line) ||
      isTableStart(lines, idx)
    );
  }

  function renderTable(parent, lines, start) {
    var headers = splitPipeRow(lines[start]);
    var sepCells = splitPipeRow(lines[start + 1]);
    var aligns = sepCells.map(function (cell) {
      var left = cell.charAt(0) === ":";
      var right = cell.charAt(cell.length - 1) === ":";
      if (left && right) return "center";
      if (right) return "right";
      return "left";
    });

    var wrapper = make("div", "md-table-wrap");
    var table = make("table", "md-table");
    var thead = document.createElement("thead");
    var headRow = document.createElement("tr");
    headers.forEach(function (cell, i) {
      var th = make("th", null);
      th.style.textAlign = aligns[i] || "left";
      th.scope = "col";
      th.appendChild(parseInline(cell));
      headRow.appendChild(th);
    });
    thead.appendChild(headRow);
    table.appendChild(thead);

    var tbody = document.createElement("tbody");
    var i = start + 2;
    while (i < lines.length) {
      var line = lines[i];
      if (!line.trim() || line.indexOf("|") === -1) break;
      if (
        FENCE_RE.test(line) ||
        HEADING_RE.test(line) ||
        HR_RE.test(line) ||
        BLOCKQUOTE_RE.test(line)
      ) {
        break;
      }
      var cells = splitPipeRow(line);
      var tr = document.createElement("tr");
      for (var c = 0; c < headers.length; c++) {
        var td = make("td", null);
        td.style.textAlign = aligns[c] || "left";
        td.appendChild(parseInline(cells[c] !== undefined ? cells[c] : ""));
        tr.appendChild(td);
      }
      tbody.appendChild(tr);
      i += 1;
    }
    table.appendChild(tbody);
    wrapper.appendChild(table);
    parent.appendChild(wrapper);
    return i;
  }

  function renderList(parent, lines, start) {
    var first = LIST_RE.exec(lines[start]);
    var baseIndent = indentOf(first[1]);
    var rootOrdered = /^\d/.test(first[2]);
    var list = document.createElement(rootOrdered ? "ol" : "ul");
    list.className = "md-list";
    if (rootOrdered) {
      var startNumber = parseInt(first[2], 10);
      if (startNumber !== 1) list.setAttribute("start", String(startNumber));
    }

    var lastLi = null;
    var subList = null;
    var subOrdered = null;
    var i = start;

    while (i < lines.length) {
      var match = LIST_RE.exec(lines[i]);
      if (!match) break;
      var indent = indentOf(match[1]);
      if (indent < baseIndent) break;
      var ordered = /^\d/.test(match[2]);
      var li = make("li", "md-list-item");
      li.appendChild(parseInline(match[3]));

      if (indent > baseIndent && lastLi) {
        if (!subList || subOrdered !== ordered) {
          subList = document.createElement(ordered ? "ol" : "ul");
          subList.className = "md-list md-list-nested";
          lastLi.appendChild(subList);
          subOrdered = ordered;
        }
        subList.appendChild(li);
      } else {
        list.appendChild(li);
        lastLi = li;
        subList = null;
        subOrdered = null;
      }
      i += 1;
    }

    parent.appendChild(list);
    return i;
  }

  function renderBlocks(parent, text) {
    var lines = String(text === undefined || text === null ? "" : text)
      .replace(/\r\n?/g, "\n")
      .split("\n");
    var i = 0;

    while (i < lines.length) {
      var line = lines[i];

      if (!line.trim()) {
        i += 1;
        continue;
      }

      var fence = FENCE_RE.exec(line);
      if (fence) {
        var openMarker = fence[1];
        var lang = fence[2];
        var codeLines = [];
        i += 1;
        while (i < lines.length) {
          var closing = CLOSE_FENCE_RE.exec(lines[i]);
          if (
            closing &&
            closing[1][0] === openMarker[0] &&
            closing[1].length >= openMarker.length
          ) {
            i += 1;
            break;
          }
          codeLines.push(lines[i]);
          i += 1;
        }
        var pre = make("pre", "md-code-block");
        var code = make("code", lang ? "md-code md-code-lang" : "md-code", codeLines.join("\n"));
        if (lang) code.dataset.lang = lang;
        pre.appendChild(code);
        parent.appendChild(pre);
        continue;
      }

      var heading = HEADING_RE.exec(line);
      if (heading) {
        var level = Math.min(heading[1].length, 4);
        var h = document.createElement("h" + level);
        h.className = "md-heading md-h" + level;
        h.appendChild(parseInline(heading[2]));
        parent.appendChild(h);
        i += 1;
        continue;
      }

      if (HR_RE.test(line)) {
        parent.appendChild(make("hr", "md-hr"));
        i += 1;
        continue;
      }

      if (BLOCKQUOTE_RE.test(line)) {
        var quoteLines = [];
        while (i < lines.length && BLOCKQUOTE_RE.test(lines[i])) {
          quoteLines.push(lines[i].replace(/^\s{0,3}>\s?/, ""));
          i += 1;
        }
        var quote = make("blockquote", "md-blockquote");
        renderBlocks(quote, quoteLines.join("\n"));
        parent.appendChild(quote);
        continue;
      }

      if (isTableStart(lines, i)) {
        i = renderTable(parent, lines, i);
        continue;
      }

      if (LIST_RE.test(line)) {
        i = renderList(parent, lines, i);
        continue;
      }

      var paraLines = [];
      while (i < lines.length && lines[i].trim() && !startsBlock(lines, i)) {
        paraLines.push(lines[i]);
        i += 1;
      }
      if (!paraLines.length) {
        paraLines.push(lines[i]);
        i += 1;
      }
      var p = make("p", "md-paragraph");
      p.appendChild(parseInline(paraLines.join("\n")));
      parent.appendChild(p);
    }
  }

  function render(container, text) {
    if (!container) return;
    while (container.firstChild) container.removeChild(container.firstChild);
    var root = make("div", "md-root");
    renderBlocks(root, text === undefined || text === null ? "" : String(text));
    container.appendChild(root);
  }

  window.OpenPeaksMarkdown = {
    render: render,
    onLink: null,
  };
})();
