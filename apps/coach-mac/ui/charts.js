/*
 * OpenPeaksCharts — renders ResolvedVisual metric results as accessible inline SVG,
 * stat cards or data tables. Null values are gaps and are never drawn as zero.
 */
(function () {
  "use strict";

  var SVG_NS = "http://www.w3.org/2000/svg";
  var MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  var VIEWS = {
    line: true,
    bar: true,
    stacked_bar: true,
    area: true,
    scatter: true,
    stat: true,
    table: true,
  };
  var NON_ADDITIVE = {
    planned_duration: true,
    completed_duration: true,
    planned_distance: true,
    completed_distance: true,
  };
  var METRIC_LABELS = {
    planned_duration: "Planned duration",
    completed_duration: "Completed duration",
    planned_distance: "Planned distance",
    completed_distance: "Completed distance",
    planned_tss: "Planned TSS",
    completed_tss: "Completed TSS",
    planned_sessions: "Planned sessions",
    completed_sessions: "Completed sessions",
    duration_compliance: "Duration compliance",
    fitness: "Fitness",
    fatigue: "Fatigue",
    form: "Form",
  };
  var UNIT_LABELS = {
    seconds: "Duration (h:mm)",
    meters: "Distance",
    tss: "TSS",
    sessions: "Sessions",
    percent: "Percent (%)",
  };
  // Short names for the axes of a plot that mixes units.
  var AXIS_TITLES = { seconds: "Duration", meters: "Distance", percent: "Percent" };
  var PLOT_LEFT = 68;
  var PLOT_RIGHT = 14;
  var MAX_SHARED_AXES = 4;
  var MIN_SHARED_WIDTH = 160;
  var SERIES_COLOR_COUNT = 6;
  var SERIES_DASH_COUNT = 4;
  var DISCIPLINE_LABELS = {
    swim: true,
    bike: true,
    run: true,
    brick: true,
    strength: true,
    other: true,
    "day off": true,
    day_off: true,
  };
  // Fixed palette index per discipline so Bike is always the same colour.
  var DISCIPLINE_COLOR_INDEX = {
    bike: 0,
    brick: 1,
    run: 2,
    strength: 3,
    other: 4,
    swim: 5,
    "day off": 1,
    day_off: 1,
  };
  var COLUMN_LABEL_OVERRIDES = {
    time_s: "Time",
    t_s: "Time",
    power_w: "Power",
    heart_rate_bpm: "Heart rate",
    cadence_rpm: "Cadence",
    speed_mps: "Speed",
    elevation_m: "Elevation",
    distance_m: "Distance",
    dfrc_kj: "dFRC",
    best_20min_w: "Best 20 min",
    duration_s: "Duration",
    elapsed_s: "Elapsed time",
    altitude_m: "Altitude",
  };
  // Unit suffixes still attached to raw column names in legacy saved charts.
  var COLUMN_NAME_UNITS = {
    w: "W",
    kw: "kW",
    kj: "kJ",
    bpm: "bpm",
    rpm: "rpm",
    mps: "m/s",
    kmh: "km/h",
    km: "km",
    m: "m",
    s: "s",
    min: "min",
    pct: "%",
    kcal: "kcal",
    kg: "kg",
  };
  var MISSING_SWATCH_STYLE =
    "background:transparent;border:1.5px dashed var(--muted);border-radius:50%;";
  var missingMarkStyle =
    "fill:none;stroke:var(--muted);stroke-width:1.2;stroke-dasharray:2 1.5;";
  var partialPatternSeq = 0;
  var notesSeq = 0;
  var COLLAPSED_NOTE_COUNT = 3;
  // Fixed metric palette for single-athlete multi-metric plots. Fitness, Fatigue,
  // Form and compliance always keep the same colour and line style.
  var METRIC_PALETTE = {
    fitness: { color: 0, dash: 0 },
    fatigue: { color: 1, dash: 1 },
    form: { color: 2, dash: 2 },
    duration_compliance: { color: 3, dash: 3 },
    planned_tss: { color: 4, dash: 0 },
    completed_tss: { color: 4, dash: 0 },
    planned_duration: { color: 5, dash: 0 },
    completed_duration: { color: 5, dash: 0 },
    planned_distance: { color: 0, dash: 3 },
    completed_distance: { color: 0, dash: 3 },
    planned_sessions: { color: 1, dash: 1 },
    completed_sessions: { color: 1, dash: 1 },
  };
  var BUCKET_WORDS = {
    day: "Day",
    week: "Week",
    month: "Month",
    total: "Period",
  };
  var cleanups = typeof WeakMap === "function" ? new WeakMap() : null;

  function make(tag, className, text) {
    var node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) {
      node.appendChild(document.createTextNode(String(text)));
    }
    return node;
  }

  function svg(tag, attrs) {
    var node = document.createElementNS(SVG_NS, tag);
    if (attrs) {
      Object.keys(attrs).forEach(function (key) {
        if (attrs[key] === undefined || attrs[key] === null) return;
        node.setAttribute(key, String(attrs[key]));
      });
    }
    return node;
  }

  function clear(node) {
    while (node.firstChild) node.removeChild(node.firstChild);
  }

  function isNum(value) {
    return typeof value === "number" && isFinite(value);
  }

  function round2(value) {
    return Math.round(value * 100) / 100;
  }

  function isDisciplineLabel(label, key) {
    var lower = String(label === undefined || label === null ? "" : label).trim().toLowerCase();
    if (DISCIPLINE_LABELS[lower]) return true;
    var keyLower = String(key === undefined || key === null ? "" : key).trim().toLowerCase();
    return Boolean(DISCIPLINE_LABELS[keyLower]);
  }

  function disciplineColorIndex(label, key) {
    var candidates = [label, key];
    for (var i = 0; i < candidates.length; i++) {
      var lower = String(candidates[i] === undefined || candidates[i] === null ? "" : candidates[i])
        .trim()
        .toLowerCase();
      if (Object.prototype.hasOwnProperty.call(DISCIPLINE_COLOR_INDEX, lower)) {
        return DISCIPLINE_COLOR_INDEX[lower];
      }
    }
    return null;
  }

  function paletteEntry(colorIndex, dashIndex) {
    var color = ((colorIndex % SERIES_COLOR_COUNT) + SERIES_COLOR_COUNT) % SERIES_COLOR_COUNT;
    var dashClass =
      dashIndex > 0 ? " chart-dash-" + (((dashIndex - 1) % SERIES_DASH_COUNT) + 1) : "";
    return { colorClass: "chart-series-" + (color + 1), dashClass: dashClass };
  }

  function labelsInResolved(resolved) {
    var out = [];
    var seen = {};
    var results =
      resolved && Array.isArray(resolved.results)
        ? resolved.results.filter(function (result) {
            return result && typeof result === "object";
          })
        : [];
    results.forEach(function (result) {
      var list = Array.isArray(result.series) ? result.series : [];
      list.forEach(function (series, index) {
        if (!series || typeof series !== "object") return;
        var key =
          series.key !== null && series.key !== undefined ? String(series.key) : "series-" + index;
        var label =
          series.label !== null && series.label !== undefined && series.label !== ""
            ? String(series.label)
            : key;
        if (seen[label]) return;
        seen[label] = true;
        out.push({
          key: key,
          label: label,
          discipline: isDisciplineLabel(label, key),
          disciplineKey: key,
        });
      });
    });
    return out;
  }

  function createColorMap(resolvedList) {
    var list = Array.isArray(resolvedList) ? resolvedList : [resolvedList];
    var panels = [];
    var order = [];
    var byLabel = {};
    list.forEach(function (resolved) {
      if (!resolved || typeof resolved !== "object") return;
      var labels = labelsInResolved(resolved);
      if (isDataVisual(resolved)) {
        var seenLabel = {};
        labels.forEach(function (item) {
          seenLabel[item.label] = true;
        });
        dataLabelsInResolved(resolved).forEach(function (item) {
          if (!seenLabel[item.label]) {
            seenLabel[item.label] = true;
            labels.push(item);
          }
        });
      }
      if (!labels.length) return;
      var panel = {};
      var panelIndex = panels.length;
      labels.forEach(function (item) {
        panel[item.label] = true;
        var info = byLabel[item.label];
        if (!info) {
          info = byLabel[item.label] = {
            label: item.label,
            discipline: item.discipline,
            disciplineKey: item.disciplineKey || item.key,
            panels: [],
          };
          order.push(info);
        } else if (!item.discipline) {
          info.discipline = false;
        }
        if (info.panels.indexOf(panelIndex) === -1) info.panels.push(panelIndex);
      });
      panels.push(panel);
    });

    var athletes = order.filter(function (item) {
      return !item.discipline;
    });
    var disciplines = order.filter(function (item) {
      return item.discipline;
    });
    var ordered = athletes.concat(disciplines);
    var reservedByLabel = {};
    order.forEach(function (info) {
      if (!info.discipline) return;
      var fixed = disciplineColorIndex(info.label, info.disciplineKey);
      if (fixed !== null) reservedByLabel[info.label] = fixed;
    });
    var panelReserved = panels.map(function (panel) {
      var set = {};
      Object.keys(panel).forEach(function (label) {
        if (Object.prototype.hasOwnProperty.call(reservedByLabel, label)) {
          set[reservedByLabel[label]] = true;
        }
      });
      return set;
    });
    var map = {};
    ordered.forEach(function (info, index) {
      var baseColor = index % SERIES_COLOR_COUNT;
      var baseDash = Math.floor(index / SERIES_COLOR_COUNT);
      var forbidden = {};
      var usedDashes = {};
      info.panels.forEach(function (panelIndex) {
        var panel = panels[panelIndex];
        Object.keys(panel).forEach(function (label) {
          if (label === info.label) return;
          var other = map[label];
          if (!other) return;
          forbidden[other.colorIndex] = true;
          if (!usedDashes[other.colorIndex]) usedDashes[other.colorIndex] = {};
          usedDashes[other.colorIndex][other.dashIndex] = true;
        });
        if (!info.discipline) {
          var reserved = panelReserved[panelIndex];
          Object.keys(reserved).forEach(function (colorIndex) {
            forbidden[colorIndex] = true;
          });
        }
      });
      var fixedColor = info.discipline
        ? disciplineColorIndex(info.label, info.disciplineKey)
        : null;
      var colorIndex = baseColor;
      var dashIndex = baseDash;
      if (fixedColor !== null) {
        colorIndex = fixedColor;
        dashIndex = 0;
        var fixedUsed = usedDashes[colorIndex] || {};
        while (fixedUsed[dashIndex] && dashIndex < SERIES_DASH_COUNT) dashIndex++;
      } else {
        if (forbidden[colorIndex]) {
          for (var k = 1; k < SERIES_COLOR_COUNT; k++) {
            var candidate = (baseColor + k) % SERIES_COLOR_COUNT;
            if (!forbidden[candidate]) {
              colorIndex = candidate;
              break;
            }
          }
        }
        if (forbidden[colorIndex]) {
          var used = usedDashes[colorIndex] || {};
          while (used[dashIndex]) dashIndex++;
        }
      }
      var classes = paletteEntry(colorIndex, dashIndex);
      map[info.label] = {
        colorIndex: colorIndex,
        dashIndex: dashIndex,
        colorClass: classes.colorClass,
        dashClass: classes.dashClass,
      };
    });
    return map;
  }

  function applyPalette(seriesList, palette) {
    seriesList.forEach(function (item, index) {
      var entry = palette && palette[item.colorKey];
      if (!entry) {
        var fixed = disciplineColorIndex(item.colorKey || item.label, item.key);
        entry =
          fixed !== null
            ? paletteEntry(fixed, 0)
            : paletteEntry(index % SERIES_COLOR_COUNT, Math.floor(index / SERIES_COLOR_COUNT));
      }
      item.athleteColorClass = entry.colorClass;
      item.athleteDashClass = entry.dashClass || "";
      item.colorClass = entry.colorClass;
      item.dashClass = entry.dashClass || "";
    });
  }

  function metricPaletteEntry(metric) {
    var key = String(metric === undefined || metric === null ? "" : metric);
    if (Object.prototype.hasOwnProperty.call(METRIC_PALETTE, key)) return METRIC_PALETTE[key];
    var hash = 5381;
    for (var i = 0; i < key.length; i++) {
      hash = (hash * 33) ^ key.charCodeAt(i);
    }
    hash = Math.abs(hash | 0);
    return { color: hash % SERIES_COLOR_COUNT, dash: hash % SERIES_DASH_COUNT };
  }

  function prepareSeriesStyles(seriesList) {
    var labels = [];
    (seriesList || []).forEach(function (item) {
      var key = item.originalLabel || item.label;
      if (labels.indexOf(key) === -1) labels.push(key);
    });
    var singleAthlete = labels.length === 1;
    (seriesList || []).forEach(function (item) {
      if (item.nature === "planned" || item.nature === "completed") {
        item.colorClass = item.athleteColorClass || item.colorClass;
        item.dashClass = item.athleteDashClass || "";
        return;
      }
      var mp = metricPaletteEntry(item.metric);
      var dashClass = mp.dash > 0 ? " chart-dash-" + mp.dash : "";
      if (singleAthlete) {
        item.colorClass = "chart-series-" + (mp.color + 1);
      } else {
        item.colorClass = item.athleteColorClass || item.colorClass;
      }
      item.dashClass = dashClass;
    });
  }

  function styleTokenFor(item) {
    return item.nature === "planned" ? "outline" : "fill";
  }

  function resolvePlotCollisions(groupSeries) {
    var used = {};
    var plannedOrCompleted = [];
    // Fixed metric colours/styles are reserved first so athlete colours adapt to them.
    (groupSeries || []).forEach(function (item) {
      if (item.nature === "planned" || item.nature === "completed") {
        plannedOrCompleted.push(item);
        return;
      }
      var key = item.colorClass + "|" + (item.dashClass || "") + "|" + styleTokenFor(item);
      if (!used[key]) {
        used[key] = true;
        return;
      }
      for (var d = 0; d < SERIES_DASH_COUNT; d++) {
        var dashClass = d === 0 ? "" : " chart-dash-" + (d + 1);
        var dashKey = item.colorClass + "|" + dashClass + "|" + styleTokenFor(item);
        if (!used[dashKey]) {
          item.dashClass = dashClass;
          used[dashKey] = true;
          return;
        }
      }
      used[key] = true;
    });
    plannedOrCompleted.forEach(function (item) {
      var key = item.colorClass + "|" + (item.dashClass || "") + "|" + styleTokenFor(item);
      if (!used[key]) {
        used[key] = true;
        return;
      }
      for (var c = 1; c <= SERIES_COLOR_COUNT; c++) {
        var colorClass = "chart-series-" + c;
        var colorKey = colorClass + "|" + (item.dashClass || "") + "|" + styleTokenFor(item);
        if (!used[colorKey]) {
          item.colorClass = colorClass;
          used[colorKey] = true;
          return;
        }
      }
      for (var d = 0; d < SERIES_DASH_COUNT; d++) {
        var dashClass = d === 0 ? "" : " chart-dash-" + (d + 1);
        var dashKey = item.colorClass + "|" + dashClass + "|" + styleTokenFor(item);
        if (!used[dashKey]) {
          item.dashClass = dashClass;
          used[dashKey] = true;
          return;
        }
      }
      used[key] = true;
    });
  }

  function clusterBarSeries(seriesList) {
    var clusters = [];
    var byLabel = {};
    (seriesList || []).forEach(function (item) {
      var key = item.originalLabel || item.label;
      if (!byLabel[key]) {
        byLabel[key] = { key: key, items: [] };
        clusters.push(byLabel[key]);
      }
      byLabel[key].items.push(item);
    });
    var rank = { planned: 0, completed: 1, other: 2 };
    clusters.forEach(function (cluster) {
      cluster.items.sort(function (a, b) {
        var ra = Object.prototype.hasOwnProperty.call(rank, a.nature) ? rank[a.nature] : 2;
        var rb = Object.prototype.hasOwnProperty.call(rank, b.nature) ? rank[b.nature] : 2;
        return ra - rb;
      });
    });
    return clusters;
  }

  function fmtValue(value, unit) {
    if (!isNum(value)) return "—";
    var v = value;
    switch (unit) {
      case "seconds": {
        var sign = v < 0 ? "-" : "";
        var totalMin = Math.round(Math.abs(v) / 60);
        var h = Math.floor(totalMin / 60);
        var m = totalMin % 60;
        return sign + h + ":" + (m < 10 ? "0" + m : String(m));
      }
      case "meters": {
        if (Math.abs(v) >= 1000) return trimNumber(v / 1000, 2) + " km";
        return Math.round(v) + " m";
      }
      case "tss":
        return String(Math.round(v));
      case "sessions":
        return String(Math.round(v));
      case "percent":
        return trimNumber(v, 1) + "%";
      default:
        return String(Math.round(v * 100) / 100);
    }
  }

  // Axis ticks share one unit and drop trailing zeros: "40 km", "80%".
  function fmtAxisTick(value, unit, maxAbs) {
    if (!isNum(value)) return "";
    if (unit === "meters") {
      var useKm = isNum(maxAbs) ? Math.abs(maxAbs) >= 1000 : Math.abs(value) >= 1000;
      if (useKm) return trimNumber(value / 1000, 2) + " km";
      return Math.round(value) + " m";
    }
    if (unit === "percent") return trimNumber(value, 1) + "%";
    return fmtValue(value, unit);
  }

  function fmtDisplay(value, unit) {
    if (!isNum(value)) return "no data";
    var v = value;
    switch (unit) {
      case "seconds": {
        var sign = v < 0 ? "-" : "";
        var totalMin = Math.round(Math.abs(v) / 60);
        var h = Math.floor(totalMin / 60);
        var m = totalMin % 60;
        if (h > 0 && m > 0) return sign + h + "h " + m + "m";
        if (h > 0) return sign + h + "h";
        return sign + m + "m";
      }
      case "tss":
        return String(Math.round(v));
      case "meters":
        if (Math.abs(v) >= 1000) return trimNumber(v / 1000, 2) + " km";
        return Math.round(v) + " m";
      case "sessions":
        return String(Math.round(v));
      case "percent":
        return trimNumber(v, 1) + "%";
      default:
        return String(Math.round(v * 100) / 100);
    }
  }

  function metricLabel(metric) {
    if (!metric) return "";
    if (METRIC_LABELS[metric]) return METRIC_LABELS[metric];
    var text = String(metric).replace(/_/g, " ");
    return text.charAt(0).toUpperCase() + text.slice(1);
  }

  function unitLabel(unit) {
    if (!unit) return "Value";
    if (UNIT_LABELS[unit]) return UNIT_LABELS[unit];
    return String(unit);
  }

  function bucketWord(bucket) {
    if (bucket && BUCKET_WORDS[bucket]) return BUCKET_WORDS[bucket];
    return "Day";
  }

  function bucketPlural(bucket) {
    if (bucket === "week") return "weeks";
    if (bucket === "month") return "months";
    if (bucket === "total") return "totals";
    return "days";
  }

  function parseIso(value) {
    var match = /^(\d{4})-(\d{2})-(\d{2})/.exec(String(value === undefined || value === null ? "" : value));
    if (!match) return null;
    return { y: parseInt(match[1], 10), m: parseInt(match[2], 10), d: parseInt(match[3], 10) };
  }

  function sameDay(a, b) {
    return a && b && a.y === b.y && a.m === b.m && a.d === b.d;
  }

  function dayStamp(parts) {
    return Date.UTC(parts.y, parts.m - 1, parts.d);
  }

  function mondayStamp(parts) {
    var date = new Date(dayStamp(parts));
    var day = date.getUTCDay();
    var offset = (day + 6) % 7;
    return dayStamp(parts) - offset * 86400000;
  }

  function formatBucket(start, bucket) {
    var parts = parseIso(start);
    if (!parts) return String(start === undefined || start === null ? "" : start);
    if (bucket === "month") return MONTHS[parts.m - 1] + " " + parts.y;
    if (bucket === "total") return "Total";
    if (bucket === "week") return "Week of " + MONTHS[parts.m - 1] + " " + parts.d;
    return MONTHS[parts.m - 1] + " " + parts.d;
  }

  function formatTick(start, bucket) {
    var parts = parseIso(start);
    if (!parts) return String(start === undefined || start === null ? "" : start);
    if (bucket === "month") return MONTHS[parts.m - 1] + " " + parts.y;
    if (bucket === "total") return "Total";
    return MONTHS[parts.m - 1] + " " + parts.d;
  }

  function formatDateRange(start, end) {
    var s = parseIso(start);
    var e = parseIso(end);
    if (!s && !e) return "";
    if (!s) return MONTHS[e.m - 1] + " " + e.d + ", " + e.y;
    if (!e) return MONTHS[s.m - 1] + " " + s.d + ", " + s.y;
    if (sameDay(s, e)) return MONTHS[s.m - 1] + " " + s.d + ", " + s.y;
    if (s.y === e.y) {
      return MONTHS[s.m - 1] + " " + s.d + " – " + MONTHS[e.m - 1] + " " + e.d + ", " + s.y;
    }
    return (
      MONTHS[s.m - 1] + " " + s.d + ", " + s.y +
      " – " + MONTHS[e.m - 1] + " " + e.d + ", " + e.y
    );
  }

  function seriesGroupKey(series) {
    return String(series && series.metric ? series.metric : "") + "|" + String(series && series.unit ? series.unit : "");
  }

  function seriesNature(metric) {
    if (!metric) return "other";
    if (/^planned_/.test(String(metric))) return "planned";
    if (/^completed_/.test(String(metric))) return "completed";
    return "other";
  }

  function emptyMessageForNature(nature) {
    if (nature === "planned") return "No planned data in this range";
    if (nature === "completed") return "No completed data in this range";
    return "No data in this range";
  }

  function withinRange(date, series) {
    if (!series) return true;
    if (typeof series.start === "string" && date < series.start) return false;
    if (typeof series.end === "string" && date > series.end) return false;
    return true;
  }

  function isCurrentBucket(date, bucket, series) {
    if (!series || !series.today) return false;
    var today = parseIso(series.today);
    var start = parseIso(date);
    if (!today || !start) return false;
    if (bucket === "day") return sameDay(start, today);
    if (bucket === "week") return mondayStamp(start) === mondayStamp(today);
    if (bucket === "month") return start.y === today.y && start.m === today.m;
    if (bucket === "total") {
      var rangeStart = parseIso(series.start);
      var rangeEnd = parseIso(series.end);
      return Boolean(rangeStart && rangeEnd && dayStamp(today) >= dayStamp(rangeStart) && dayStamp(today) <= dayStamp(rangeEnd));
    }
    return false;
  }

  function periodWord(bucket) {
    if (bucket === "week") return "week";
    if (bucket === "month") return "month";
    if (bucket === "day") return "day";
    return "period";
  }

  function formatPeriodDate(start, bucket, includeYear) {
    var parts = parseIso(start);
    if (!parts) return String(start === undefined || start === null ? "" : start);
    if (bucket === "month") return MONTHS[parts.m - 1] + " " + parts.y;
    return MONTHS[parts.m - 1] + " " + parts.d + (includeYear ? ", " + parts.y : "");
  }

  function periodLabel(start, bucket, includeYear) {
    var date = formatPeriodDate(start, bucket, includeYear);
    if (!date) return "";
    return date + " " + periodWord(bucket);
  }

  function inProgressNote(bucket, start, end) {
    if (bucket === "week") {
      var weekLabel = periodLabel(start, "week", false);
      return weekLabel ? weekLabel + " is still in progress" : "";
    }
    if (bucket === "month") {
      var monthLabel = formatPeriodDate(start, "month", false);
      return monthLabel ? monthLabel + " is still in progress" : "";
    }
    if (bucket === "day") {
      var dayLabel = formatPeriodDate(start, "day", false);
      return dayLabel ? dayLabel + " is still in progress" : "";
    }
    if (bucket === "total") {
      var rangeLabel = formatDateRange(start, end) || formatPeriodDate(start, "total", false);
      return rangeLabel ? rangeLabel + " is still in progress" : "";
    }
    return "";
  }

  function metricIsCompliance(metric) {
    return /compliance/i.test(String(metric === undefined || metric === null ? "" : metric));
  }

  function pointMissingCount(point) {
    return point && typeof point.missing === "number" && point.missing > 0 ? point.missing : 0;
  }

  function pointMissedCount(point) {
    return point && typeof point.missed === "number" && point.missed > 0 ? point.missed : 0;
  }

  // A `≥` total has a value but also sessions with no recorded value. Compliance
  // is a ratio, not a total, so its shortfall is only explained in words.
  function pointPartial(point, metric) {
    return Boolean(
      point &&
        isNum(point.value) &&
        !metricIsCompliance(metric) &&
        pointMissingCount(point) > 0
    );
  }

  function partialPrefix(point, metric) {
    return pointPartial(point, metric) ? "≥ " : "";
  }

  function countNoun(count, singular, plural) {
    return count + " " + (count === 1 ? singular : plural || singular + "s");
  }

  function missingMetricNoun(metric) {
    var key = String(metric === undefined || metric === null ? "" : metric);
    if (/tss/.test(key)) return "TSS";
    if (/duration/.test(key)) return "duration";
    if (/distance/.test(key)) return "distance";
    return "value";
  }

  function missingValueClause(count, metric) {
    if (metricIsCompliance(metric)) {
      return (
        countNoun(count, "completed session") +
        (count === 1 ? " has" : " have") +
        " no duration recorded"
      );
    }
    return (
      countNoun(count, "session") +
      (count === 1 ? " has" : " have") +
      " no recorded " +
      missingMetricNoun(metric)
    );
  }

  function missedSessionClause(count) {
    return countNoun(count, "planned session") + " missed";
  }

  function seriesNoteName(series) {
    var metric = metricLabel(series && series.metric);
    var who =
      series && (series.label || series.originalLabel)
        ? String(series.label || series.originalLabel)
        : "";
    if (metric && who && metric.toLowerCase() !== who.toLowerCase()) {
      return metric + " · " + who;
    }
    return metric || who || "Series";
  }

  function periodLabelForSeries(series, point) {
    var bucket = series && series.bucket ? series.bucket : "day";
    if (bucket === "total") {
      var range = formatDateRange(
        series.start || (point && point.start),
        series.end || (point && point.start)
      );
      if (range) return range;
    }
    var includeYear = false;
    if (series && series.start && series.end) {
      var rangeStart = parseIso(series.start);
      var rangeEnd = parseIso(series.end);
      includeYear = Boolean(rangeStart && rangeEnd && rangeStart.y !== rangeEnd.y);
    }
    return periodLabel(point && point.start, bucket, includeYear);
  }

  function seriesProgressNote(series) {
    var clauses = [];
    var partial = false;
    var missedAny = false;
    ((series && series.points) || []).forEach(function (point) {
      if (!point) return;
      var hasValue = isNum(point.value);
      var missing = hasValue ? pointMissingCount(point) : 0;
      var missed = pointMissedCount(point);
      if (!missing && !missed) return;
      var parts = [];
      if (missed > 0) {
        parts.push(missedSessionClause(missed));
        missedAny = true;
      }
      if (missing > 0) {
        parts.push(missingValueClause(missing, series.metric));
        if (!metricIsCompliance(series.metric)) partial = true;
      }
      clauses.push(periodLabelForSeries(series, point) + ": " + parts.join(" and "));
    });
    return {
      partial: partial,
      missed: missedAny,
      text: clauses.length ? seriesNoteName(series) + " — " + clauses.join("; ") : "",
    };
  }

  function partialPattern(plot) {
    if (!plot) return "";
    if (plot.partialPatternId) return plot.partialPatternId;
    partialPatternSeq += 1;
    var id = "chart-partial-" + partialPatternSeq;
    var defs = svg("defs", {});
    var pattern = svg("pattern", {
      id: id,
      width: 5,
      height: 5,
      patternUnits: "userSpaceOnUse",
      patternTransform: "rotate(45)",
    });
    var stripe = svg("line", {
      x1: 0,
      y1: 0,
      x2: 0,
      y2: 5,
      class: "chart-partial-stripe",
      style: "stroke: var(--text); stroke-width: 2; stroke-opacity: 0.45;",
    });
    pattern.appendChild(stripe);
    defs.appendChild(pattern);
    plot.svg.appendChild(defs);
    plot.partialPatternId = id;
    return id;
  }

  function appendPartialOverlay(parent, attrs, patternId) {
    if (!patternId) return;
    parent.appendChild(
      svg(
        "rect",
        Object.assign({}, attrs, {
          fill: "url(#" + patternId + ")",
          class: "chart-partial-overlay",
          "pointer-events": "none",
        })
      )
    );
  }

  function appendPartialCircle(parent, attrs, patternId) {
    if (!patternId) return;
    parent.appendChild(
      svg(
        "circle",
        Object.assign({}, attrs, {
          fill: "url(#" + patternId + ")",
          class: "chart-partial-overlay",
          "pointer-events": "none",
        })
      )
    );
  }

  function appendMissingMark(parent, x, y, opacity, plot) {
    var markY = y;
    if (plot) {
      markY = Math.max(plot.top + 4, Math.min(plot.top + plot.h - 4, y));
    }
    var mark = svg("circle", {
      cx: round2(x),
      cy: round2(markY),
      r: 3,
      class: "chart-missing-mark chart-missing-dot",
      style: missingMarkStyle,
      "aria-label": "no data",
      opacity: opacity === undefined ? null : opacity,
    });
    var tip = svg("title", {});
    tip.textContent = "No data";
    mark.appendChild(tip);
    parent.appendChild(mark);
  }

  function noDataLegendEntry() {
    return {
      label: "No data",
      swatchClass: "chart-swatch-meaning chart-swatch-missing",
      swatchStyle: MISSING_SWATCH_STYLE,
    };
  }

  function pointMap(points) {
    var map = {};
    (Array.isArray(points) ? points : []).forEach(function (point) {
      if (point && typeof point.start === "string") map[point.start] = point;
    });
    return map;
  }

  function collectSeries(resolved) {
    var results = Array.isArray(resolved.results)
      ? resolved.results.filter(function (r) {
          return r && typeof r === "object";
        })
      : [];
    var raw = [];
    results.forEach(function (res, ri) {
      var list = Array.isArray(res.series) ? res.series : [];
      list.forEach(function (series, si) {
        if (!series || typeof series !== "object") return;
        var key = series.key !== null && series.key !== undefined ? String(series.key) : "series-" + si;
        var originalLabel =
          series.label !== null && series.label !== undefined && series.label !== ""
            ? String(series.label)
            : key;
        var points = Array.isArray(series.points)
          ? series.points.filter(function (point) {
              return point && typeof point === "object" && typeof point.start === "string";
            })
          : [];
        raw.push({
          key: key,
          label: originalLabel,
          originalLabel: originalLabel,
          points: points,
          metric: res.metric,
          unit: res.unit,
          bucket: typeof res.bucket === "string" ? res.bucket : "day",
          start: typeof res.start === "string" ? res.start : null,
          end: typeof res.end === "string" ? res.end : null,
          today: typeof res.today === "string" ? res.today : null,
          resultIndex: ri,
          nature: seriesNature(res.metric),
          colorKey: originalLabel || key,
        });
      });
    });

    var labelCounts = {};
    var labelSeen = {};
    raw.forEach(function (series) {
      var groupKey = seriesGroupKey(series);
      if (!labelCounts[groupKey]) labelCounts[groupKey] = {};
      labelCounts[groupKey][series.label] = (labelCounts[groupKey][series.label] || 0) + 1;
    });
    raw.forEach(function (series) {
      var groupKey = seriesGroupKey(series);
      if (labelCounts[groupKey][series.label] > 1) {
        var seenKey = groupKey + "\u0000" + series.label;
        labelSeen[seenKey] = (labelSeen[seenKey] || 0) + 1;
        if (labelSeen[seenKey] > 1) series.label = series.label + " (" + labelSeen[seenKey] + ")";
      }
    });

    raw.forEach(function (series) {
      series.map = pointMap(series.points);
    });
    return { results: results, series: raw };
  }

  function hasValues(series) {
    if (!series || !Array.isArray(series.points)) return false;
    for (var i = 0; i < series.points.length; i++) {
      if (series.points[i] && isNum(series.points[i].value)) return true;
    }
    return false;
  }

  function collectDates(seriesList) {
    var set = {};
    seriesList.forEach(function (series) {
      series.points.forEach(function (point) {
        set[point.start] = true;
      });
    });
    return Object.keys(set).sort();
  }

  function normalizeView(view) {
    return typeof view === "string" && VIEWS[view] ? view : "table";
  }

  function niceStep(range, target) {
    if (!(range > 0)) return 1;
    var raw = range / Math.max(1, target);
    var mag = Math.pow(10, Math.floor(Math.log10(raw)));
    var norm = raw / mag;
    var pick = norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 2.5 ? 2.5 : norm <= 5 ? 5 : 10;
    return pick * mag;
  }

  function niceStepForUnit(range, target, unit) {
    if (unit === "seconds") {
      var raw = range / Math.max(1, target);
      var steps = [
        60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 14400, 21600,
        28800, 43200, 86400, 172800, 259200, 604800, 1209600, 2592000,
      ];
      for (var i = 0; i < steps.length; i++) {
        if (steps[i] >= raw) return steps[i];
      }
    }
    return niceStep(range, target);
  }

  function niceDomain(minValue, maxValue, includeZero, unit) {
    var minV = isNum(minValue) ? minValue : 0;
    var maxV = isNum(maxValue) ? maxValue : 1;
    if (maxV < minV) {
      var tmp = minV;
      minV = maxV;
      maxV = tmp;
    }
    if (includeZero) {
      minV = Math.min(minV, 0);
      maxV = Math.max(maxV, 0);
    }
    if (minV === maxV) {
      var extra = Math.abs(minV) > 0 ? Math.abs(minV) * 0.2 : 1;
      if (includeZero) {
        if (minV >= 0) {
          minV = 0;
          maxV += extra;
        } else {
          maxV = 0;
          minV -= extra;
        }
      } else {
        minV -= extra;
        maxV += extra;
      }
    }
    var target = 4;
    var step = niceStepForUnit(maxV - minV, target, unit);
    var min = Math.floor(minV / step) * step;
    var max = Math.ceil(maxV / step) * step;
    while (Math.round((max - min) / step) > 8) {
      target += 1;
      step = niceStepForUnit(maxV - minV, target, unit);
      min = Math.floor(minV / step) * step;
      max = Math.ceil(maxV / step) * step;
    }
    var ticks = [];
    var count = Math.max(1, Math.round((max - min) / step));
    for (var i = 0; i <= count; i++) {
      var value = min + i * step;
      if (Math.abs(value) < step * 1e-9) value = 0;
      ticks.push(value);
    }
    return { min: min, max: max, ticks: ticks };
  }

  function createPlot(W, options) {
    var opts = options || {};
    var H = opts.height || 240;
    var margin = {
      left: PLOT_LEFT,
      right: opts.right !== undefined ? opts.right : PLOT_RIGHT,
      top: opts.top !== undefined ? opts.top : 14,
      bottom: opts.bottom !== undefined ? opts.bottom : 30,
    };
    var node = svg("svg", {
      viewBox: "0 0 " + W + " " + H,
      width: W,
      height: H,
      class: "chart-svg",
      role: "img",
      "aria-label": opts.label || "Chart",
      focusable: "false",
    });
    return {
      svg: node,
      W: W,
      H: H,
      left: margin.left,
      top: margin.top,
      w: Math.max(10, W - margin.left - margin.right),
      h: Math.max(10, H - margin.top - margin.bottom),
    };
  }

  function measureWidth(host, fig, fallback) {
    var raw = host && host.clientWidth ? host.clientWidth : 0;
    if (!raw && fig && fig.clientWidth) raw = fig.clientWidth - 30;
    var width = Math.round(raw || 0);
    if (width > 0) return width;
    return fallback || 320;
  }

  function yPos(plot, domain, value) {
    var span = domain.max - domain.min || 1;
    return plot.top + plot.h - ((value - domain.min) / span) * plot.h;
  }

  function zeroBaseline(plot, domain) {
    if (domain.min <= 0 && domain.max >= 0) return yPos(plot, domain, 0);
    return domain.min > 0 ? plot.top + plot.h : plot.top;
  }

  function xScale(plot, domain, value) {
    var span = domain.max - domain.min || 1;
    return plot.left + ((value - domain.min) / span) * plot.w;
  }

  function lineX(plot, index, count) {
    if (count <= 1) return plot.left + plot.w / 2;
    return plot.left + (index / (count - 1)) * plot.w;
  }

  // Labels sit on one constant step anchored at the last slot. The first slot is
  // labelled only when it lands on that step; no label is crowded in beside another.
  function categoryTickIndices(count, maxLabels) {
    if (!(count > 0)) return [];
    var maxCount = Math.max(2, maxLabels || 2);
    if (count <= maxCount) {
      var all = [];
      for (var j = 0; j < count; j++) all.push(j);
      return all;
    }
    var step = Math.max(1, Math.ceil((count - 1) / (maxCount - 1)));
    var out = [];
    for (var i = count - 1; i >= 0; i -= step) out.push(i);
    out.reverse();
    return out;
  }

  function xTickLimit(width, bucket) {
    var perLabel = bucket === "month" ? 86 : 52;
    return Math.max(2, Math.floor(width / perLabel));
  }

  function axisTitleFor(unit) {
    if (!unit) return "Value";
    if (unitKind(unit) === "duration") return "Duration";
    return AXIS_TITLES[unit] || unitLabel(unit);
  }

  // One y axis: the series of one unit and the domain they share.
  function metricAxis(series, unit, domain) {
    var maxAbs = Math.max(Math.abs(domain.min), Math.abs(domain.max));
    return {
      series: series,
      unit: unit,
      domain: domain,
      title: axisTitleFor(unit),
      panelLabel: unitLabel(unit),
      ticks: domain.ticks.map(function (tick) {
        return { value: tick, label: fmtAxisTick(tick, unit, maxAbs) };
      }),
      y: function (plot, value) {
        return yPos(plot, domain, value);
      },
      baseline: function (plot) {
        return zeroBaseline(plot, domain);
      },
    };
  }

  function rightAxisWidth(axis) {
    var longest = axis.title.length;
    axis.ticks.forEach(function (tick) {
      longest = Math.max(longest, tick.label.length);
    });
    return Math.ceil(longest * 6.8) + 14;
  }

  // Puts every axis on one plot: the first on the left, the others stacked
  // outward on the right. Falls back to one plot per axis when the axes would
  // leave too little room for the data.
  function planPlots(axes, W) {
    var right = 0;
    axes.forEach(function (axis, index) {
      if (index === 0) return;
      axis.rightOffset = right;
      right += rightAxisWidth(axis);
    });
    var fits =
      axes.length <= 2 ||
      (axes.length <= MAX_SHARED_AXES && W - PLOT_LEFT - right >= MIN_SHARED_WIDTH);
    if (axes.length > 1 && fits) return [{ axes: axes, right: right }];
    return axes.map(function (axis) {
      axis.rightOffset = undefined;
      return { axes: [axis], right: PLOT_RIGHT };
    });
  }

  // Bars on different axes must grow from the same line, so every domain gets
  // the same share below zero.
  function alignZero(domains) {
    var below = 0;
    var anyPositive = false;
    domains.forEach(function (domain) {
      below = Math.max(below, -domain.min / (domain.max - domain.min));
      if (domain.max > 0) anyPositive = true;
    });
    if (!(below > 0)) return;
    if (below >= 1) {
      if (!anyPositive) return;
      below = 0.5;
    }
    domains.forEach(function (domain) {
      if (-domain.min / (domain.max - domain.min) < below) {
        domain.min = (-below / (1 - below)) * domain.max;
      } else {
        domain.max = (-domain.min * (1 - below)) / below;
      }
    });
  }

  function drawValueAxis(group, plot, axis, shared) {
    var onRight = axis.rightOffset !== undefined;
    var axisX = onRight ? plot.left + plot.w + axis.rightOffset : plot.left;
    axis.ticks.forEach(function (tick) {
      var y = round2(axis.y(plot, tick.value));
      if (y < plot.top - 0.5 || y > plot.top + plot.h + 0.5) return;
      if (!onRight) {
        group.appendChild(
          svg("line", {
            x1: plot.left,
            y1: y,
            x2: plot.left + plot.w,
            y2: y,
            class: "chart-grid-line",
          })
        );
      }
      var label = svg("text", {
        x: onRight ? axisX + 8 : axisX - 8,
        y: round2(y + 4),
        "text-anchor": onRight ? "start" : "end",
        class: "chart-axis-text",
      });
      label.textContent = tick.label;
      group.appendChild(label);
    });
    if (!onRight) {
      group.appendChild(
        svg("line", {
          x1: plot.left,
          y1: plot.top + plot.h,
          x2: plot.left + plot.w,
          y2: plot.top + plot.h,
          class: "chart-axis-line",
        })
      );
    }
    group.appendChild(
      svg("line", {
        x1: axisX,
        y1: plot.top,
        x2: axisX,
        y2: plot.top + plot.h,
        class:
          "chart-axis-line" +
          (shared && axis.series.length === 1
            ? " chart-axis-series " + axis.series[0].colorClass
            : ""),
      })
    );
    if (shared || axis.showTitle) {
      var title = svg("text", {
        x: onRight ? axisX + 8 : 0,
        y: 12,
        "text-anchor": "start",
        class: "chart-axis-text chart-axis-title",
      });
      title.textContent = axis.title;
      group.appendChild(title);
    }
  }

  // Adds the panel, SVG layers and y axes of one planned plot.
  function openPlot(host, W, plots, index, title) {
    var axisList = plots[index].axes;
    var shared = axisList.length > 1;
    var paneled = plots.length > 1;
    var subplot = make("div", "chart-subplot");
    if (paneled) {
      subplot.appendChild(make("div", "chart-unit-label", axisList[0].panelLabel));
    }
    var wrapper = make("div", "chart-plot");
    subplot.appendChild(wrapper);
    host.appendChild(subplot);
    var bottom =
      index === plots.length - 1
        ? plots[index].bottom !== undefined
          ? plots[index].bottom
          : 30
        : 14;
    var hasAxisTitle = axisList.some(function (axis) {
      return Boolean(axis.showTitle);
    });
    var plot = createPlot(W, {
      bottom: bottom,
      top: shared ? 28 : hasAxisTitle ? 24 : 14,
      right: plots[index].right,
      label: title + (paneled ? " — " + axisList[0].panelLabel : ""),
    });
    var axes = svg("g", { class: "chart-axes" });
    var marks = svg("g", { class: "chart-marks" });
    var overlay = svg("g", { class: "chart-overlay" });
    plot.svg.appendChild(axes);
    plot.svg.appendChild(marks);
    plot.svg.appendChild(overlay);
    axisList.forEach(function (axis) {
      drawValueAxis(axes, plot, axis, shared);
    });
    wrapper.appendChild(plot.svg);
    return { wrapper: wrapper, plot: plot, axes: axes, marks: marks, overlay: overlay };
  }

  function plotSeriesOf(axes) {
    return axes.reduce(function (all, axis) {
      return all.concat(axis.series);
    }, []);
  }

  function xAnchor(x, plot, pad) {
    var margin = pad || 40;
    if (x > plot.left + plot.w - margin) return "end";
    if (x < plot.left + margin) return "start";
    return "middle";
  }

  function drawXAxis(group, plot, entries) {
    entries.forEach(function (entry) {
      var label = svg("text", {
        x: round2(entry.x),
        y: plot.top + plot.h + 18,
        "text-anchor": entry.anchor || xAnchor(entry.x, plot, 44),
        class: "chart-axis-text",
      });
      label.textContent = entry.label;
      group.appendChild(label);
    });
  }

  function addLegend(fig, entries) {
    if (!Array.isArray(entries) || !entries.length) return;
    var legend = make("div", "chart-legend");
    entries.forEach(function (entry, index) {
      var item = make("span", "chart-legend-item");
      var colorClass = entry.colorClass || "chart-series-" + ((index % 6) + 1);
      var dashClass = entry.dashClass || "";
      if (entry.swatchClass) {
        var meaningSwatch = make("span", "chart-swatch " + entry.swatchClass);
        if (entry.swatchStyle) meaningSwatch.setAttribute("style", entry.swatchStyle);
        item.appendChild(meaningSwatch);
      } else if (entry.shape === "line") {
        var lineSwatch = svg("svg", {
          class: "chart-swatch chart-swatch-line " + colorClass + dashClass,
          viewBox: "0 0 20 8",
          width: "20",
          height: "8",
          "aria-hidden": "true",
          focusable: "false",
        });
        lineSwatch.appendChild(
          svg("line", {
            x1: "1",
            y1: "4",
            x2: "19",
            y2: "4",
            class: "chart-line",
          })
        );
        item.appendChild(lineSwatch);
      } else {
        var swatchClass =
          "chart-swatch " + colorClass + dashClass + (entry.planned ? " chart-swatch-planned" : "");
        item.appendChild(make("span", swatchClass));
      }
      item.appendChild(document.createTextNode(entry.label));
      legend.appendChild(item);
    });
    fig.appendChild(legend);
  }

  function addNotes(fig, notes) {
    var unique = [];
    (Array.isArray(notes) ? notes : []).forEach(function (note) {
      if (typeof note === "string" && note.trim() && unique.indexOf(note) === -1) {
        unique.push(note);
      }
    });
    if (!unique.length) return;
    var box = make("div", "chart-notes");
    box.id = "chart-notes-" + ++notesSeq;
    var rows = unique.map(function (note) {
      var row = make("div", "chart-note", note);
      box.appendChild(row);
      return row;
    });
    if (rows.length > COLLAPSED_NOTE_COUNT) {
      var hiddenCount = rows.length - COLLAPSED_NOTE_COUNT;
      var hiddenLabel =
        "Show " + hiddenCount + (hiddenCount === 1 ? " more note" : " more notes");
      var collapsed = rows.slice(COLLAPSED_NOTE_COUNT);
      collapsed.forEach(function (row) {
        row.hidden = true;
      });
      var toolbar = make("div", "chart-toolbar");
      var toggle = make("button", "chart-toggle chart-notes-toggle", hiddenLabel);
      toggle.type = "button";
      toggle.setAttribute("aria-expanded", "false");
      toggle.setAttribute("aria-controls", box.id);
      toggle.addEventListener("click", function () {
        var expanded = toggle.getAttribute("aria-expanded") === "true";
        var next = !expanded;
        collapsed.forEach(function (row) {
          row.hidden = !next;
        });
        toggle.setAttribute("aria-expanded", next ? "true" : "false");
        toggle.textContent = next ? "Show fewer notes" : hiddenLabel;
      });
      toolbar.appendChild(toggle);
      box.appendChild(toolbar);
    }
    fig.appendChild(box);
  }

  function buildDataTable(columns, rows, bucket) {
    var table = make("table", "chart-data-table");
    var thead = document.createElement("thead");
    var headRow = document.createElement("tr");
    var headLabels = [bucketWord(bucket)].concat(
      columns.map(function (column) {
        return typeof column === "string" ? column : column.label;
      })
    );
    headLabels.forEach(function (label) {
      var th = make("th", null, label);
      th.scope = "col";
      headRow.appendChild(th);
    });
    thead.appendChild(headRow);
    table.appendChild(thead);

    var tbody = document.createElement("tbody");
    rows.forEach(function (row) {
      var tr = document.createElement("tr");
      var th = make("th", null, row.label);
      th.scope = "row";
      tr.appendChild(th);
      row.cells.forEach(function (cell) {
        tr.appendChild(make("td", null, cell));
      });
      tbody.appendChild(tr);
    });
    table.appendChild(tbody);
    return table;
  }

  function makeDataWrap(columns, rows, bucket) {
    var wrapper = make("div", "chart-data");
    wrapper.appendChild(buildDataTable(columns, rows, bucket));
    return wrapper;
  }

  function categoricalTableWrap(series, dates, bucket) {
    var columns = series.map(function (item) {
      return item.label;
    });
    var rows = dates.map(function (date) {
      return {
        label: formatTick(date, bucket),
        cells: series.map(function (item) {
          var point = item.map[date];
          return (
            partialPrefix(point, item.metric) +
            fmtValue(point && isNum(point.value) ? point.value : null, item.unit)
          );
        }),
      };
    });
    return makeDataWrap(columns, rows, bucket);
  }

  function panelTitleFor(group) {
    if (!group) return "";
    if (group.metric) return metricLabel(group.metric);
    return unitLabel(group.unit);
  }

  function groupedTableWrap(groups, dates, bucket) {
    if (!groups || groups.length <= 1) {
      return groups && groups.length ? categoricalTableWrap(groups[0].series, dates, bucket) : null;
    }
    var wrapper = make("div", "chart-data");
    groups.forEach(function (group) {
      var panel = make("div", "chart-data-panel");
      panel.appendChild(make("div", "chart-data-title", panelTitleFor(group)));
      var columns = group.series.map(function (item) {
        return item.label;
      });
      var rows = dates.map(function (date) {
        return {
          label: formatTick(date, bucket),
          cells: group.series.map(function (item) {
            var point = item.map[date];
            return (
              partialPrefix(point, item.metric) +
              fmtValue(point && isNum(point.value) ? point.value : null, item.unit)
            );
          }),
        };
      });
      panel.appendChild(buildDataTable(columns, rows, bucket));
      wrapper.appendChild(panel);
    });
    return wrapper;
  }

  function legendFromSeries(seriesList, options) {
    var opts = options || {};
    var out = [];
    var seen = {};
    (seriesList || []).forEach(function (item) {
      if (item.omitLegend) return;
      var label = item.plotLabel || item.label;
      var key = label + "|" + item.colorClass + (item.dashClass || "");
      if (seen[key]) return;
      seen[key] = true;
      out.push({
        label: label,
        colorClass: item.colorClass,
        dashClass: item.dashClass || "",
        planned: opts.neutralSwatches ? false : item.nature === "planned",
        shape: opts.shape || "",
      });
    });
    return out;
  }

  function figureLegend(seriesList, shape) {
    var styleEntries = styleLegendEntries(seriesList);
    var entries = legendFromSeries(seriesList, {
      neutralSwatches: styleEntries.length > 0,
      shape: shape,
    });
    return entries.concat(styleEntries);
  }

  function finishFigure(fig, state, info) {
    var data = info || {};
    addLegend(fig, data.legend);
    addNotes(fig, data.notes);
    if (data.dataWrap) {
      var toolbar = make("div", "chart-toolbar");
      var toggle = make("button", "chart-toggle", state.tableOpen ? "Hide data" : "Show data");
      toggle.type = "button";
      toggle.setAttribute("aria-expanded", state.tableOpen ? "true" : "false");
      data.dataWrap.hidden = !state.tableOpen;
      toggle.addEventListener("click", function () {
        state.tableOpen = !state.tableOpen;
        data.dataWrap.hidden = !state.tableOpen;
        toggle.setAttribute("aria-expanded", state.tableOpen ? "true" : "false");
        toggle.textContent = state.tableOpen ? "Hide data" : "Show data";
        if (typeof state.onTableToggle === "function") state.onTableToggle(state.tableOpen);
      });
      toolbar.appendChild(toggle);
      fig.appendChild(toolbar);
      fig.appendChild(data.dataWrap);
    }
  }

  function groupByMetric(seriesList) {
    var groups = [];
    var byKey = {};
    seriesList.forEach(function (item) {
      var unit = item.unit || "";
      var metric = item.metric || "";
      var key = metric + "|" + unit;
      if (!byKey[key]) {
        byKey[key] = { key: key, metric: metric, unit: unit, series: [] };
        groups.push(byKey[key]);
      }
      byKey[key].series.push(item);
    });
    return groups;
  }

  function groupByUnit(seriesList) {
    var groups = [];
    var byUnit = {};
    seriesList.forEach(function (item) {
      var unit = item.unit || "";
      if (!byUnit[unit]) {
        byUnit[unit] = { unit: unit, series: [] };
        groups.push(byUnit[unit]);
      }
      byUnit[unit].series.push(item);
    });
    return groups;
  }

  function titleNamesLabel(title, label) {
    if (!title || !label) return false;
    var lowerTitle = String(title).toLowerCase();
    var lowerLabel = String(label).toLowerCase();
    var index = lowerTitle.indexOf(lowerLabel);
    if (index === -1) return false;
    var before = index === 0 || !/[a-z0-9]/.test(lowerTitle.charAt(index - 1));
    var afterIndex = index + lowerLabel.length;
    var after =
      afterIndex >= lowerTitle.length || !/[a-z0-9]/.test(lowerTitle.charAt(afterIndex));
    return before && after;
  }

  function droppedAthleteForTitle(seriesList, title) {
    var labels = [];
    (seriesList || []).forEach(function (item) {
      var label = item.originalLabel || item.label;
      if (label && labels.indexOf(label) === -1) labels.push(label);
    });
    if (labels.length !== 1) return "";
    return titleNamesLabel(title, labels[0]) ? labels[0] : "";
  }

  function preparePlotLabels(groupSeries, title, chartSeriesCount) {
    var metrics = [];
    groupSeries.forEach(function (item) {
      if (item.metric && metrics.indexOf(item.metric) === -1) metrics.push(item.metric);
    });
    var multi = metrics.length > 1;
    var hasPlanned = groupSeries.some(function (item) {
      return item.nature === "planned";
    });
    var hasCompleted = groupSeries.some(function (item) {
      return item.nature === "completed";
    });
    // The outline style only tells planned from completed within one unit.
    var mixedPlannedCompleted =
      hasPlanned && hasCompleted && groupByUnit(groupSeries).length === 1;
    var dropAthlete = droppedAthleteForTitle(groupSeries, title);
    groupSeries.forEach(function (item) {
      item.omitLegend = false;
      if (dropAthlete) {
        if (multi) {
          var metricOnly = metricLabel(item.metric);
          if (metricOnly && metricOnly.toLowerCase() !== String(dropAthlete).toLowerCase()) {
            item.plotLabel = metricOnly;
          } else if (chartSeriesCount === 1) {
            item.plotLabel = "";
            item.omitLegend = true;
          } else {
            item.plotLabel = item.label;
          }
          return;
        }
        if (chartSeriesCount === 1) {
          item.plotLabel = "";
          item.omitLegend = true;
          return;
        }
        item.plotLabel = metricLabel(item.metric) || item.label;
        return;
      }
      if (!multi) {
        item.plotLabel = item.label;
        return;
      }
      var keepAthleteOnly =
        mixedPlannedCompleted && (item.nature === "planned" || item.nature === "completed");
      if (keepAthleteOnly) {
        item.plotLabel = item.label;
      } else {
        var prefix = metricLabel(item.metric);
        item.plotLabel = prefix && prefix !== item.label ? prefix + " · " + item.label : item.label;
      }
    });
  }

  function metricCount(seriesList) {
    var metrics = [];
    (seriesList || []).forEach(function (item) {
      if (item.metric && metrics.indexOf(item.metric) === -1) metrics.push(item.metric);
    });
    return metrics.length;
  }

  function styleLegendEntries(seriesList) {
    if (metricCount(seriesList) <= 1) return [];
    var hasPlanned = false;
    var hasCompleted = false;
    (seriesList || []).forEach(function (item) {
      if (item.nature === "planned") hasPlanned = true;
      if (item.nature === "completed") hasCompleted = true;
    });
    var out = [];
    if (hasPlanned) {
      out.push({
        label: "Planned",
        swatchClass: "chart-swatch-meaning chart-swatch-planned",
      });
    }
    if (hasCompleted) {
      out.push({ label: "Completed", swatchClass: "chart-swatch-meaning" });
    }
    return out;
  }

  function subtitleParts(results, seriesForWho) {
    var parts = [];
    var who = [];
    (seriesForWho || []).forEach(function (series) {
      var label = series.originalLabel || series.label;
      if (label && who.indexOf(label) === -1) who.push(label);
    });
    if (who.length) parts.push(who.join(", "));

    var metrics = [];
    (results || []).forEach(function (result) {
      var label = metricLabel(result.metric);
      if (label && metrics.indexOf(label) === -1) metrics.push(label);
    });
    if (metrics.length) parts.push(metrics.join(", "));

    var start = null;
    var end = null;
    (results || []).forEach(function (result) {
      if (typeof result.start === "string" && (!start || result.start < start)) start = result.start;
      if (typeof result.end === "string" && (!end || result.end > end)) end = result.end;
    });
    if (start || end) {
      var range = formatDateRange(start, end);
      if (range) parts.push(range);
    }
    return parts;
  }

  function createHoverHandle(opts) {
    var wrapper = opts.wrapper;
    var plot = opts.plot;
    var W = opts.W;
    var H = opts.H;
    var tooltip = make("div", "chart-tooltip");
    tooltip.hidden = true;
    tooltip.setAttribute("aria-hidden", "true");
    wrapper.appendChild(tooltip);
    var guide = svg("line", {
      x1: 0,
      y1: plot.top,
      x2: 0,
      y2: plot.top + plot.h,
      class: "chart-hover-line",
      visibility: "hidden",
    });
    opts.overlay.appendChild(guide);

    function fillTooltip(index) {
      clear(tooltip);
      var date = opts.dates[index];
      tooltip.appendChild(make("div", "chart-tooltip-date", formatBucket(date, opts.bucket)));
      var any = false;
      opts.series.forEach(function (series) {
        var point = series.map[date];
        var hasVal = point && isNum(point.value);
        if (!hasVal && !withinRange(date, series)) return;
        var row = make("div", "chart-tooltip-row");
        var swatchClass =
          "chart-swatch " +
          series.colorClass +
          (series.dashClass || "") +
          (series.nature === "planned" ? " chart-swatch-planned" : "");
        row.appendChild(make("span", swatchClass));
        row.appendChild(make("span", "chart-tooltip-label", series.plotLabel || series.label));
        row.appendChild(
          make(
            "span",
            "chart-tooltip-value",
            hasVal ? partialPrefix(point, series.metric) + fmtDisplay(point.value, series.unit) : "no data"
          )
        );
        tooltip.appendChild(row);
        any = true;
      });
      if (!any) tooltip.appendChild(make("div", "chart-tooltip-row", "No data"));
    }

    var handle = {
      dates: opts.dates,
      bucket: opts.bucket,
      series: opts.series,
      mode: opts.mode,
      band: opts.band || 0,
      xFor: opts.xFor,
      showGuide: function (index) {
        var x = round2(opts.xFor(index));
        guide.setAttribute("x1", x);
        guide.setAttribute("x2", x);
        guide.setAttribute("visibility", "visible");
      },
      hideGuide: function () {
        guide.setAttribute("visibility", "hidden");
      },
      showTooltip: function (index) {
        fillTooltip(index);
        tooltip.hidden = false;
        var rect = wrapper.getBoundingClientRect();
        var wpx = rect.width || W;
        var hpx = rect.height || H;
        var x = opts.xFor(index);
        var y = opts.yFor(index);
        var leftPx = (x / W) * wpx;
        var topPx = (y / H) * hpx;
        var tw = tooltip.offsetWidth || 140;
        var th = tooltip.offsetHeight || 40;
        var left = Math.max(tw / 2 + 4, Math.min(wpx - tw / 2 - 4, leftPx));
        tooltip.style.left = round2(left) + "px";
        if (topPx < th + 20) {
          tooltip.classList.add("chart-tooltip-below");
          tooltip.style.top = round2(Math.min(hpx - th - 4, topPx + 12)) + "px";
        } else {
          tooltip.classList.remove("chart-tooltip-below");
          tooltip.style.top = round2(topPx - 8) + "px";
        }
      },
      hideTooltip: function () {
        tooltip.hidden = true;
      },
      attachPointer: function (onIndex, onOut) {
        wrapper.addEventListener("pointermove", function (event) {
          var rect = wrapper.getBoundingClientRect();
          if (!rect.width) return;
          var localX = (event.clientX - rect.left) * (W / rect.width);
          if (localX < plot.left || localX > plot.left + plot.w) {
            onOut();
            return;
          }
          var idx;
          if (handle.mode === "bar") {
            idx = Math.floor((localX - plot.left) / (handle.band || 1));
          } else {
            idx = 0;
            var best = Infinity;
            for (var i = 0; i < opts.dates.length; i++) {
              var distance = Math.abs(opts.xFor(i) - localX);
              if (distance < best) {
                best = distance;
                idx = i;
              }
            }
          }
          idx = Math.max(0, Math.min(opts.dates.length - 1, idx));
          onIndex(idx);
        });
        wrapper.addEventListener("pointerleave", function () {
          onOut();
        });
      },
    };
    return handle;
  }

  function createHoverController(fig, handles) {
    if (!handles.length) return;
    var activeIndex = null;
    var activeHandle = handles[0];
    var live = fig.querySelector(".chart-live");
    if (!live) {
      live = make("div", "chart-live");
      live.setAttribute("aria-live", "polite");
      live.setAttribute("aria-atomic", "true");
      fig.appendChild(live);
    }

    function announce(handle, index) {
      var date = handle.dates[index];
      var parts = [formatBucket(date, handle.bucket)];
      handle.series.forEach(function (series) {
        var point = series.map[date];
        var value =
          point && isNum(point.value)
            ? partialPrefix(point, series.metric) + fmtDisplay(point.value, series.unit)
            : "no data";
        parts.push((series.plotLabel || series.label) + " " + value);
      });
      live.textContent = parts.join(", ");
    }

    function hideAll() {
      activeIndex = null;
      handles.forEach(function (handle) {
        handle.hideGuide();
        handle.hideTooltip();
      });
    }

    function showAt(index, source, shouldAnnounce) {
      var count = handles[0].dates.length;
      if (!count) return;
      index = Math.max(0, Math.min(count - 1, index));
      var target = source || activeHandle || handles[0];
      activeIndex = index;
      activeHandle = target;
      handles.forEach(function (handle) {
        handle.showGuide(index);
        if (handle !== target) handle.hideTooltip();
      });
      target.showTooltip(index);
      if (shouldAnnounce) announce(target, index);
    }

    handles.forEach(function (handle) {
      handle.attachPointer(
        function (index) {
          showAt(index, handle);
        },
        function () {
          hideAll();
        }
      );
    });

    fig.addEventListener("keydown", function (event) {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      if (
        event.target &&
        event.target !== fig &&
        event.target.closest &&
        event.target.closest("button, .chart-data")
      ) {
        return;
      }
      event.preventDefault();
      var count = handles[0].dates.length;
      if (!count) return;
      var next;
      if (activeIndex === null) {
        next = event.key === "ArrowRight" ? 0 : count - 1;
      } else {
        next = (activeIndex + (event.key === "ArrowRight" ? 1 : -1) + count) % count;
      }
      showAt(next, activeHandle || handles[0], true);
    });

    fig.addEventListener("blur", function () {
      hideAll();
    });
  }

  function renderLineOrArea(fig, state, ctx, view) {
    var title = ctx.title;
    var series = ctx.series;
    var dates = ctx.dates;
    var bucket = ctx.bucket;
    if (!series.length || !dates.length) {
      fig.appendChild(make("div", "chart-empty", "No data to display."));
      return { legend: null, notes: ctx.notes, dataWrap: null, summary: title + ". No data." };
    }
    prepareSeriesStyles(series);
    var tableGroups = groupByMetric(series);
    var host = make("div", "chart-plots");
    fig.appendChild(host);
    var handles = [];
    var n = dates.length;
    var W = measureWidth(host, fig, 320);

    var valueAxes = [];
    groupByUnit(series).forEach(function (group) {
      var min = Infinity;
      var max = -Infinity;
      var hasZero = false;
      group.series.forEach(function (item) {
        dates.forEach(function (date) {
          var point = item.map[date];
          if (point && isNum(point.value)) {
            if (point.value < min) min = point.value;
            if (point.value > max) max = point.value;
            if (point.value === 0) hasZero = true;
          }
        });
      });
      if (!isFinite(min) || !isFinite(max)) return;
      var includeZero = view === "area" || hasZero;
      valueAxes.push(
        metricAxis(group.series, group.unit, niceDomain(min, max, includeZero, group.unit))
      );
    });
    var plots = planPlots(valueAxes, W);
    if (plots.length > 1) {
      ctx.notes.push("Series with different units are shown in separate panels.");
    }
    var anyMissingMark = false;

    plots.forEach(function (planned, pi) {
      var isLast = pi === plots.length - 1;
      var plotSeries = plotSeriesOf(planned.axes);
      preparePlotLabels(plotSeries, title, series.length);
      resolvePlotCollisions(plotSeries);
      var panel = openPlot(host, W, plots, pi, title);
      var plot = panel.plot;
      var axes = panel.axes;
      var marks = panel.marks;

      var xs = dates.map(function (date, index) {
        return lineX(plot, index, n);
      });
      var tickIdx = categoryTickIndices(n, xTickLimit(plot.w, bucket));
      if (isLast) {
        drawXAxis(
          axes,
          plot,
          tickIdx.map(function (index) {
            return { x: xs[index], label: formatTick(dates[index], bucket) };
          })
        );
      }
      var missingY = planned.axes[0].baseline(plot);
      var missingByDate = {};
      var showDots = n <= 31;

      function drawSeries(axis, item) {
        var domain = axis.domain;
        var baselineY = axis.baseline(plot);
        var g = svg("g", { class: "chart-series " + item.colorClass + (item.dashClass || "") });
        var valid = [];
        dates.forEach(function (date, idx) {
          var point = item.map[date];
          var val = point && isNum(point.value) ? point.value : null;
          if (val === null) {
            if (withinRange(date, item)) {
              var cur = isCurrentBucket(date, bucket, item);
              if (!missingByDate[idx]) missingByDate[idx] = { current: cur };
              else if (cur) missingByDate[idx].current = true;
            }
            return;
          }
          valid.push({
            idx: idx,
            x: xs[idx],
            y: yPos(plot, domain, val),
            value: val,
            partial: pointPartial(point, item.metric),
            current: isCurrentBucket(date, bucket, item),
          });
        });

        var validSet = {};
        valid.forEach(function (pt) {
          validSet[pt.idx] = true;
        });

        var drawArea =
          Math.abs(domain.min) < 1e-9 &&
          (item.nature === "completed" || (item.nature !== "planned" && view === "area"));
        for (var i = 0; i < valid.length - 1; i++) {
          var p0 = valid[i];
          var p1 = valid[i + 1];
          if (p1.idx !== p0.idx + 1) continue;
          var currentSeg = p0.current || p1.current;
          if (drawArea) {
            var areaPath =
              "M " + round2(p0.x) + " " + round2(baselineY) +
              " L " + round2(p0.x) + " " + round2(p0.y) +
              " L " + round2(p1.x) + " " + round2(p1.y) +
              " L " + round2(p1.x) + " " + round2(baselineY) + " Z";
            g.appendChild(
              svg("path", { d: areaPath, class: "chart-area", opacity: currentSeg ? 0.45 : null })
            );
          }
          var linePath =
            "M " + round2(p0.x) + " " + round2(p0.y) + " L " + round2(p1.x) + " " + round2(p1.y);
          g.appendChild(
            svg("path", { d: linePath, class: "chart-line", opacity: currentSeg ? 0.45 : null })
          );
        }

        valid.forEach(function (pt) {
          var isolated = !validSet[pt.idx - 1] && !validSet[pt.idx + 1];
          if (showDots || isolated || pt.partial) {
            var dotClass = "chart-dot" + (item.nature === "planned" ? " chart-dot-planned" : "");
            var dotOpacity = pt.current ? 0.45 : null;
            g.appendChild(
              svg("circle", {
                cx: round2(pt.x),
                cy: round2(pt.y),
                r: pt.partial ? 3 : 2.6,
                class: dotClass,
                opacity: dotOpacity,
              })
            );
            if (pt.partial) {
              appendPartialCircle(
                g,
                {
                  cx: round2(pt.x),
                  cy: round2(pt.y),
                  r: 3,
                  opacity: dotOpacity,
                },
                partialPattern(plot)
              );
            }
          }
          if (pt.value === 0) {
            g.appendChild(
              svg("line", {
                x1: round2(pt.x - 4),
                x2: round2(pt.x + 4),
                y1: round2(baselineY),
                y2: round2(baselineY),
                class: "chart-zero",
                opacity: pt.current ? 0.45 : null,
              })
            );
          }
        });
        marks.appendChild(g);
      }
      planned.axes.forEach(function (axis) {
        axis.series.forEach(function (item) {
          drawSeries(axis, item);
        });
      });

      Object.keys(missingByDate).forEach(function (key) {
        var idx = parseInt(key, 10);
        var info = missingByDate[idx];
        anyMissingMark = true;
        appendMissingMark(
          marks,
          xs[idx],
          missingY,
          info.current ? 0.45 : null,
          plot
        );
      });

      handles.push(
        createHoverHandle({
          wrapper: panel.wrapper,
          overlay: panel.overlay,
          plot: plot,
          W: W,
          H: plot.H,
          dates: dates,
          bucket: bucket,
          series: plotSeries,
          mode: "line",
          xFor: function (index) {
            return xs[index];
          },
          yFor: function (index) {
            var best = null;
            planned.axes.forEach(function (axis) {
              axis.series.forEach(function (item) {
                var point = item.map[dates[index]];
                if (point && isNum(point.value)) {
                  var y = axis.y(plot, point.value);
                  if (best === null || y < best) best = y;
                }
              });
            });
            return best === null ? missingY : best;
          },
        })
      );
    });

    createHoverController(fig, handles);

    var kind = view === "area" ? "Area chart" : "Line chart";
    var summary =
      title + ". " + kind + ". " +
      (ctx.subtitle ? ctx.subtitle + ". " : "") +
      dates.length + " " + bucketPlural(bucket) + ".";
    var legend = figureLegend(series, "line");
    if (anyMissingMark) legend.push(noDataLegendEntry());
    return {
      legend: legend,
      notes: ctx.notes,
      dataWrap: groupedTableWrap(tableGroups, dates, bucket),
      summary: summary,
    };
  }

  function renderBars(fig, state, ctx, view) {
    var title = ctx.title;
    var series = ctx.series;
    var dates = ctx.dates;
    var bucket = ctx.bucket;
    var notes = ctx.notes;
    if (!series.length || !dates.length) {
      fig.appendChild(make("div", "chart-empty", "No data to display."));
      return { legend: null, notes: notes, dataWrap: null, summary: title + ". No data." };
    }
    prepareSeriesStyles(series);
    var tableGroups = groupByMetric(series);
    var host = make("div", "chart-plots");
    fig.appendChild(host);
    var handles = [];
    var n = dates.length;
    var W = measureWidth(host, fig, 320);
    var sideBySideNoted = false;
    var anyStacked = false;

    var valueAxes = [];
    groupByUnit(series).forEach(function (group) {
      var clusters = clusterBarSeries(group.series);
      var axisSeries = [];
      clusters.forEach(function (cluster) {
        cluster.items.forEach(function (item) {
          axisSeries.push(item);
        });
      });
      var hasNonAdditive = group.series.some(function (item) {
        return NON_ADDITIVE[item.metric];
      });
      var stacked = view === "stacked_bar" && !hasNonAdditive;
      if (stacked) anyStacked = true;
      if (
        view === "stacked_bar" &&
        !stacked &&
        group.series.length > 1 &&
        !sideBySideNoted
      ) {
        notes.push("Durations and distances are shown side by side, not stacked.");
        sideBySideNoted = true;
      }

      var min = Infinity;
      var max = -Infinity;
      var hasAny = false;
      if (stacked) {
        dates.forEach(function (date) {
          var pos = 0;
          var neg = 0;
          axisSeries.forEach(function (item) {
            var point = item.map[date];
            if (point && isNum(point.value)) {
              hasAny = true;
              if (point.value >= 0) pos += point.value;
              else neg += point.value;
            }
          });
          if (pos > max) max = pos;
          if (neg < min) min = neg;
        });
      } else {
        axisSeries.forEach(function (item) {
          dates.forEach(function (date) {
            var point = item.map[date];
            if (point && isNum(point.value)) {
              hasAny = true;
              if (point.value < min) min = point.value;
              if (point.value > max) max = point.value;
            }
          });
        });
      }
      if (!hasAny) return;

      var axis = metricAxis(axisSeries, group.unit, niceDomain(min, max, true, group.unit));
      axis.stacked = stacked;
      axis.clusters = clusters;
      valueAxes.push(axis);
    });
    var plots = planPlots(valueAxes, W);
    if (plots.length > 1) {
      notes.push("Series with different units are shown in separate panels.");
    }
    var anyMissingMark = false;

    plots.forEach(function (planned, pi) {
      var isLast = pi === plots.length - 1;
      var plotSeries = plotSeriesOf(planned.axes);
      preparePlotLabels(plotSeries, title, series.length);
      resolvePlotCollisions(plotSeries);
      if (planned.axes.length > 1) {
        alignZero(
          planned.axes.map(function (axis) {
            return axis.domain;
          })
        );
      }
      var panel = openPlot(host, W, plots, pi, title);
      var plot = panel.plot;
      var axes = panel.axes;
      var marks = panel.marks;
      var band = plot.w / n;
      var tickIdx = categoryTickIndices(n, xTickLimit(plot.w, bucket));
      if (isLast) {
        drawXAxis(
          axes,
          plot,
          tickIdx.map(function (index) {
            return {
              x: plot.left + (index + 0.5) * band,
              label: formatTick(dates[index], bucket),
              anchor: "middle",
            };
          })
        );
      }
      var zeroY = planned.axes[0].y(plot, 0);

      function drawStackedBars(axis, offset, width) {
        dates.forEach(function (date, index) {
          var posBase = 0;
          var negBase = 0;
          var x = plot.left + index * band + (band - groupWidth) / 2 + offset;
          var dateZero = false;
          var dateCurrentZero = false;
          var dateCurrent = false;
          var datePartialZero = false;
          var missing = false;
          var missingCurrent = false;
          axis.series.forEach(function (item) {
            var point = item.map[date];
            var val = point && isNum(point.value) ? point.value : null;
            var current = isCurrentBucket(date, bucket, item);
            if (val === null) {
              if (withinRange(date, item)) {
                missing = true;
                if (current) missingCurrent = true;
              }
              return;
            }
            if (current) dateCurrent = true;
            if (val === 0) {
              dateZero = true;
              if (current) dateCurrentZero = true;
              if (pointPartial(point, item.metric)) datePartialZero = true;
              return;
            }
            var base = val >= 0 ? posBase : negBase;
            var top = base + val;
            var y0 = axis.y(plot, base);
            var y1 = axis.y(plot, top);
            var y = Math.min(y0, y1);
            var height = Math.abs(y1 - y0);
            if (height > 0) {
              var rectClass =
                "chart-bar " +
                item.colorClass +
                (item.dashClass || "") +
                (item.nature === "planned" ? " chart-bar-planned" : "");
              marks.appendChild(
                svg("rect", {
                  x: round2(x),
                  y: round2(y),
                  width: round2(width),
                  height: round2(height),
                  rx: 1,
                  class: rectClass,
                  opacity: current ? 0.45 : null,
                })
              );
              if (pointPartial(point, item.metric)) {
                appendPartialOverlay(
                  marks,
                  {
                    x: round2(x),
                    y: round2(y),
                    width: round2(width),
                    height: round2(height),
                    rx: 1,
                    opacity: current ? 0.45 : null,
                  },
                  partialPattern(plot)
                );
              }
            }
            if (val >= 0) posBase = top;
            else negBase = top;
          });
          if (dateZero) {
            marks.appendChild(
              svg("line", {
                x1: round2(x),
                x2: round2(x + width),
                y1: round2(zeroY),
                y2: round2(zeroY),
                class: "chart-zero",
                opacity: dateCurrentZero || dateCurrent ? 0.45 : null,
              })
            );
          }
          if (datePartialZero) {
            var zeroMarkWidth = Math.min(width, 8);
            appendPartialOverlay(
              marks,
              {
                x: round2(x + (width - zeroMarkWidth) / 2),
                y: round2(zeroY - 3),
                width: round2(zeroMarkWidth),
                height: 3,
                rx: 1,
              },
              partialPattern(plot)
            );
          }
          if (missing) {
            anyMissingMark = true;
            appendMissingMark(
              marks,
              x + width / 2,
              zeroY,
              missingCurrent ? 0.45 : null,
              plot
            );
          }
        });
      }

      function drawSeriesBars(axis, item, offset, slotWidth) {
        var gap = slotWidth > 4 ? 1 : 0;
        dates.forEach(function (date, index) {
          var point = item.map[date];
          var val = point && isNum(point.value) ? point.value : null;
          var current = isCurrentBucket(date, bucket, item);
          var slotX = plot.left + index * band + (band - groupWidth) / 2 + offset;
          var barX = slotX + gap / 2;
          var width = Math.max(1, slotWidth - gap);
          if (val === null) {
            if (withinRange(date, item)) {
              anyMissingMark = true;
              appendMissingMark(
                marks,
                slotX + slotWidth / 2,
                zeroY,
                current ? 0.45 : null,
                plot
              );
            }
            return;
          }
          if (val === 0) {
            marks.appendChild(
              svg("line", {
                x1: round2(barX),
                x2: round2(barX + width),
                y1: round2(zeroY),
                y2: round2(zeroY),
                class: "chart-zero " + item.colorClass + (item.dashClass || ""),
                opacity: current ? 0.45 : null,
              })
            );
            if (pointPartial(point, item.metric)) {
              var zeroMarkWidth = Math.min(width, 8);
              appendPartialOverlay(
                marks,
                {
                  x: round2(barX + (width - zeroMarkWidth) / 2),
                  y: round2(zeroY - 3),
                  width: round2(zeroMarkWidth),
                  height: 3,
                  rx: 1,
                  opacity: current ? 0.45 : null,
                },
                partialPattern(plot)
              );
            }
            return;
          }
          var valueY = axis.y(plot, val);
          var y = Math.min(zeroY, valueY);
          var height = Math.abs(valueY - zeroY);
          if (!(height > 0)) return;
          var rectClass =
            "chart-bar " +
            item.colorClass +
            (item.dashClass || "") +
            (item.nature === "planned" ? " chart-bar-planned" : "");
          marks.appendChild(
            svg("rect", {
              x: round2(barX),
              y: round2(y),
              width: round2(width),
              height: round2(height),
              rx: 1,
              class: rectClass,
              opacity: current ? 0.45 : null,
            })
          );
          if (pointPartial(point, item.metric)) {
            appendPartialOverlay(
              marks,
              {
                x: round2(barX),
                y: round2(y),
                width: round2(width),
                height: round2(height),
                rx: 1,
                opacity: current ? 0.45 : null,
              },
              partialPattern(plot)
            );
          }
        });
      }

      // A stacked axis takes one slot; otherwise every series takes its own.
      var slotClusters = [];
      planned.axes.forEach(function (axis) {
        if (axis.stacked) {
          slotClusters.push({ axis: axis, items: [null] });
          return;
        }
        axis.clusters.forEach(function (cluster) {
          slotClusters.push({ axis: axis, items: cluster.items });
        });
      });
      var slotCount = slotClusters.reduce(function (total, cluster) {
        return total + cluster.items.length;
      }, 0);
      var onlyStack = slotCount === 1 && planned.axes[0].stacked;
      var groupWidth = onlyStack ? Math.max(1, band * 0.58) : band * 0.72;
      var clusterGap =
        slotClusters.length > 1 ? Math.max(2, Math.min(6, band * 0.04)) : 0;
      var eachWidth = Math.max(
        1,
        (groupWidth - clusterGap * (slotClusters.length - 1)) / slotCount
      );
      var cursorX = 0;
      slotClusters.forEach(function (cluster) {
        cluster.items.forEach(function (item, si) {
          var offset = cursorX + si * eachWidth;
          if (item) drawSeriesBars(cluster.axis, item, offset, eachWidth);
          else drawStackedBars(cluster.axis, offset, eachWidth);
        });
        cursorX += cluster.items.length * eachWidth + clusterGap;
      });

      function axisTopY(axis, date) {
        var values = [];
        axis.series.forEach(function (item) {
          var point = item.map[date];
          if (point && isNum(point.value)) values.push(point.value);
        });
        if (!values.length) return zeroY;
        if (!axis.stacked) return axis.y(plot, Math.max.apply(null, values));
        var pos = 0;
        var neg = 0;
        values.forEach(function (value) {
          if (value >= 0) pos += value;
          else neg += value;
        });
        return axis.y(plot, pos !== 0 ? pos : neg);
      }

      handles.push(
        createHoverHandle({
          wrapper: panel.wrapper,
          overlay: panel.overlay,
          plot: plot,
          W: W,
          H: plot.H,
          dates: dates,
          bucket: bucket,
          series: plotSeries,
          mode: "bar",
          band: band,
          xFor: function (index) {
            return plot.left + (index + 0.5) * band;
          },
          yFor: function (index) {
            return Math.min.apply(
              null,
              planned.axes.map(function (axis) {
                return axisTopY(axis, dates[index]);
              })
            );
          },
        })
      );
    });

    createHoverController(fig, handles);

    var kind = view === "stacked_bar" && anyStacked ? "Stacked bar chart" : "Bar chart";
    var summary =
      title + ". " + kind + ". " +
      (ctx.subtitle ? ctx.subtitle + ". " : "") +
      dates.length + " " + bucketPlural(bucket) + ".";
    var legend = figureLegend(series);
    if (anyMissingMark) legend.push(noDataLegendEntry());
    return {
      legend: legend,
      notes: notes,
      dataWrap: groupedTableWrap(tableGroups, dates, bucket),
      summary: summary,
    };
  }

  function renderScatter(fig, state, ctx) {
    var title = ctx.title;
    var results = ctx.results;
    var bucket = ctx.bucket;
    var notes = ctx.notes;
    if (results.length < 2) {
      var message = "Scatter view needs two metric results.";
      fig.appendChild(make("div", "chart-empty", message));
      return { legend: null, notes: notes, dataWrap: null, summary: title + ". " + message };
    }
    var xResult = results[0];
    var yResult = results[1];
    var xSeriesList = Array.isArray(xResult.series) ? xResult.series : [];
    var ySeriesList = Array.isArray(yResult.series) ? yResult.series : [];
    var pairs = [];

    xSeriesList.forEach(function (xSeries, xi) {
      if (!xSeries || typeof xSeries !== "object") return;
      var key = xSeries.key !== null && xSeries.key !== undefined ? String(xSeries.key) : "series-" + xi;
      var ySeries = null;
      for (var j = 0; j < ySeriesList.length; j++) {
        if (ySeriesList[j] && String(ySeriesList[j].key) === key) {
          ySeries = ySeriesList[j];
          break;
        }
      }
      if (!ySeries && xSeriesList.length === 1 && ySeriesList.length === 1) {
        ySeries = ySeriesList[0];
      }
      if (!ySeries) return;
      var yMap = pointMap(ySeries.points);
      var points = [];
      (Array.isArray(xSeries.points) ? xSeries.points : []).forEach(function (xPoint) {
        if (!xPoint || typeof xPoint.start !== "string" || !isNum(xPoint.value)) return;
        var yPoint = yMap[xPoint.start];
        if (!yPoint || !isNum(yPoint.value)) return;
        var xPartial = pointPartial(xPoint, xResult.metric);
        var yPartial = pointPartial(yPoint, yResult.metric);
        points.push({
          start: xPoint.start,
          x: xPoint.value,
          y: yPoint.value,
          xPartial: xPartial,
          yPartial: yPartial,
          partial: xPartial || yPartial,
        });
      });
      if (!points.length) return;
      var label =
        xSeries.label !== null && xSeries.label !== undefined && xSeries.label !== ""
          ? String(xSeries.label)
          : ySeries.label !== null && ySeries.label !== undefined && ySeries.label !== ""
          ? String(ySeries.label)
          : key;
      var entry = state.palette && state.palette[label];
      if (!entry) {
        var fixedDiscipline = disciplineColorIndex(label, label);
        entry =
          fixedDiscipline !== null
            ? paletteEntry(fixedDiscipline, 0)
            : paletteEntry(pairs.length % SERIES_COLOR_COUNT, Math.floor(pairs.length / SERIES_COLOR_COUNT));
      }
      pairs.push({
        label: label,
        points: points,
        colorClass: entry.colorClass,
        dashClass: entry.dashClass || "",
      });
    });

    if (!pairs.length) {
      var emptyMsg = "No paired values in this range.";
      fig.appendChild(make("div", "chart-empty", emptyMsg));
      return { legend: null, notes: notes, dataWrap: null, summary: title + ". " + emptyMsg };
    }

    var allPoints = [];
    pairs.forEach(function (pair) {
      pair.points.forEach(function (point) {
        allPoints.push(point);
      });
    });
    var xValues = allPoints.map(function (point) {
      return point.x;
    });
    var yValues = allPoints.map(function (point) {
      return point.y;
    });
    var xDomain = niceDomain(
      Math.min.apply(null, xValues),
      Math.max.apply(null, xValues),
      false,
      xResult.unit
    );
    var yDomain = niceDomain(
      Math.min.apply(null, yValues),
      Math.max.apply(null, yValues),
      false,
      yResult.unit
    );

    var host = make("div", "chart-plots");
    fig.appendChild(host);
    var subplot = make("div", "chart-subplot");
    var wrapper = make("div", "chart-plot");
    subplot.appendChild(wrapper);
    host.appendChild(subplot);
    var W = measureWidth(host, fig, 320);
    var plot = createPlot(W, {
      bottom: 30,
      label:
        title +
        " — " +
        metricLabel(xResult.metric) +
        " vs " +
        metricLabel(yResult.metric),
    });
    var axes = svg("g", { class: "chart-axes" });
    var marks = svg("g", { class: "chart-marks" });
    plot.svg.appendChild(axes);
    plot.svg.appendChild(marks);

    drawValueAxis(axes, plot, metricAxis([], yResult.unit, yDomain), false);
    var xTickMax = Math.max(Math.abs(xDomain.min), Math.abs(xDomain.max));
    xDomain.ticks.forEach(function (tick) {
      var x = round2(xScale(plot, xDomain, tick));
      axes.appendChild(
        svg("line", {
          x1: x,
          y1: plot.top,
          x2: x,
          y2: plot.top + plot.h,
          class: "chart-grid-line",
        })
      );
      var label = svg("text", {
        x: x,
        y: plot.top + plot.h + 18,
        "text-anchor": xAnchor(x, plot, 28),
        class: "chart-axis-text",
      });
      label.textContent = fmtAxisTick(tick, xResult.unit, xTickMax);
      axes.appendChild(label);
    });

    pairs.forEach(function (pair) {
      var group = svg("g", { class: "chart-series " + pair.colorClass + (pair.dashClass || "") });
      pair.points.forEach(function (point) {
        var cx = round2(xScale(plot, xDomain, point.x));
        var cy = round2(yPos(plot, yDomain, point.y));
        var circle = svg("circle", {
          cx: cx,
          cy: cy,
          r: 3.5,
          class: "chart-dot",
        });
        var tip = svg("title", {});
        tip.textContent =
          formatBucket(point.start, bucket) +
          ": " +
          pair.label +
          " — x " +
          (point.xPartial ? "≥ " : "") +
          fmtDisplay(point.x, xResult.unit) +
          ", y " +
          (point.yPartial ? "≥ " : "") +
          fmtDisplay(point.y, yResult.unit);
        circle.appendChild(tip);
        group.appendChild(circle);
        if (point.partial) {
          appendPartialCircle(group, { cx: cx, cy: cy, r: 3.5 }, partialPattern(plot));
        }
      });
      marks.appendChild(group);
    });

    wrapper.appendChild(plot.svg);

    var dateSet = {};
    pairs.forEach(function (pair) {
      pair.points.forEach(function (point) {
        dateSet[point.start] = true;
      });
    });
    var dates = Object.keys(dateSet).sort();
    var pairMaps = pairs.map(function (pair) {
      var map = {};
      pair.points.forEach(function (point) {
        map[point.start] = point;
      });
      return map;
    });
    var columns = [];
    pairs.forEach(function (pair) {
      columns.push("X · " + pair.label);
      columns.push("Y · " + pair.label);
    });
    var rows = dates.map(function (date) {
      var cells = [];
      pairs.forEach(function (pair, pi) {
        var point = pairMaps[pi][date];
        cells.push(point ? (point.xPartial ? "≥ " : "") + fmtValue(point.x, xResult.unit) : "—");
        cells.push(point ? (point.yPartial ? "≥ " : "") + fmtValue(point.y, yResult.unit) : "—");
      });
      return { label: formatTick(date, bucket), cells: cells };
    });
    var dataWrap = makeDataWrap(columns, rows, bucket);
    var summary =
      title + ". Scatter chart with " + pairs.length + " series and " + allPoints.length + " points." +
      (ctx.subtitle ? " " + ctx.subtitle + "." : "");
    var omitSingleAthlete =
      pairs.length === 1 && droppedAthleteForTitle(pairs, title) !== "";
    return {
      legend: omitSingleAthlete
        ? []
        : pairs.map(function (pair) {
            return {
              label: pair.label,
              colorClass: pair.colorClass,
              dashClass: pair.dashClass || "",
              planned: false,
            };
          }),
      notes: notes,
      dataWrap: dataWrap,
      summary: summary,
    };
  }

  function renderStat(fig, state, ctx) {
    var title = ctx.title;
    var series = ctx.series;
    var bucket = ctx.bucket;
    var notes = ctx.notes;
    if (!series.length) {
      fig.appendChild(make("div", "chart-empty", "No data to display."));
      return { legend: null, notes: notes, dataWrap: null, summary: title + ". No data." };
    }
    var grid = make("div", "chart-stat-grid");
    var parts = [];
    series.forEach(function (item) {
      var latest = null;
      item.points.forEach(function (point) {
        if (!point || typeof point.start !== "string" || !isNum(point.value)) return;
        if (!latest || point.start > latest.start) latest = point;
      });
      var tile = make("div", "chart-stat");
      tile.appendChild(make("div", "chart-stat-label", item.label));
      var partial = partialPrefix(latest, item.metric);
      var statValue = make(
        "div",
        "chart-stat-value" + (partial ? " chart-stat-partial" : ""),
        latest ? partial + fmtValue(latest.value, item.unit) : "—"
      );
      if (partial) {
        statValue.setAttribute("title", "Partial: some sessions have no recorded value");
      }
      tile.appendChild(statValue);
      grid.appendChild(tile);
      parts.push(
        item.label + " " + (latest ? partial + fmtDisplay(latest.value, item.unit) : "no data")
      );
    });
    fig.appendChild(grid);
    var dates = collectDates(series);
    var dataWrap = dates.length ? categoricalTableWrap(series, dates, bucket) : null;
    var summary =
      title + ". Stat. " + parts.join(", ") + "." +
      (ctx.subtitle ? " " + ctx.subtitle + "." : "");
    return { legend: null, notes: notes, dataWrap: dataWrap, summary: summary };
  }

  function renderTable(fig, state, ctx) {
    var title = ctx.title;
    var series = ctx.series;
    var dates = ctx.dates;
    var bucket = ctx.bucket;
    var notes = ctx.notes;
    if (!series.length || !dates.length) {
      fig.appendChild(make("div", "chart-empty", "No data to display."));
      return { legend: null, notes: notes, dataWrap: null, summary: title + ". No data." };
    }
    var groups = groupByMetric(series);
    if (groups.length > 1) {
      groups.forEach(function (group) {
        fig.appendChild(make("div", "chart-unit-label", panelTitleFor(group)));
        var groupDates = collectDates(group.series);
        fig.appendChild(categoricalTableWrap(group.series, groupDates, bucket));
      });
    } else {
      fig.appendChild(categoricalTableWrap(series, dates, bucket));
    }
    var summary =
      title + ". Data table with " + series.length + " series and " +
      dates.length + " " + bucketPlural(bucket) + "." +
      (ctx.subtitle ? " " + ctx.subtitle + "." : "");
    return { legend: null, notes: notes, dataWrap: null, summary: summary };
  }

  function isDataVisual(resolved) {
    return Boolean(
      resolved && typeof resolved === "object" && resolved.table && typeof resolved.table === "object"
    );
  }

  function columnNameUnit(name) {
    var raw = String(name === null || name === undefined ? "" : name).trim().toLowerCase();
    if (!raw) return "";
    var match = /_([a-z0-9]+)$/.exec(raw);
    if (!match) return "";
    return Object.prototype.hasOwnProperty.call(COLUMN_NAME_UNITS, match[1])
      ? COLUMN_NAME_UNITS[match[1]]
      : "";
  }

  function humaniseColumnName(name) {
    var raw = String(name === null || name === undefined ? "" : name).trim();
    if (!raw) return "";
    var lower = raw.toLowerCase();
    if (Object.prototype.hasOwnProperty.call(COLUMN_LABEL_OVERRIDES, lower)) {
      return COLUMN_LABEL_OVERRIDES[lower];
    }
    // Labels that already carry capitals (dFRC, FTP, Max HR) are intentional.
    if (/[A-Z]/.test(raw)) return raw;
    var base = raw;
    if (columnNameUnit(raw)) {
      var cut = raw.lastIndexOf("_");
      if (cut > 0) base = raw.slice(0, cut);
    }
    var text = base.replace(/[_-]+/g, " ").replace(/\s+/g, " ").trim();
    if (!text) return raw;
    return text.charAt(0).toUpperCase() + text.slice(1);
  }

  function labelHasUnit(label, unit) {
    var u = String(unit === null || unit === undefined ? "" : unit).trim();
    if (!u) return true;
    var lower = label.toLowerCase();
    var lowerUnit = u.toLowerCase();
    if (lower.indexOf("(" + lowerUnit + ")") !== -1) return true;
    if (lowerUnit === "%" || lowerUnit === "percent") return lower.indexOf("%") !== -1;
    var escaped = lowerUnit.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp("(^|[^a-z0-9])" + escaped + "$").test(lower);
  }

  function columnBaseLabel(column) {
    if (!column || typeof column !== "object") return "";
    var name = column.name !== null && column.name !== undefined ? String(column.name) : "";
    var rawLabel =
      column.label !== null && column.label !== undefined ? String(column.label).trim() : "";
    return rawLabel && rawLabel !== name ? rawLabel : humaniseColumnName(name || rawLabel);
  }

  function columnLabel(column) {
    var text = columnBaseLabel(column);
    if (!text) return "";
    var unit = columnUnit(column);
    if (unit && !labelHasUnit(text, unit)) text += " (" + unit + ")";
    return text;
  }

  function columnKind(column) {
    var kind = column && column.kind;
    if (kind === "number" || kind === "text" || kind === "date") return kind;
    return "text";
  }

  function columnUnit(column) {
    if (!column) return "";
    if (column.unit !== null && column.unit !== undefined) {
      var unit = String(column.unit).trim();
      if (unit) return unit;
    }
    return columnNameUnit(column.name);
  }

  function findColumnIndex(columns, name) {
    if (typeof name !== "string" || !name) return -1;
    for (var i = 0; i < columns.length; i++) {
      if (columns[i] && String(columns[i].name) === name) return i;
    }
    return -1;
  }

  function cellNumber(cell, kind) {
    if (isNum(cell)) return cell;
    if (typeof cell === "string" && cell.trim() !== "" && (kind === "number" || kind === undefined)) {
      var parsed = Number(cell);
      if (isFinite(parsed)) return parsed;
    }
    return null;
  }

  function categoryText(cell) {
    if (cell === null || cell === undefined || cell === "") return "(none)";
    if (typeof cell === "number") return trimNumber(cell, 4);
    return String(cell);
  }

  function unitKind(unit) {
    var lower = String(unit === null || unit === undefined ? "" : unit).trim().toLowerCase();
    if (lower === "s" || lower === "sec" || lower === "secs" || lower === "second" || lower === "seconds") {
      return "duration";
    }
    if (lower === "%" || lower === "percent") return "percent";
    return "number";
  }

  function trimNumber(value, decimals) {
    if (!isNum(value)) return "—";
    var d = decimals === undefined ? 2 : decimals;
    var factor = Math.pow(10, d);
    var rounded = Math.round(value * factor) / factor;
    if (rounded === 0) rounded = 0;
    var text = rounded.toFixed(d);
    if (text.indexOf(".") >= 0) text = text.replace(/0+$/, "").replace(/\.$/, "");
    return text;
  }

  function formatDuration(seconds) {
    if (!isNum(seconds)) return "—";
    var negative = seconds < 0;
    var total = Math.round(Math.abs(seconds));
    var h = Math.floor(total / 3600);
    var m = Math.floor((total % 3600) / 60);
    var s = total % 60;
    var text;
    if (h > 0) {
      text = h + ":" + (m < 10 ? "0" + m : m) + ":" + (s < 10 ? "0" + s : s);
    } else {
      text = m + ":" + (s < 10 ? "0" + s : s);
    }
    return negative ? "-" + text : text;
  }

  function fmtDatum(value, unit) {
    if (!isNum(value)) return "—";
    var u = String(unit === null || unit === undefined ? "" : unit).trim();
    if (unitKind(u) === "duration") return formatDuration(value);
    var text = trimNumber(value, 2);
    if (!u) return text;
    if (u === "%" || u.toLowerCase() === "percent") return text + "%";
    return text + " " + u;
  }

  function formatDateCellText(value) {
    var parts = parseIso(value);
    if (!parts) return value === null || value === undefined ? "—" : String(value);
    return MONTHS[parts.m - 1] + " " + parts.d + ", " + parts.y;
  }

  function formatDateCategory(value, includeYear) {
    var parts = parseIso(value);
    if (!parts) return String(value === null || value === undefined ? "" : value);
    return MONTHS[parts.m - 1] + " " + parts.d + (includeYear ? ", " + parts.y : "");
  }

  function dataSeriesLabel(seriesValue, hasSeriesColumn, yColumn, yCount) {
    var yLabel = columnLabel(yColumn) || (yColumn && yColumn.name ? String(yColumn.name) : "");
    if (yCount === 1) {
      if (hasSeriesColumn) return seriesValue === null ? "(none)" : String(seriesValue);
      return yLabel;
    }
    if (hasSeriesColumn) {
      return (seriesValue === null ? "(none)" : String(seriesValue)) + " · " + yLabel;
    }
    return yLabel;
  }

  function fitParamLabel(name) {
    var key = String(name === null || name === undefined ? "" : name).trim();
    var lower = key.toLowerCase();
    if (lower === "cp") return "CP";
    if (lower === "w_prime" || lower === "wprime" || lower === "w'") return "W′";
    if (lower === "intercept") return "Intercept";
    if (lower === "slope") return "Slope";
    var text = key.replace(/_/g, " ");
    return text.charAt(0).toUpperCase() + text.slice(1);
  }

  function fittedSubtitle(fitted) {
    if (!fitted || typeof fitted !== "object") return "";
    var parts = [];
    var params = Array.isArray(fitted.params) ? fitted.params : [];
    params.forEach(function (param) {
      if (!param || !isNum(param.value)) return;
      var unit = param.unit ? " " + String(param.unit) : "";
      parts.push(fitParamLabel(param.name) + " " + trimNumber(param.value, 1) + unit);
    });
    if (isNum(fitted.r_squared)) parts.push("R² " + trimNumber(fitted.r_squared, 3));
    return parts.join(" · ");
  }

  function logTicksBetween(minLog, maxLog) {
    var ticks = [];
    var startExp = Math.floor(minLog) - 1;
    var endExp = Math.ceil(maxLog) + 1;
    var mults = [1, 2, 5];
    for (var e = startExp; e <= endExp; e++) {
      for (var i = 0; i < mults.length; i++) {
        var value = mults[i] * Math.pow(10, e);
        var logValue = Math.log10(value);
        if (logValue >= minLog - 1e-9 && logValue <= maxLog + 1e-9) ticks.push(value);
      }
    }
    return ticks;
  }

  function prepareLogScale(minValue, maxValue) {
    if (!(minValue > 0)) minValue = 1e-9;
    if (!(maxValue > 0)) maxValue = minValue;
    if (maxValue < minValue) {
      var tmp = minValue;
      minValue = maxValue;
      maxValue = tmp;
    }
    var lo = Math.log10(minValue);
    var hi = Math.log10(maxValue);
    if (!(hi > lo)) {
      lo -= 0.5;
      hi += 0.5;
    }
    var pad = (hi - lo) * 0.04;
    lo -= pad;
    hi += pad;
    var ticks = logTicksBetween(lo, hi);
    if (ticks.length < 2) {
      var lower = null;
      var upper = null;
      var mults = [1, 2, 5];
      for (var e = Math.floor(lo) - 2; e <= Math.ceil(hi) + 2; e++) {
        for (var i = 0; i < mults.length; i++) {
          var lv = e + Math.log10(mults[i]);
          if (lv <= lo + 1e-9 && (lower === null || lv > lower)) lower = lv;
          if (lv >= hi - 1e-9 && (upper === null || lv < upper)) upper = lv;
        }
      }
      if (lower !== null && upper !== null && upper > lower) {
        lo = lower;
        hi = upper;
      } else if (lower !== null) {
        lo = lower;
        hi = lower + 1;
      }
      ticks = logTicksBetween(lo, hi);
    }
    if (!ticks.length) ticks = [minValue, maxValue];
    return {
      log: true,
      min: Math.pow(10, lo),
      max: Math.pow(10, hi),
      minLog: lo,
      maxLog: hi,
      ticks: ticks,
    };
  }

  function dataLabelsInResolved(resolved) {
    if (!isDataVisual(resolved)) return [];
    var model = buildDataModel(resolved);
    var out = [];
    var seen = {};
    model.series.forEach(function (item) {
      if (!item.label || seen[item.label]) return;
      seen[item.label] = true;
      var disciplineValue =
        item.seriesValue !== null && item.seriesValue !== undefined
          ? String(item.seriesValue)
          : item.label;
      out.push({
        key: item.label,
        label: item.label,
        discipline: isDisciplineLabel(disciplineValue, disciplineValue),
        disciplineKey: disciplineValue,
      });
    });
    return out;
  }

  function stampToIso(stamp) {
    var date = new Date(stamp);
    function pad(value) {
      return value < 10 ? "0" + value : String(value);
    }
    return (
      date.getUTCFullYear() + "-" + pad(date.getUTCMonth() + 1) + "-" + pad(date.getUTCDate())
    );
  }

  function dateTicksForSpan(minStamp, maxStamp) {
    if (!isNum(minStamp) || !isNum(maxStamp)) return [];
    if (maxStamp <= minStamp) return [minStamp];
    var day = 86400000;
    var spanDays = (maxStamp - minStamp) / day;
    var ticks = [];
    var i;
    if (spanDays <= 14) {
      for (i = minStamp; i <= maxStamp; i += day) ticks.push(i);
    } else if (spanDays <= 90) {
      var start = new Date(minStamp);
      var weekday = (start.getUTCDay() + 6) % 7;
      var firstMonday = minStamp + (weekday === 0 ? 0 : 7 - weekday) * day;
      for (i = firstMonday; i <= maxStamp; i += 7 * day) ticks.push(i);
    } else if (spanDays <= 800) {
      var minDate = new Date(minStamp);
      var first = Date.UTC(minDate.getUTCFullYear(), minDate.getUTCMonth(), 1);
      if (first < minStamp) {
        first = Date.UTC(minDate.getUTCFullYear(), minDate.getUTCMonth() + 1, 1);
      }
      var monthStep = spanDays > 500 ? 2 : 1;
      var monthIndex = 0;
      for (var t = first; t <= maxStamp; ) {
        var date = new Date(t);
        if (monthIndex % monthStep === 0) ticks.push(t);
        monthIndex += 1;
        t = Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + 1, 1);
      }
    } else {
      var startYear = new Date(minStamp).getUTCFullYear();
      var endYear = new Date(maxStamp).getUTCFullYear();
      var yearStep = Math.max(1, Math.ceil((endYear - startYear + 1) / 8));
      for (var year = startYear; year <= endYear; year += yearStep) {
        var jan = Date.UTC(year, 0, 1);
        if (jan >= minStamp && jan <= maxStamp) ticks.push(jan);
      }
    }
    if (!ticks.length || ticks[ticks.length - 1] !== maxStamp) ticks.push(maxStamp);
    ticks.sort(function (a, b) {
      return a - b;
    });
    var out = [];
    ticks.forEach(function (value) {
      if (out.indexOf(value) === -1) out.push(value);
    });
    return out;
  }

  // A duration x axis ends at the data maximum instead of rounding up past it.
  function durationXDomain(minValue, maxValue) {
    var step = niceStepForUnit(maxValue - minValue, 5, "seconds");
    var min = Math.max(0, Math.floor(minValue / step) * step);
    var max = maxValue;
    if (!(max > min)) {
      return { log: false, min: min, max: min + step, ticks: [min, min + step] };
    }
    var ticks = [];
    for (var value = min; value <= max + 1e-9; value += step) ticks.push(value);
    while (ticks.length > 1) {
      var last = ticks[ticks.length - 1];
      var gap = max - last;
      if (gap <= 1e-6) break;
      if (gap < step * 0.3) ticks.pop();
      else break;
    }
    return { log: false, min: min, max: max, ticks: ticks };
  }

  function buildDataModel(resolved) {
    var table = resolved.table || {};
    var encoding =
      resolved.encoding && typeof resolved.encoding === "object" ? resolved.encoding : {};
    var columns = Array.isArray(table.columns) ? table.columns : [];
    var rows = Array.isArray(table.rows) ? table.rows : [];
    var xIndex = findColumnIndex(columns, typeof encoding.x === "string" ? encoding.x : "");
    if (xIndex < 0 && columns.length) xIndex = 0;
    var xCol = xIndex >= 0 ? columns[xIndex] || {} : {};
    var xKind = columnKind(xCol);
    var xLog = encoding.x_scale === "log";
    var yNames = Array.isArray(encoding.y) ? encoding.y : [];
    var yCols = [];
    var usedY = {};
    yNames.forEach(function (name) {
      var index = findColumnIndex(columns, name);
      if (index >= 0 && !usedY[index]) {
        usedY[index] = true;
        yCols.push({ column: columns[index] || {}, index: index, order: yCols.length });
      }
    });
    if (!yCols.length) {
      columns.forEach(function (column, index) {
        if (index === xIndex || usedY[index]) return;
        if (columnKind(column) === "number") {
          usedY[index] = true;
          yCols.push({ column: column || {}, index: index, order: yCols.length });
        }
      });
    }
    var seriesIndex =
      typeof encoding.series === "string" ? findColumnIndex(columns, encoding.series) : -1;
    if (seriesIndex === xIndex) seriesIndex = -1;
    var yLog = encoding.y_scale === "log";
    var reverseY = Boolean(encoding.reverse_y);
    var refs = Array.isArray(encoding.reference_lines)
      ? encoding.reference_lines.filter(function (ref) {
          return ref && typeof ref === "object" && isNum(ref.value);
        })
      : [];

    var records = [];
    var categorySeen = {};
    var categories = [];
    var numericSeen = {};
    var numericXs = [];
    var xNonPositive = 0;
    rows.forEach(function (row, rowIndex) {
      if (!Array.isArray(row)) row = [];
      var xRaw = row[xIndex];
      var xNum = null;
      var xCat = null;
      if (xKind === "number") {
        xNum = cellNumber(xRaw, "number");
        if (xNum === null) return;
        if (xLog && xNum <= 0) {
          xNonPositive++;
          return;
        }
        var key = String(xNum);
        if (!numericSeen[key]) {
          numericSeen[key] = true;
          numericXs.push(xNum);
        }
      } else {
        xCat = categoryText(xRaw);
        if (!Object.prototype.hasOwnProperty.call(categorySeen, xCat)) {
          categorySeen[xCat] = true;
          categories.push(xCat);
        }
      }
      records.push({
        row: row,
        rowIndex: rowIndex,
        xNum: xNum,
        xCat: xCat,
        seriesValue: seriesIndex >= 0 ? categoryText(row[seriesIndex]) : null,
      });
    });

    var categoriesAreDates = false;
    if (xKind !== "number" && categories.length) {
      var allIso = categories.every(function (cat) {
        return Boolean(parseIso(cat));
      });
      categoriesAreDates = xKind === "date" || allIso;
      if (categoriesAreDates) categories.sort();
    }
    numericXs.sort(function (a, b) {
      return a - b;
    });

    var slots = [];
    var slotIndexByKey = {};
    if (xKind === "number") {
      numericXs.forEach(function (value, index) {
        var mapKey = String(value);
        slotIndexByKey[mapKey] = index;
        slots.push({ num: value, key: mapKey });
      });
    } else {
      categories.forEach(function (cat, index) {
        slotIndexByKey[cat] = index;
        slots.push({ cat: cat, key: cat });
      });
    }
    records.forEach(function (record) {
      record.slotIndex =
        xKind === "number" ? slotIndexByKey[String(record.xNum)] : slotIndexByKey[record.xCat];
    });

    var seriesValues = [];
    if (seriesIndex >= 0) {
      var svSeen = {};
      records.forEach(function (record) {
        var sv = record.seriesValue;
        if (!Object.prototype.hasOwnProperty.call(svSeen, sv)) {
          svSeen[sv] = true;
          seriesValues.push(sv);
        }
      });
    } else if (rows.length) {
      seriesValues.push(null);
    }

    var series = [];
    var seriesByKey = {};
    var yCount = yCols.length;
    function addSeries(sv, yc) {
      var yName =
        yc.column.name !== null && yc.column.name !== undefined
          ? String(yc.column.name)
          : "y" + yc.index;
      var key = String(yc.index) + "|" + (sv === null ? "" : sv);
      var entry = {
        key: key,
        label: dataSeriesLabel(sv, seriesIndex >= 0, yc.column, yCount),
        yName: yName,
        yLabel: columnLabel(yc.column),
        yIndex: yc.index,
        yOrder: yc.order,
        unit: columnUnit(yc.column),
        seriesValue: sv,
        disciplineKey: sv,
        lineOverlay: false,
        points: [],
        valuesBySlot: {},
        nullSlots: {},
        hasData: false,
      };
      series.push(entry);
      seriesByKey[key] = entry;
    }
    if (seriesIndex >= 0) {
      seriesValues.forEach(function (sv) {
        yCols.forEach(function (yc) {
          addSeries(sv, yc);
        });
      });
    } else {
      yCols.forEach(function (yc) {
        addSeries(null, yc);
      });
    }

    var yNonPositive = 0;
    records.forEach(function (record) {
      var svKey = seriesIndex >= 0 ? record.seriesValue : "";
      yCols.forEach(function (yc) {
        var entry = seriesByKey[String(yc.index) + "|" + (seriesIndex >= 0 ? svKey : "")];
        if (!entry) return;
        var value = cellNumber(record.row[yc.index], columnKind(yc.column));
        if (value !== null && yLog && value <= 0) {
          value = null;
          yNonPositive++;
        }
        if (value === null) {
          entry.nullSlots[record.slotIndex] = true;
        } else {
          entry.valuesBySlot[record.slotIndex] = value;
          entry.hasData = true;
        }
        entry.points.push({ slotIndex: record.slotIndex, xNum: record.xNum, y: value });
      });
    });

    var xUnit = columnUnit(xCol);
    var includeYear = false;
    if (categoriesAreDates) {
      var years = {};
      categories.forEach(function (cat) {
        var parts = parseIso(cat);
        if (parts) years[parts.y] = true;
      });
      includeYear = Object.keys(years).length > 1;
    }
    function xSlotLabel(slot) {
      if (xKind === "number") return fmtDatum(slot.num, xUnit);
      if (categoriesAreDates) return formatDateCategory(slot.cat, includeYear);
      return String(slot.cat);
    }

    var xScale = null;
    if (xKind === "number" && slots.length) {
      var xMin = slots[0].num;
      var xMax = slots[slots.length - 1].num;
      if (xLog) {
        xScale = prepareLogScale(xMin, xMax);
      } else if (unitKind(xUnit) === "duration") {
        xScale = durationXDomain(xMin, xMax);
      } else {
        var xDomain = niceDomain(xMin, xMax, false, xUnit);
        xScale = { log: false, min: xDomain.min, max: xDomain.max, ticks: xDomain.ticks };
      }
    }
    var slotDays = null;
    var timeScale = null;
    if (categoriesAreDates && slots.length) {
      var days = slots.map(function (slot) {
        var parts = parseIso(slot.cat);
        return parts ? dayStamp(parts) : null;
      });
      var allDays = days.every(function (value) {
        return isNum(value);
      });
      if (allDays) {
        slotDays = days;
        var minStamp = days[0];
        var maxStamp = days[days.length - 1];
        if (maxStamp < minStamp) {
          var swap = minStamp;
          minStamp = maxStamp;
          maxStamp = swap;
        }
        timeScale = {
          min: minStamp,
          max: maxStamp,
          ticks: dateTicksForSpan(minStamp, maxStamp),
        };
      }
    }
    var xLayout = {
      category: xKind !== "number",
      kind: xKind,
      count: slots.length,
      slots: slots,
      scale: xScale,
      unit: xUnit,
      dates: categoriesAreDates,
      includeYear: includeYear,
      slotDays: slotDays,
      time: timeScale,
      timeAxis: false,
      label: xSlotLabel,
    };

    var notes = [];
    if (Array.isArray(table.notes)) {
      table.notes.forEach(function (note) {
        if (typeof note === "string" && note.trim()) notes.push(note);
      });
    }
    if (table.coverage && Array.isArray(table.coverage.missing)) {
      table.coverage.missing.forEach(function (missing) {
        if (typeof missing === "string" && missing.trim()) notes.push("Missing: " + missing);
      });
    }
    if (xLog && xNonPositive > 0) notes.push("Rows with x ≤ 0 are not shown on a log x axis.");
    if (yLog && yNonPositive > 0) notes.push("Values ≤ 0 are not shown on a log y axis.");

    return {
      table: table,
      encoding: encoding,
      columns: columns,
      rows: rows,
      xIndex: xIndex,
      xCol: xCol,
      xKind: xKind,
      xName:
        xCol && xCol.name !== null && xCol.name !== undefined
          ? String(xCol.name)
          : typeof encoding.x === "string"
          ? encoding.x
          : "",
      xLog: xLog,
      yCols: yCols,
      seriesIndex: seriesIndex,
      series: series,
      slots: slots,
      xLayout: xLayout,
      yLog: yLog,
      reverseY: reverseY,
      refs: refs,
      notes: notes,
      records: records,
      fitted: table.fitted || null,
      title: "",
    };
  }

  function applyDataPalette(seriesList, palette) {
    seriesList.forEach(function (item, index) {
      var entry = palette && palette[item.label];
      if (!entry || !entry.colorClass) {
        var fixed = disciplineColorIndex(item.label, item.disciplineKey || item.seriesValue);
        entry =
          fixed !== null
            ? paletteEntry(fixed, 0)
            : paletteEntry(index % SERIES_COLOR_COUNT, Math.floor(index / SERIES_COLOR_COUNT));
      }
      item.colorClass = entry.colorClass;
      item.dashClass = entry.dashClass || "";
      if (item.lineOverlay && !item.dashClass) item.dashClass = " chart-dash-1";
    });
  }

  function yDataPos(plot, scale, value, reverse) {
    var t;
    if (scale.log) {
      if (!(value > 0)) return reverse ? plot.top : plot.top + plot.h;
      var spanLog = scale.maxLog - scale.minLog;
      t = spanLog > 0 ? (Math.log10(value) - scale.minLog) / spanLog : 0.5;
    } else {
      var span = scale.max - scale.min || 1;
      t = (value - scale.min) / span;
    }
    if (reverse) return plot.top + t * plot.h;
    return plot.top + plot.h - t * plot.h;
  }

  function xValuePos(plot, xLayout, value) {
    var scale = xLayout.scale;
    if (!scale) return plot.left;
    var t;
    if (scale.log) {
      if (!(value > 0)) return plot.left;
      var spanLog = scale.maxLog - scale.minLog;
      t = spanLog > 0 ? (Math.log10(value) - scale.minLog) / spanLog : 0.5;
    } else {
      var span = scale.max - scale.min || 1;
      t = (value - scale.min) / span;
    }
    return plot.left + t * plot.w;
  }

  function timeXPos(plot, time, stamp) {
    var span = time.max - time.min;
    var t = span > 0 ? (stamp - time.min) / span : 0.5;
    return plot.left + t * plot.w;
  }

  function slotXPos(plot, xLayout, index) {
    if (xLayout.timeAxis && xLayout.time && xLayout.slotDays) {
      return timeXPos(plot, xLayout.time, xLayout.slotDays[index]);
    }
    if (xLayout.category) {
      var band = plot.w / Math.max(1, xLayout.count);
      return plot.left + (index + 0.5) * band;
    }
    return xValuePos(plot, xLayout, xLayout.slots[index].num);
  }

  function dataBaselineY(plot, scale, reverse) {
    if (!scale.log && scale.min <= 0 && scale.max >= 0) {
      return yDataPos(plot, scale, 0, reverse);
    }
    return reverse ? plot.top : plot.top + plot.h;
  }

  function thinTicks(ticks, maxTicks) {
    if (!Array.isArray(ticks)) return [];
    if (ticks.length <= maxTicks) return ticks;
    return categoryTickIndices(ticks.length, maxTicks).map(function (index) {
      return ticks[index];
    });
  }

  function dataAxis(group, view, model) {
    var scale = buildYScale(group, view, model);
    if (!scale) return null;
    var labels = [];
    group.series.forEach(function (item) {
      if (item.yLabel && labels.indexOf(item.yLabel) === -1) labels.push(item.yLabel);
    });
    var name = labels.length === 1 ? labels[0] : group.unit || "Value";
    return {
      series: group.series,
      unit: group.unit,
      scale: scale,
      showTitle: true,
      title: labels.length === 1 ? labels[0] : axisTitleFor(group.unit),
      panelLabel: name,
      ticks: scale.ticks.map(function (tick) {
        return { value: tick, label: fmtDatum(tick, group.unit) };
      }),
      y: function (plot, value) {
        return yDataPos(plot, scale, value, model.reverseY);
      },
      baseline: function (plot) {
        return dataBaselineY(plot, scale, model.reverseY);
      },
    };
  }

  function drawDataXAxis(group, plot, xLayout, showLabels) {
    if (xLayout.timeAxis && xLayout.time) {
      var time = xLayout.time;
      var maxTimeTicks = Math.max(2, Math.floor(plot.w / 60));
      var timeTicks = thinTicks(time.ticks || [], maxTimeTicks).slice();
      while (timeTicks.length > 2) {
        var lastTimeX = timeXPos(plot, time, timeTicks[timeTicks.length - 1]);
        var prevTimeX = timeXPos(plot, time, timeTicks[timeTicks.length - 2]);
        if (Math.abs(lastTimeX - prevTimeX) < 46) timeTicks.splice(timeTicks.length - 2, 1);
        else break;
      }
      timeTicks.forEach(function (stamp) {
        var x = round2(timeXPos(plot, time, stamp));
        group.appendChild(
          svg("line", {
            x1: x,
            y1: plot.top,
            x2: x,
            y2: plot.top + plot.h,
            class: "chart-grid-line",
          })
        );
        if (!showLabels) return;
        var label = svg("text", {
          x: x,
          y: plot.top + plot.h + 18,
          "text-anchor": xAnchor(x, plot, 32),
          class: "chart-axis-text",
        });
        label.textContent = formatDateCategory(stampToIso(stamp), xLayout.includeYear);
        group.appendChild(label);
      });
      return;
    }
    if (xLayout.category) {
      if (!showLabels) return;
      var count = xLayout.count;
      if (!count) return;
      var maxLabels = Math.max(2, Math.floor(plot.w / 60));
      var indices = categoryTickIndices(count, maxLabels);
      var band = plot.w / count;
      indices.forEach(function (index) {
        var x = round2(plot.left + (index + 0.5) * band);
        var label = svg("text", {
          x: x,
          y: plot.top + plot.h + 18,
          "text-anchor": "middle",
          class: "chart-axis-text",
        });
        label.textContent = xLayout.label(xLayout.slots[index]);
        group.appendChild(label);
      });
      return;
    }
    var scale = xLayout.scale;
    if (!scale) return;
    var maxTicks = Math.max(2, Math.floor(plot.w / 60));
    var ticks = thinTicks(scale.ticks || [], maxTicks);
    ticks.forEach(function (tick) {
      if (scale.log && !(tick > 0)) return;
      var x = round2(xValuePos(plot, xLayout, tick));
      if (x < plot.left - 0.5 || x > plot.left + plot.w + 0.5) return;
      group.appendChild(
        svg("line", {
          x1: x,
          y1: plot.top,
          x2: x,
          y2: plot.top + plot.h,
          class: "chart-grid-line",
        })
      );
      if (!showLabels) return;
      var label = svg("text", {
        x: x,
        y: plot.top + plot.h + 18,
        "text-anchor": xAnchor(x, plot, 32),
        class: "chart-axis-text",
      });
      label.textContent = fmtDatum(tick, xLayout.unit);
      group.appendChild(label);
    });
  }

  function drawDataReferenceLines(overlay, plot, xLayout, scale, reverse, refs) {
    (refs || []).forEach(function (ref) {
      if (!ref || !isNum(ref.value)) return;
      var axis = ref.axis === "x" ? "x" : "y";
      var labelText = ref.label !== null && ref.label !== undefined ? String(ref.label) : "";
      if (axis === "x") {
        if (xLayout.category) return;
        var xScale = xLayout.scale;
        if (!xScale) return;
        if (xScale.log && !(ref.value > 0)) return;
        if (ref.value < xScale.min || ref.value > xScale.max) return;
        var x = round2(xValuePos(plot, xLayout, ref.value));
        overlay.appendChild(
          svg("line", {
            x1: x,
            y1: plot.top,
            x2: x,
            y2: plot.top + plot.h,
            class: "chart-ref-line",
          })
        );
        if (labelText) {
          var topLabel = svg("text", {
            x: x,
            y: plot.top + 12,
            "text-anchor": xAnchor(x, plot, 40),
            class: "chart-ref-label",
          });
          topLabel.textContent = labelText;
          overlay.appendChild(topLabel);
        }
        return;
      }
      if (scale.log && !(ref.value > 0)) return;
      if (ref.value < scale.min || ref.value > scale.max) return;
      var y = round2(yDataPos(plot, scale, ref.value, reverse));
      overlay.appendChild(
        svg("line", {
          x1: plot.left,
          y1: y,
          x2: plot.left + plot.w,
          y2: y,
          class: "chart-ref-line",
        })
      );
      if (labelText) {
        var labelY = y - 4 < plot.top + 10 ? y + 12 : y - 4;
        var rightLabel = svg("text", {
          x: plot.left + plot.w - 4,
          y: round2(labelY),
          "text-anchor": "end",
          class: "chart-ref-label",
        });
        rightLabel.textContent = labelText;
        overlay.appendChild(rightLabel);
      }
    });
  }

  function buildYScale(group, view, model) {
    var seriesList = group.series;
    var min = Infinity;
    var max = -Infinity;
    var hasAny = false;
    var hasZero = false;
    var unit = unitKind(group.unit) === "duration" ? "seconds" : group.unit;
    if (view === "stacked_bar") {
      for (var si = 0; si < model.xLayout.count; si++) {
        var pos = 0;
        var neg = 0;
        seriesList.forEach(function (item) {
          var value = item.valuesBySlot[si];
          if (!isNum(value)) return;
          hasAny = true;
          if (value >= 0) pos += value;
          else neg += value;
        });
        if (pos > max) max = pos;
        if (neg < min) min = neg;
      }
      if (!hasAny) return null;
      var stackedDomain = niceDomain(min, max, true, unit);
      return {
        log: false,
        min: stackedDomain.min,
        max: stackedDomain.max,
        ticks: stackedDomain.ticks,
      };
    }
    seriesList.forEach(function (item) {
      for (var si = 0; si < model.xLayout.count; si++) {
        var value = item.valuesBySlot[si];
        if (!isNum(value)) continue;
        hasAny = true;
        if (value < min) min = value;
        if (value > max) max = value;
        if (value === 0) hasZero = true;
      }
    });
    if (!hasAny) return null;
    if (model.yLog) {
      if (!(max > 0)) return null;
      return prepareLogScale(min > 0 ? min : max, max);
    }
    var includeZero = view === "bar" || view === "area" || hasZero;
    var domain = niceDomain(min, max, includeZero, unit);
    return { log: false, min: domain.min, max: domain.max, ticks: domain.ticks };
  }

  function addDataMissingMark(marks, x, y) {
    appendMissingMark(marks, x, y);
  }

  // Dense scatters shrink and fade so a few thousand points stay readable.
  function scatterDotStyle(count) {
    if (!(count > 200)) return { r: 3.5, opacity: 1 };
    if (count <= 500) {
      var a = (count - 200) / 300;
      return { r: round2(3.5 - 0.7 * a), opacity: 1 };
    }
    if (count <= 2500) {
      var b = (count - 500) / 2000;
      return { r: round2(2.8 - 1.2 * b), opacity: round2(0.75 - 0.4 * b) };
    }
    return { r: 1.6, opacity: 0.35 };
  }

  function drawDataLineSeries(marks, plot, model, scale, seriesList, view, baselineY, slotX) {
    var slotCount = model.xLayout.count;
    var showDots = slotCount <= 40;
    var drawArea = view === "area" && !scale.log && Math.abs(scale.min) < 1e-9;
    var missingY = plot.top + plot.h - 4;
    seriesList.forEach(function (item) {
      var g = svg("g", {
        class: "chart-series " + item.colorClass + (item.dashClass || ""),
      });
      var points = [];
      for (var i = 0; i < slotCount; i++) {
        var value = item.valuesBySlot[i];
        points.push(
          isNum(value)
            ? {
                index: i,
                x: slotX[i],
                y: yDataPos(plot, scale, value, model.reverseY),
                value: value,
              }
            : null
        );
      }
      for (var i = 0; i < slotCount - 1; i++) {
        var p0 = points[i];
        var p1 = points[i + 1];
        if (!p0 || !p1) continue;
        if (drawArea) {
          g.appendChild(
            svg("path", {
              d:
                "M " + round2(p0.x) + " " + round2(baselineY) +
                " L " + round2(p0.x) + " " + round2(p0.y) +
                " L " + round2(p1.x) + " " + round2(p1.y) +
                " L " + round2(p1.x) + " " + round2(baselineY) + " Z",
              class: "chart-area",
            })
          );
        }
        g.appendChild(
          svg("path", {
            d:
              "M " + round2(p0.x) + " " + round2(p0.y) +
              " L " + round2(p1.x) + " " + round2(p1.y),
            class: "chart-line",
          })
        );
      }
      points.forEach(function (point) {
        if (!point) return;
        var isolated = !points[point.index - 1] && !points[point.index + 1];
        if (showDots || isolated) {
          g.appendChild(
            svg("circle", {
              cx: round2(point.x),
              cy: round2(point.y),
              r: showDots ? 2.4 : 3,
              class: "chart-dot",
            })
          );
        }
        if (point.value === 0) {
          g.appendChild(
            svg("line", {
              x1: round2(point.x - 4),
              x2: round2(point.x + 4),
              y1: round2(baselineY),
              y2: round2(baselineY),
              class: "chart-zero",
            })
          );
        }
      });
      for (var i = 0; i < slotCount; i++) {
        if (item.nullSlots[i] && !isNum(item.valuesBySlot[i])) {
          addDataMissingMark(g, slotX[i], missingY);
        }
      }
      marks.appendChild(g);
    });
  }

  function drawDataScatterSeries(marks, plot, model, scale, seriesList, slotX) {
    var slotCount = model.xLayout.count;
    var dotStyle = scatterDotStyle(model.rows.length);
    seriesList.forEach(function (item) {
      var g = svg("g", {
        class: "chart-series " + item.colorClass + (item.dashClass || ""),
      });
      if (item.lineOverlay) {
        var validCount = 0;
        var lastPoint = null;
        var prev = null;
        for (var i = 0; i < slotCount; i++) {
          var value = item.valuesBySlot[i];
          if (!isNum(value)) {
            prev = null;
            continue;
          }
          var x = slotX[i];
          var y = yDataPos(plot, scale, value, model.reverseY);
          validCount++;
          lastPoint = { x: x, y: y };
          if (prev) {
            g.appendChild(
              svg("path", {
                d: "M " + round2(prev.x) + " " + round2(prev.y) + " L " + round2(x) + " " + round2(y),
                class: "chart-line",
              })
            );
          }
          prev = { x: x, y: y };
        }
        if (validCount === 1 && lastPoint) {
          g.appendChild(
            svg("circle", {
              cx: round2(lastPoint.x),
              cy: round2(lastPoint.y),
              r: Math.min(3, dotStyle.r),
              class: "chart-dot",
              opacity: dotStyle.opacity < 1 ? dotStyle.opacity : null,
            })
          );
        }
      } else {
        item.points.forEach(function (point) {
          if (!isNum(point.y)) return;
          var x = slotX[point.slotIndex];
          var y = yDataPos(plot, scale, point.y, model.reverseY);
          var circle = svg("circle", {
            cx: round2(x),
            cy: round2(y),
            r: dotStyle.r,
            class: "chart-dot",
            opacity: dotStyle.opacity < 1 ? dotStyle.opacity : null,
          });
          var tip = svg("title", {});
          tip.textContent =
            model.xLayout.label(model.xLayout.slots[point.slotIndex]) +
            ": " +
            item.label +
            " " +
            fmtDatum(point.y, item.unit);
          circle.appendChild(tip);
          g.appendChild(circle);
        });
      }
      marks.appendChild(g);
    });
  }

  // Draws one axis's bars into `lanes.count` side-by-side lanes per slot,
  // starting at `lanes.first`. A stacked axis uses a single lane.
  function drawDataBarSeries(marks, plot, model, axis, view, slotX, lanes) {
    var scale = axis.scale;
    var seriesList = axis.series;
    var baselineY = axis.baseline(plot);
    var slotCount = model.xLayout.count;
    var missingY = plot.top + plot.h - 4;
    var band = plot.w / Math.max(1, slotCount);
    var stacked = view === "stacked_bar";
    var count = lanes.count;
    var clusterWidth = stacked && count === 1 ? Math.max(1, band * 0.58) : band * 0.72;
    var gap = count > 1 && clusterWidth / count > 4 ? 1 : 0;
    var eachWidth = Math.max(1, (clusterWidth - gap * (count - 1)) / count);
    function laneX(slot, lane) {
      var left = slotX[slot] - clusterWidth / 2;
      if (!model.xLayout.category) {
        left = Math.max(plot.left, Math.min(plot.left + plot.w - clusterWidth, left));
      }
      return left + lane * (eachWidth + gap);
    }
    if (stacked) {
      for (var i = 0; i < slotCount; i++) {
        var x = laneX(i, lanes.first);
        var posBase = 0;
        var negBase = 0;
        var anyValue = false;
        var anyNull = false;
        seriesList.forEach(function (item) {
          var value = item.valuesBySlot[i];
          if (!isNum(value)) {
            if (item.nullSlots[i]) anyNull = true;
            return;
          }
          anyValue = true;
          var base = value >= 0 ? posBase : negBase;
          var top = base + value;
          var y0 = yDataPos(plot, scale, base, model.reverseY);
          var y1 = yDataPos(plot, scale, top, model.reverseY);
          var y = Math.min(y0, y1);
          var height = Math.abs(y1 - y0);
          if (height > 0) {
            marks.appendChild(
              svg("rect", {
                x: round2(x),
                y: round2(y),
                width: round2(eachWidth),
                height: round2(height),
                rx: 1,
                class: "chart-bar " + item.colorClass + (item.dashClass || ""),
              })
            );
          }
          if (value >= 0) posBase = top;
          else negBase = top;
        });
        if (!anyValue && anyNull) addDataMissingMark(marks, x + eachWidth / 2, missingY);
      }
      return;
    }
    for (var i = 0; i < slotCount; i++) {
      seriesList.forEach(function (item, si) {
        var barX = laneX(i, lanes.first + si);
        var value = item.valuesBySlot[i];
        if (!isNum(value)) {
          if (item.nullSlots[i]) addDataMissingMark(marks, barX + eachWidth / 2, missingY);
          return;
        }
        if (value === 0) {
          marks.appendChild(
            svg("line", {
              x1: round2(barX),
              x2: round2(barX + eachWidth),
              y1: round2(baselineY),
              y2: round2(baselineY),
              class: "chart-zero " + item.colorClass + (item.dashClass || ""),
            })
          );
          return;
        }
        var valueY = yDataPos(plot, scale, value, model.reverseY);
        var y = Math.min(baselineY, valueY);
        var height = Math.abs(valueY - baselineY);
        if (!(height > 0)) return;
        marks.appendChild(
          svg("rect", {
            x: round2(barX),
            y: round2(y),
            width: round2(eachWidth),
            height: round2(height),
            rx: 1,
            class: "chart-bar " + item.colorClass + (item.dashClass || ""),
          })
        );
      });
    }
  }

  function dataHoverY(plot, axes, index) {
    var best = null;
    axes.forEach(function (axis) {
      axis.series.forEach(function (item) {
        var value = item.valuesBySlot[index];
        if (!isNum(value)) return;
        var y = axis.y(plot, value);
        if (best === null || y < best) best = y;
      });
    });
    return best === null ? axes[0].baseline(plot) : best;
  }

  function createDataHoverHandle(opts) {
    var wrapper = opts.wrapper;
    var plot = opts.plot;
    var W = opts.W;
    var H = opts.H;
    var tooltip = make("div", "chart-tooltip");
    tooltip.hidden = true;
    tooltip.setAttribute("aria-hidden", "true");
    wrapper.appendChild(tooltip);
    var guide = svg("line", {
      x1: 0,
      y1: plot.top,
      x2: 0,
      y2: plot.top + plot.h,
      class: "chart-hover-line",
      visibility: "hidden",
    });
    opts.overlay.appendChild(guide);

    function fillTooltip(index) {
      clear(tooltip);
      tooltip.appendChild(make("div", "chart-tooltip-date", opts.slots[index].label));
      var any = false;
      opts.series.forEach(function (item) {
        var value = item.valuesBySlot[index];
        var hasVal = isNum(value);
        var row = make("div", "chart-tooltip-row");
        row.appendChild(
          make("span", "chart-swatch " + item.colorClass + (item.dashClass || ""))
        );
        row.appendChild(make("span", "chart-tooltip-label", item.label));
        row.appendChild(
          make("span", "chart-tooltip-value", hasVal ? fmtDatum(value, item.unit) : "no data")
        );
        tooltip.appendChild(row);
        any = true;
      });
      if (!any) tooltip.appendChild(make("div", "chart-tooltip-row", "No data"));
    }

    return {
      slots: opts.slots,
      series: opts.series,
      xFor: opts.xFor,
      yFor: opts.yFor,
      showGuide: function (index) {
        var x = round2(opts.xFor(index));
        guide.setAttribute("x1", x);
        guide.setAttribute("x2", x);
        guide.setAttribute("visibility", "visible");
      },
      hideGuide: function () {
        guide.setAttribute("visibility", "hidden");
      },
      showTooltip: function (index) {
        fillTooltip(index);
        tooltip.hidden = false;
        var rect = wrapper.getBoundingClientRect();
        var widthPx = rect.width || W;
        var heightPx = rect.height || H;
        var x = opts.xFor(index);
        var y = opts.yFor(index);
        var leftPx = (x / W) * widthPx;
        var topPx = (y / H) * heightPx;
        var tipWidth = tooltip.offsetWidth || 140;
        var tipHeight = tooltip.offsetHeight || 40;
        var left = Math.max(tipWidth / 2 + 4, Math.min(widthPx - tipWidth / 2 - 4, leftPx));
        tooltip.style.left = round2(left) + "px";
        if (topPx < tipHeight + 20) {
          tooltip.classList.add("chart-tooltip-below");
          tooltip.style.top = round2(Math.min(heightPx - tipHeight - 4, topPx + 12)) + "px";
        } else {
          tooltip.classList.remove("chart-tooltip-below");
          tooltip.style.top = round2(topPx - 8) + "px";
        }
      },
      hideTooltip: function () {
        tooltip.hidden = true;
      },
      attachPointer: function (onIndex, onOut) {
        wrapper.addEventListener("pointermove", function (event) {
          var rect = wrapper.getBoundingClientRect();
          if (!rect.width) return;
          var localX = (event.clientX - rect.left) * (W / rect.width);
          if (localX < plot.left || localX > plot.left + plot.w) {
            onOut();
            return;
          }
          var best = Infinity;
          var bestIndex = 0;
          var count = opts.slots.length;
          for (var i = 0; i < count; i++) {
            var distance = Math.abs(opts.xFor(i) - localX);
            if (distance < best) {
              best = distance;
              bestIndex = i;
            }
          }
          onIndex(bestIndex);
        });
        wrapper.addEventListener("pointerleave", function () {
          onOut();
        });
      },
    };
  }

  function createDataHoverController(fig, handles) {
    if (!handles.length) return;
    var activeIndex = null;
    var activeHandle = handles[0];
    var live = fig.querySelector(".chart-live");
    if (!live) {
      live = make("div", "chart-live");
      live.setAttribute("aria-live", "polite");
      live.setAttribute("aria-atomic", "true");
      fig.appendChild(live);
    }

    function announce(handle, index) {
      var parts = [handle.slots[index].label];
      handle.series.forEach(function (item) {
        var value = item.valuesBySlot[index];
        parts.push(item.label + " " + (isNum(value) ? fmtDatum(value, item.unit) : "no data"));
      });
      live.textContent = parts.join(", ");
    }

    function hideAll() {
      activeIndex = null;
      handles.forEach(function (handle) {
        handle.hideGuide();
        handle.hideTooltip();
      });
    }

    function showAt(index, source, shouldAnnounce) {
      var count = handles[0].slots.length;
      if (!count) return;
      index = Math.max(0, Math.min(count - 1, index));
      var target = source || activeHandle || handles[0];
      activeIndex = index;
      activeHandle = target;
      handles.forEach(function (handle) {
        handle.showGuide(index);
        if (handle !== target) handle.hideTooltip();
      });
      target.showTooltip(index);
      if (shouldAnnounce) announce(target, index);
    }

    handles.forEach(function (handle) {
      handle.attachPointer(
        function (index) {
          showAt(index, handle);
        },
        function () {
          hideAll();
        }
      );
    });

    fig.addEventListener("keydown", function (event) {
      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
      if (
        event.target &&
        event.target !== fig &&
        event.target.closest &&
        event.target.closest("button, .chart-data")
      ) {
        return;
      }
      event.preventDefault();
      var count = handles[0].slots.length;
      if (!count) return;
      var next;
      if (activeIndex === null) {
        next = event.key === "ArrowRight" ? 0 : count - 1;
      } else {
        next = (activeIndex + (event.key === "ArrowRight" ? 1 : -1) + count) % count;
      }
      showAt(next, activeHandle || handles[0], true);
    });

    fig.addEventListener("blur", function () {
      hideAll();
    });
  }

  function dataLegendEntries(seriesList, view) {
    return seriesList.map(function (item) {
      var shape = "";
      if (view === "line" || view === "area") shape = "line";
      if (view === "scatter" && item.lineOverlay) shape = "line";
      return {
        label: item.label,
        colorClass: item.colorClass,
        dashClass: item.dashClass || "",
        planned: false,
        shape: shape,
      };
    });
  }

  function formatDataCell(cell, column) {
    if (cell === null || cell === undefined) return "—";
    var kind = columnKind(column);
    if (typeof cell === "number") return fmtDatum(cell, columnUnit(column));
    if (typeof cell === "string") {
      if (kind === "number" && cell.trim() !== "") {
        var parsed = Number(cell);
        if (isFinite(parsed)) return fmtDatum(parsed, columnUnit(column));
      }
      if (kind === "date") return formatDateCellText(cell);
      return cell;
    }
    return String(cell);
  }

  // Rows drawn at a time; a recorded trace has thousands.
  var DATA_ROWS_PER_PAGE = 200;

  // Columns that say what a row is, next to the plotted values.
  var ROW_CONTEXT_COLUMNS = [
    "day",
    "t_s",
    "lap",
    "name",
    "interval_s",
    "athlete",
    "title",
    "discipline",
    "channel",
    "zone",
  ];

  // Chooses what "Show data" lists: the plotted columns, then the context that
  // differs between rows. Context shared by every row becomes one line, and the
  // columns left out are named. A table visual (or no encoding) lists everything.
  function dataTableLayout(table, encoding, listAll) {
    var columns = Array.isArray(table.columns) ? table.columns : [];
    var rows = Array.isArray(table.rows) ? table.rows : [];
    var order = [];
    function add(index) {
      if (index >= 0 && order.indexOf(index) === -1) order.push(index);
    }
    var enc = encoding && typeof encoding === "object" ? encoding : {};
    add(findColumnIndex(columns, enc.x));
    if (listAll || !order.length) {
      columns.forEach(function (_, index) {
        add(index);
      });
      return { columns: columns, rows: rows, order: order, shared: [], hidden: [] };
    }
    add(findColumnIndex(columns, enc.series));
    (Array.isArray(enc.y) ? enc.y : []).forEach(function (name) {
      add(findColumnIndex(columns, name));
    });
    var shared = [];
    var sharedIndexes = [];
    ROW_CONTEXT_COLUMNS.forEach(function (name) {
      var index = findColumnIndex(columns, name);
      if (index < 0 || order.indexOf(index) >= 0) return;
      var first = rows.length ? rows[0][index] : null;
      var varies = rows.some(function (row) {
        return row[index] !== first;
      });
      if (varies) {
        add(index);
        return;
      }
      sharedIndexes.push(index);
      if (first !== null && first !== undefined && first !== "") {
        shared.push(formatDataCell(first, columns[index]));
      }
    });
    var hidden = [];
    columns.forEach(function (column, index) {
      if (order.indexOf(index) >= 0 || sharedIndexes.indexOf(index) >= 0) return;
      if (/_id$/.test(String(column && column.name))) return;
      hidden.push(columnLabel(column));
    });
    return { columns: columns, rows: rows, order: order, shared: shared, hidden: hidden };
  }

  function appendDataRows(tbody, layout, from, to) {
    var fragment = document.createDocumentFragment();
    for (var i = from; i < to; i++) {
      var cells = Array.isArray(layout.rows[i]) ? layout.rows[i] : [];
      var tr = document.createElement("tr");
      layout.order.forEach(function (columnIndex, position) {
        var column = layout.columns[columnIndex];
        var node = make(
          position === 0 ? "th" : "td",
          columnKind(column) === "text" ? "chart-data-text" : null,
          formatDataCell(cells[columnIndex], column)
        );
        if (position === 0) node.scope = "row";
        tr.appendChild(node);
      });
      fragment.appendChild(tr);
    }
    tbody.appendChild(fragment);
  }

  function countText(value) {
    return value.toLocaleString("en-US");
  }

  function genericDataWrap(table, encoding, state, listAll) {
    var layout = dataTableLayout(table, encoding, listAll);
    var total = layout.rows.length;
    var block = make("div", "chart-data-block");
    if (layout.shared.length) {
      block.appendChild(make("div", "chart-data-caption", layout.shared.join(" · ")));
    }

    var wrapper = make("div", "chart-data");
    wrapper.tabIndex = 0;
    wrapper.setAttribute("role", "region");
    wrapper.setAttribute("aria-label", "Chart data");
    var node = make("table", "chart-data-table");
    var thead = document.createElement("thead");
    var headRow = document.createElement("tr");
    layout.order.forEach(function (columnIndex) {
      var column = layout.columns[columnIndex];
      var th = make(
        "th",
        columnKind(column) === "text" ? "chart-data-text" : null,
        columnLabel(column)
      );
      th.scope = "col";
      headRow.appendChild(th);
    });
    thead.appendChild(headRow);
    node.appendChild(thead);
    var tbody = document.createElement("tbody");
    node.appendChild(tbody);
    wrapper.appendChild(node);
    block.appendChild(wrapper);

    // The figure is redrawn on resize, so the row count lives in `state`.
    var shown = Math.min(total, Math.max(DATA_ROWS_PER_PAGE, state.tableRows || 0));
    appendDataRows(tbody, layout, 0, shown);

    if (total > DATA_ROWS_PER_PAGE) {
      var footer = make("div", "chart-data-footer");
      var status = make("span", "chart-data-status");
      status.setAttribute("role", "status");
      footer.appendChild(status);
      var more = make("button", "chart-toggle chart-data-more");
      more.type = "button";
      var update = function () {
        status.textContent = "Showing " + countText(shown) + " of " + countText(total) + " rows";
        more.textContent = "Show " + Math.min(DATA_ROWS_PER_PAGE, total - shown) + " more";
      };
      update();
      if (shown < total) footer.appendChild(more);
      more.addEventListener("click", function () {
        var next = Math.min(total, shown + DATA_ROWS_PER_PAGE);
        appendDataRows(tbody, layout, shown, next);
        shown = next;
        state.tableRows = shown;
        update();
        if (shown === total) {
          wrapper.focus({ preventScroll: true });
          footer.removeChild(more);
        }
      });
      block.appendChild(footer);
    }
    if (layout.hidden.length) {
      block.appendChild(
        make(
          "div",
          "chart-data-caption",
          "Not shown: " + layout.hidden.join(", ") + ". The CSV or Markdown export has every column."
        )
      );
    }
    return block;
  }

  function renderDataStat(fig, state, seriesList, model) {
    var grid = make("div", "chart-stat-grid");
    var parts = [];
    seriesList.forEach(function (item) {
      var latest = null;
      item.points.forEach(function (point) {
        if (point && isNum(point.y)) latest = point;
      });
      var tile = make("div", "chart-stat");
      tile.appendChild(make("div", "chart-stat-label", item.label));
      tile.appendChild(
        make("div", "chart-stat-value", latest ? fmtDatum(latest.y, item.unit) : "—")
      );
      grid.appendChild(tile);
      parts.push(item.label + " " + (latest ? fmtDatum(latest.y, item.unit) : "no data"));
    });
    fig.appendChild(grid);
    return parts;
  }

  function drawDataFigure(container, state, resolved) {
    var title =
      resolved.title !== null && resolved.title !== undefined && resolved.title !== ""
        ? String(resolved.title)
        : "Chart";
    var model = buildDataModel(resolved);
    model.title = title;
    var view = normalizeView(resolved.view);
    var notes = model.notes.slice();

    var fig = make("figure", "chart");
    fig.setAttribute("role", "group");
    fig.setAttribute("aria-label", title);
    fig.setAttribute("tabindex", "0");
    fig.appendChild(make("figcaption", "chart-title", title));

    var subtitleBit = [];
    var fitted = fittedSubtitle(model.fitted);
    if (fitted) subtitleBit.push(fitted);
    if (view === "stat" && model.rows.length > 1) subtitleBit.push(model.rows.length + " rows");
    var subtitleText = subtitleBit.join(" · ");
    if (subtitleText) fig.appendChild(make("div", "chart-subtitle", subtitleText));
    if (resolved.error) {
      var errorBox = make("div", "chart-error", String(resolved.error));
      errorBox.setAttribute("role", "alert");
      fig.appendChild(errorBox);
    }
    container.appendChild(fig);

    var emptyInfo = {
      legend: null,
      notes: notes,
      dataWrap: null,
      summary: title + ". No data." + (subtitleText ? " " + subtitleText + "." : ""),
    };
    if (!model.columns.length || !model.rows.length) {
      fig.appendChild(make("div", "chart-empty", "No data to display."));
      finishFigure(fig, state, emptyInfo);
      return;
    }

    if (view === "table") {
      fig.appendChild(genericDataWrap(model.table, resolved.encoding, state, true));
      finishFigure(fig, state, {
        legend: null,
        notes: notes,
        dataWrap: null,
        summary:
          title + ". Data table with " + model.rows.length + " rows." +
          (subtitleText ? " " + subtitleText + "." : ""),
      });
      return;
    }

    if (view === "stat") {
      var statParts = renderDataStat(fig, state, model.series, model);
      finishFigure(fig, state, {
        legend: null,
        notes: notes,
        dataWrap: genericDataWrap(model.table, resolved.encoding, state, false),
        summary:
          title + ". Stat. " + statParts.join(", ") + "." +
          (subtitleText ? " " + subtitleText + "." : ""),
      });
      return;
    }

    model.series.forEach(function (item) {
      // Only a column in the points' own unit can be a fitted line over them.
      if (view === "scatter" && item.yOrder > 0 && item.unit === model.series[0].unit) {
        item.lineOverlay = true;
      }
    });
    var plottedSeries = model.series.filter(function (item) {
      return item.hasData;
    });
    if (!plottedSeries.length || !model.xLayout.count) {
      fig.appendChild(make("div", "chart-empty", "No data to display."));
      finishFigure(fig, state, emptyInfo);
      return;
    }
    applyDataPalette(plottedSeries, state.palette);

    var host = make("div", "chart-plots");
    fig.appendChild(host);
    var handles = [];
    var slotLabels = model.xLayout.slots.map(function (slot) {
      return { label: model.xLayout.label(slot) };
    });

    var W = measureWidth(host, fig, 320);
    var isBar = view === "bar" || view === "stacked_bar";
    model.xLayout.timeAxis = Boolean(model.xLayout.dates && !isBar && model.xLayout.time);
    var valueAxes = groupByUnit(plottedSeries)
      .map(function (group) {
        return dataAxis(group, view, model);
      })
      .filter(Boolean);
    var plots = planPlots(valueAxes, W);
    if (plots.length > 1) {
      notes.push("Series with different units are shown in separate panels.");
    }
    var xTitle = columnBaseLabel(model.xCol);
    if (xTitle && plots.length) {
      plots[plots.length - 1].bottom = 44;
    }
    // Reference lines carry no unit: y lines belong to the first y column.
    var refUnit = model.series[0].unit;

    plots.forEach(function (planned, pi) {
      if (isBar && !model.yLog && planned.axes.length > 1) {
        alignZero(
          planned.axes.map(function (axis) {
            return axis.scale;
          })
        );
      }
      var panel = openPlot(host, W, plots, pi, title);
      var plot = panel.plot;
      var marks = panel.marks;
      drawDataXAxis(panel.axes, plot, model.xLayout, pi === plots.length - 1);
      if (xTitle && pi === plots.length - 1) {
        var xTitleNode = svg("text", {
          x: round2(plot.left + plot.w / 2),
          y: round2(plot.top + plot.h + 34),
          "text-anchor": "middle",
          class: "chart-axis-text chart-axis-title",
        });
        xTitleNode.textContent = xTitle;
        panel.axes.appendChild(xTitleNode);
      }

      var slotX = [];
      for (var i = 0; i < model.xLayout.count; i++) {
        slotX.push(slotXPos(plot, model.xLayout, i));
      }
      function laneCount(axis) {
        return view === "stacked_bar" ? 1 : axis.series.length;
      }
      var lanes = {
        first: 0,
        count: planned.axes.reduce(function (total, axis) {
          return total + laneCount(axis);
        }, 0),
      };
      planned.axes.forEach(function (axis) {
        if (view === "scatter") {
          drawDataScatterSeries(marks, plot, model, axis.scale, axis.series, slotX);
        } else if (isBar) {
          drawDataBarSeries(marks, plot, model, axis, view, slotX, lanes);
          lanes.first += laneCount(axis);
        } else {
          drawDataLineSeries(
            marks, plot, model, axis.scale, axis.series, view, axis.baseline(plot), slotX
          );
        }
      });
      var refAxis = planned.axes.filter(function (axis) {
        return axis.unit === refUnit;
      })[0];
      drawDataReferenceLines(
        panel.overlay,
        plot,
        model.xLayout,
        (refAxis || planned.axes[0]).scale,
        model.reverseY,
        model.refs.filter(function (ref) {
          return refAxis || ref.axis === "x";
        })
      );

      handles.push(
        createDataHoverHandle({
          wrapper: panel.wrapper,
          overlay: panel.overlay,
          plot: plot,
          W: W,
          H: plot.H,
          slots: slotLabels,
          series: plotSeriesOf(planned.axes),
          xFor: function (index) {
            return slotX[index];
          },
          yFor: function (index) {
            return dataHoverY(plot, planned.axes, index);
          },
        })
      );
    });

    createDataHoverController(fig, handles);

    var kindLabels = {
      line: "Line chart",
      area: "Area chart",
      scatter: "Scatter chart",
      bar: "Bar chart",
      stacked_bar: "Stacked bar chart",
    };
    var kind = kindLabels[view] || "Chart";
    var hasMissingData = false;
    if (view !== "scatter") {
      plottedSeries.forEach(function (item) {
        for (var si = 0; si < model.xLayout.count; si++) {
          if (!isNum(item.valuesBySlot[si]) && item.nullSlots[si]) {
            hasMissingData = true;
            return;
          }
        }
      });
    }
    var legendEntries = dataLegendEntries(plottedSeries, view);
    if (plottedSeries.length === 1 && titleNamesLabel(title, plottedSeries[0].label)) {
      legendEntries = [];
    }
    if (hasMissingData) legendEntries.push(noDataLegendEntry());
    finishFigure(fig, state, {
      legend: legendEntries,
      notes: notes,
      dataWrap: genericDataWrap(model.table, resolved.encoding, state, false),
      summary:
        title + ". " + kind + ". " +
        (subtitleText ? subtitleText + ". " : "") +
        model.rows.length + " rows.",
    });
  }

  function isAttached(node) {
    if (node.isConnected !== undefined) return node.isConnected;
    return document.documentElement.contains(node);
  }

  function render(container, resolved, options) {
    if (!container) return;
    if (cleanups) {
      var previous = cleanups.get(container);
      if (previous) {
        try {
          previous();
        } catch (err) {
          // ignore cleanup errors
        }
        cleanups.delete(container);
      }
    }
    options = options && typeof options === "object" ? options : {};
    var state = {
      tableOpen: Boolean(options.tableOpen),
      onTableToggle: typeof options.onTableToggle === "function" ? options.onTableToggle : null,
    };
    resolved = resolved && typeof resolved === "object" ? resolved : {};
    state.palette =
      options.colorMap && typeof options.colorMap === "object"
        ? options.colorMap
        : createColorMap([resolved]);

    function drawFigure() {
      clear(container);
      if (isDataVisual(resolved)) {
        drawDataFigure(container, state, resolved);
        return;
      }
      var view = normalizeView(resolved.view);
      var title =
        resolved.title !== null && resolved.title !== undefined && resolved.title !== ""
          ? String(resolved.title)
          : "Chart";

      var fig = make("figure", "chart");
      fig.setAttribute("role", "group");
      fig.setAttribute("aria-label", title);
      fig.setAttribute("tabindex", "0");
      fig.appendChild(make("figcaption", "chart-title", title));

      var collected = collectSeries(resolved);
      applyPalette(collected.series, state.palette);
      var results = collected.results;
      var allSeries = collected.series;
      var bucket =
        results.length && results[0] && typeof results[0].bucket === "string"
          ? results[0].bucket
          : "day";
      var resultNotes = [];
      results.forEach(function (result) {
        if (Array.isArray(result.notes)) {
          result.notes.forEach(function (note) {
            if (typeof note === "string") resultNotes.push(note);
          });
        }
      });
      var notes = resultNotes.slice();

      var viableSeries = allSeries.filter(hasValues);
      var emptySeries = allSeries.filter(function (item) {
        return !hasValues(item);
      });
      var emptyMessages = [];
      emptySeries.forEach(function (item) {
        var message = emptyMessageForNature(item.nature);
        if (emptyMessages.indexOf(message) === -1) emptyMessages.push(message);
      });

      var subtitle = subtitleParts(results, allSeries.length ? allSeries : viableSeries);
      var subtitleText = subtitle.join(" · ");
      if (subtitleText) fig.appendChild(make("div", "chart-subtitle", subtitleText));
      if (resolved.error) {
        var errorBox = make("div", "chart-error", String(resolved.error));
        errorBox.setAttribute("role", "alert");
        fig.appendChild(errorBox);
      }

      container.appendChild(fig);

      var info;
      if (!results.length) {
        fig.appendChild(make("div", "chart-empty", "No data to display."));
        info = {
          legend: null,
          notes: notes,
          dataWrap: null,
          summary: title + ". No data." + (subtitleText ? " " + subtitleText + "." : ""),
        };
      } else {
        var dates = collectDates(viableSeries);
        if (!viableSeries.length) {
          var emptyMessage = emptyMessages.length ? emptyMessages.join(" ") : "No data to display.";
          fig.appendChild(make("div", "chart-empty", emptyMessage));
          info = {
            legend: null,
            notes: notes,
            dataWrap: null,
            summary: title + ". " + emptyMessage + (subtitleText ? " " + subtitleText + "." : ""),
          };
        } else {
          var currentDate = null;
          dates.forEach(function (date) {
            if (currentDate) return;
            viableSeries.forEach(function (item) {
              if (!currentDate && isCurrentBucket(date, item.bucket || bucket, item)) {
                currentDate = date;
              }
            });
          });
          var progressNote = currentDate
            ? inProgressNote(
                bucket,
                currentDate,
                viableSeries.length ? viableSeries[0].end : null
              )
            : "";
          var hasPartial = false;
          var missedNotes = [];
          var partialNotes = [];
          viableSeries.forEach(function (item) {
            var progress = seriesProgressNote(item);
            if (progress.partial) hasPartial = true;
            if (!progress.text) return;
            if (progress.missed) missedNotes.push(progress.text);
            else partialNotes.push(progress.text);
          });
          notes = [];
          if (hasPartial) {
            notes.push(
              "Values marked ≥ are partial: some sessions in the period have no recorded value."
            );
          }
          missedNotes.forEach(function (note) {
            notes.push(note);
          });
          partialNotes.forEach(function (note) {
            notes.push(note);
          });
          if (progressNote) notes.push(progressNote);
          emptyMessages.forEach(function (message) {
            notes.push(message);
          });
          resultNotes.forEach(function (note) {
            notes.push(note);
          });
          var ctx = {
            title: title,
            view: view,
            results: results,
            series: viableSeries,
            allSeries: allSeries,
            dates: dates,
            bucket: bucket,
            notes: notes,
            subtitle: subtitleText,
          };
          if (view === "scatter") info = renderScatter(fig, state, ctx);
          else if (view === "stat") info = renderStat(fig, state, ctx);
          else if (view === "table") info = renderTable(fig, state, ctx);
          else if (view === "line" || view === "area") info = renderLineOrArea(fig, state, ctx, view);
          else info = renderBars(fig, state, ctx, view);
        }
      }
      finishFigure(fig, state, info);
    }

    function measuredWidth() {
      var host = container.querySelector(".chart-plots");
      if (host && host.clientWidth) return Math.round(host.clientWidth);
      var fig = container.querySelector(".chart");
      if (fig && fig.clientWidth) return Math.round(fig.clientWidth);
      if (container.clientWidth) return Math.round(container.clientWidth);
      return 320;
    }

    drawFigure();

    var lastWidth = measuredWidth();
    var resizeObserver = null;
    var windowHandler = null;
    var rafId = null;
    var raf =
      typeof window.requestAnimationFrame === "function"
        ? window.requestAnimationFrame.bind(window)
        : function (fn) {
            return setTimeout(fn, 16);
          };
    var caf =
      typeof window.cancelAnimationFrame === "function"
        ? window.cancelAnimationFrame.bind(window)
        : clearTimeout;

    function cleanup() {
      if (resizeObserver) {
        resizeObserver.disconnect();
        resizeObserver = null;
      }
      if (windowHandler) {
        window.removeEventListener("resize", windowHandler);
        windowHandler = null;
      }
      if (rafId !== null) {
        caf(rafId);
        rafId = null;
      }
      if (cleanups) cleanups.delete(container);
    }

    function applyResize() {
      rafId = null;
      if (!isAttached(container)) {
        cleanup();
        return;
      }
      var width = measuredWidth();
      if (width && Math.abs(width - lastWidth) > 1) {
        lastWidth = width;
        drawFigure();
      }
    }

    function onResize() {
      if (!isAttached(container)) {
        cleanup();
        return;
      }
      if (rafId !== null) return;
      rafId = raf(applyResize);
    }

    if (typeof window.ResizeObserver === "function") {
      resizeObserver = new window.ResizeObserver(onResize);
      resizeObserver.observe(container);
    } else {
      windowHandler = onResize;
      window.addEventListener("resize", windowHandler);
    }
    rafId = raf(function () {
      rafId = null;
      applyResize();
    });
    if (cleanups) cleanups.set(container, cleanup);
  }

  function destroy(container) {
    if (!container || !cleanups) return;
    var cleanup = cleanups.get(container);
    if (cleanup) {
      try {
        cleanup();
      } catch (err) {
        // ignore cleanup errors
      }
    }
  }

  window.OpenPeaksCharts = { render: render, destroy: destroy, colorMap: createColorMap };
})();
