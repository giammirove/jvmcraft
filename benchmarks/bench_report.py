"""The results of benchmarks/bench.py as a web page, a Markdown page for GitHub, and charts (SVG).

The chart of a group has the times of its tests, ours above the other JVM's; with several rounds a
box plot of them. The one of all groups has our speed relative to theirs. A panel is one comparison, and
the scales are logarithmic: twice as fast and twice as slow are equally far.
"""
from html import escape
import json
import math
import re
from pathlib import Path
import shutil
import statistics
import subprocess

import bench

# Up to this factor either way a test counts as equally fast (as in jit_score.py).
LEVEL = 1.1
OURS = "JVMCraft"

LIGHT = {"surface": "#ffffff", "page": "#f9f9f9", "ink": "#191919", "ink2": "#666666", "grid": "#e7e7e7", "base": "#c2c2c2",
         "faster": "#257de0", "level": "#9a9a9a", "slower": "#ec4647"}
DARK = {"surface": "#191919", "page": "#0b0b0b", "ink": "#efefef", "ink2": "#9c9c9c", "grid": "#303030", "base": "#474747",
        "faster": "#338ced", "level": "#7d7d7d", "slower": "#eb6263"}
FONT = 'system-ui, -apple-system, "Segoe UI", sans-serif'
CHART_CSS = f"""svg.chart text {{ font: 12px {FONT}; fill: VAR(ink2); }}
svg.chart .title {{ font-size: 15px; font-weight: 600; fill: VAR(ink); }}
svg.chart .panel {{ font-weight: 600; fill: VAR(ink); }}
svg.chart .name, svg.chart .value {{ fill: VAR(ink); }}
svg.chart .surface {{ fill: VAR(surface); }}
svg.chart .grid {{ stroke: VAR(grid); }}
svg.chart .base {{ stroke: VAR(base); }}
svg.chart .faster {{ fill: VAR(faster); }}
svg.chart .level {{ fill: VAR(level); }}
svg.chart .slower {{ fill: VAR(slower); }}
svg.chart .range {{ stroke: VAR(ink); stroke-width: 1.5; }}
svg.chart .faster-line {{ stroke: VAR(faster); stroke-width: 1.5; }}
svg.chart .level-line {{ stroke: VAR(level); stroke-width: 1.5; }}
"""

WIDTH, MARGIN, NAMES, GAP = 880, 16, 176, 28
PANEL = 270  # at least so wide: a chart with many panels is wider
ROW, BAR, TICKS = 24, 14, 22
VALUE = 50  # room for a value beside the longest bar


def css(colors):
    """For an image, which can't ask the page for its colors; None: the page's variables."""
    text = CHART_CSS
    for role in LIGHT:
        text = text.replace(f"VAR({role})", colors[role] if colors else f"var(--{role})")
    return text


def number(speed):
    return f"{speed:.2f}×" if speed < 10 else f"{speed:.0f}×"


def with_range(speed, rounds):
    return f"{number(speed)} ({number(rounds[0])}–{number(rounds[1])})" if rounds else number(speed)


def verdict(speed):
    return "faster" if speed > LEVEL else "slower" if is_slower(speed) else "level"


def is_slower(speed):
    return speed is not None and speed < 1 / LEVEL


def bar(x0, x1, y, kind):
    """Square at x0, rounded at x1."""
    r = min(4, abs(x1 - x0))
    side = 1 if x1 > x0 else -1
    return (f'<path class="{kind}" d="M{x0:.1f} {y}H{x1 - side * r:.1f}Q{x1:.1f} {y} {x1:.1f} {y + r:.1f}V{y + BAR - r:.1f}'
            f'Q{x1:.1f} {y + BAR} {x1 - side * r:.1f} {y + BAR}H{x0:.1f}Z"/>')


class Svg:
    def __init__(self, title, subtitle, height, panels=0):
        self.title, self.height = title, height
        gaps = 2 * MARGIN + NAMES + GAP * (panels - 1)
        self.width = max(WIDTH, gaps + PANEL * panels)
        self.panel = (self.width - gaps) / max(panels, 1)
        self.parts = [f'<rect class="surface" width="{self.width}" height="{height}"/>']
        self.text(MARGIN, 26, title, "title")
        self.text(MARGIN, 46, subtitle)

    def text(self, x, y, text, kind="", anchor="start"):
        self.parts.append(f'<text class="{kind}" x="{x:.1f}" y="{y:.1f}" text-anchor="{anchor}">{escape(text)}</text>')

    def line(self, x, y0, y1, kind):
        self.parts.append(f'<path class="{kind}" d="M{round(x) + 0.5} {y0}V{y1}"/>')

    def hit(self, x, y, width, value, label, height=ROW):
        """What the pointer or the keyboard finds: the whole row of a panel."""
        self.parts.append(f'<rect class="hit" x="{x:.1f}" y="{y}" width="{width:.1f}" height="{height}" fill="transparent" tabindex="0" '
                          f'role="img" aria-label="{escape(label)}: {escape(value)}" data-value="{escape(value)}" data-label="{escape(label)}"/>')

    def spread(self, times, x_of, y, kind):
        """A dot for one round; for several |--[--|--]--|. The end of it."""
        low, first, middle, third, high = (x_of(max(t, bench.LEAST)) for t in bench.spread(times))
        if high > low:
            self.parts.append(f'<path class="{kind}-line" d="M{low:.1f} {y}H{high:.1f}M{low:.1f} {y - 4}v8M{high:.1f} {y - 4}v8"/>')
        if third - first >= 8:
            self.parts.append(f'<rect class="{kind}" x="{first:.1f}" y="{y - 5}" width="{third - first:.1f}" height="10" rx="2"/>'
                              f'<rect class="surface" x="{min(max(middle, first + 2), third - 2) - 1:.1f}" y="{y - 5}" width="2" height="10"/>')
            return high
        self.parts.append(f'<circle class="{kind}" cx="{middle:.1f}" cy="{y}" r="4"/>')
        return max(high, middle + 4)

    def render(self, colors=None):
        style = f"<style>{css(colors)}</style>" if colors else ""
        return (f'<svg xmlns="http://www.w3.org/2000/svg" class="chart" viewBox="0 0 {self.width} {self.height}" width="{self.width}" '
                f'height="{self.height}" role="group" aria-label="{escape(self.title)}">{style}{"".join(self.parts)}</svg>\n')


def legend(svg, y):
    x = MARGIN
    for kind, text in (("faster", "faster"), ("level", "within 10 %"), ("slower", "slower")):
        svg.parts.append(f'<rect class="{kind}" x="{x}" y="{y - 9}" width="10" height="10" rx="2"/>')
        svg.text(x + 15, y, text)
        x += 36 + 6.4 * len(text)


def speed_chart(title, subtitle, panels, names):
    """`panels`: a title, and for each name None or a speed, its range or None, and what to say about it."""
    top = 104
    svg = Svg(title, subtitle, top + ROW * len(names) + TICKS + 12, len(panels))
    legend(svg, 68)
    if any(row and row[1] for _, rows in panels for row in rows):
        svg.text(svg.width - MARGIN, 68, "Line: slowest to fastest round", "", "end")
    speeds = [speed for _, rows in panels for row in rows if row for speed in (row[0], *(row[1] or ()))]
    # Whole powers of two, the same for all panels.
    low = min(-1, math.floor(math.log2(min(speeds))))
    high = max(1, math.ceil(math.log2(max(speeds))))
    width = svg.panel
    bottom = top + ROW * len(names)
    step = math.ceil((high - low) / max(2, (width - 2 * VALUE) // 40))
    for i, name in enumerate(names):
        svg.text(MARGIN + NAMES - 12, top + ROW * i + 16, name, "name", "end")
    for p, (heading, rows) in enumerate(panels):
        left = MARGIN + NAMES + p * (width + GAP)
        def x_of(log):
            return left + VALUE + (log - low) / (high - low) * (width - 2 * VALUE)
        svg.text(left, top - 12, heading, "panel")
        for log in range(low, high + 1):
            if log % step == 0:
                svg.line(x_of(log), top, bottom, "base" if log == 0 else "grid")
                svg.text(x_of(log), bottom + 16, f"{2.0 ** log:g}×", "", "middle")
        for i, row in enumerate(rows):
            y = top + ROW * i
            if row is None:
                svg.text(x_of(0) + 6, y + 16, "no result")
                continue
            speed, rounds, label = row
            x = x_of(math.log2(speed))
            svg.parts.append(bar(x_of(0), x, y + (ROW - BAR) // 2, verdict(speed)))
            side = 1 if speed >= 1 else -1
            if rounds:
                x0, x1 = (x_of(math.log2(r)) for r in rounds)
                svg.parts.append(f'<path class="range" fill="none" d="M{x0:.1f} {y + 12}H{x1:.1f}M{x0:.1f} {y + 8}v8M{x1:.1f} {y + 8}v8"/>')
                x = max(x, x1) if side > 0 else min(x, x0)
            svg.text(x + side * 5, y + 16, number(speed), "value", "start" if side > 0 else "end")
            svg.hit(left, y, width, with_range(speed, rounds), label)
    return svg


def ticks_between(low, high):
    """1, 2 and 5 and their multiples by ten, with one at or beyond each end; fewer if they are many."""
    steps = [m / 10 ** e for e in (3, 2, 1) for m in (1, 2, 5)] + [m * 10 ** e for e in range(7) for m in (1, 2, 5)]
    first = max(i for i, s in enumerate(steps) if s <= max(low, bench.LEAST))
    last = max(first + 1, min(i for i, s in enumerate(steps) if s >= high))
    ticks = steps[first:last + 1]
    return ticks, ticks if len(ticks) <= 5 else [t for t in ticks if f"{t:g}".strip("0.")[0] == "1"]


def times_chart(title, note, tests, pairs, of="ms"):
    """Two lines for each test in each panel: ours, and the other JVM's. Of the groups' "mib" instead of times too."""
    unit, more = ("ms", "slower") if of == "ms" else ("MiB", "more")
    top, pair, speed_width, value = 104, 40, 58 if of == "ms" else 74, 58
    svg = Svg(title, note, top + pair * len(tests) + TICKS + 12, len(pairs))
    several = any(len(times) > 1 for t in tests for times in t[of].values())
    x = MARGIN
    for kind, text in (("faster", OURS), ("level", "the other JVM")):
        svg.parts.append(f'<circle class="{kind}" cx="{x + 4}" cy="64" r="4"/>')
        svg.text(x + 13, 68, text)
        x += 34 + 6.6 * len(text)
    if several:
        svg.text(x, 68, "Box: middle half of the rounds and their median (a dot if close). Line: least to most")
    width = svg.panel
    bottom = top + pair * len(tests)
    for i, t in enumerate(tests):
        svg.text(MARGIN + NAMES - 12, top + pair * i + 24, t["name"], "name", "end")
    for p, (a, b, ours, theirs) in enumerate(pairs):
        left = MARGIN + NAMES + p * (width + GAP)
        svg.text(left, top - 12, f"{ours} against {theirs}", "panel")
        found = [ms for t in tests for key in (a, b) for ms in t[of].get(key, [])]
        if not found:
            svg.text(left, top + 24, "no result")
            continue
        ticks, labeled = ticks_between(min(found), max(found))
        plot = width - speed_width - value - 8
        def x_of(ms):
            return left + 8 + plot * math.log(ms / ticks[0]) / math.log(ticks[-1] / ticks[0])
        for tick in labeled:
            svg.line(x_of(tick), top, bottom, "grid")
            svg.text(x_of(tick), bottom + 16, f"{tick:,} {unit}" if tick == labeled[0] else f"{tick:,}", "", "middle")
        for i, t in enumerate(tests):
            y = top + pair * i
            for key, kind, name, center in ((a, "faster", ours, y + 12), (b, "level", theirs, y + 27)):
                times = t[of].get(key)
                if not times:
                    svg.text(left + 8, center + 4, "no result")
                    continue
                end = svg.spread(times, x_of, center, kind)
                svg.text(end + 5, center + 4, f"{bench.short(statistics.median(times))} {unit}", "value")
                rounds = f", {len(times)} rounds" if len(times) > 1 else ""
                svg.hit(left, center - 8, width, f"{bench.milliseconds(times)} {unit}", f"{t['name']}, {name}{rounds}", 15)
            r = bench.speed(t, a, b, of)
            if r is not None:
                svg.text(left + width, y + 24, number(r) if of == "ms" else bench.less_memory(r), "value", "end")
                if is_slower(r):
                    svg.parts.append(f'<rect class="slower" x="{left + width - (48 if of == "ms" else 74):.1f}" y="{y + 15}" width="8" height="8" rx="2"/>')
    if any(is_slower(bench.speed(t, a, b, of)) for t in tests for a, b, *_ in pairs):
        svg.parts.append(f'<rect class="slower" x="{svg.width - MARGIN - 112}" y="59" width="8" height="8" rx="2"/>')
        svg.text(svg.width - MARGIN, 68, f"over 10 % {more}", "", "end")
    return svg


def memory_chart(memory):
    """One panel of bars for each workload; the one of interest stands out."""
    runtimes = list(dict.fromkeys(r for values in memory.values() for r in values))
    columns, top = 3, 92
    width = (WIDTH - 2 * MARGIN - GAP * (columns - 1)) / columns
    height = 24 + 20 * len(runtimes) + 22
    svg = Svg("Peak memory in a heap of 64 MiB", "Of the whole process, in MiB. Shorter is better", top + height * math.ceil(len(memory) / columns))
    scale = (width - 74 - 44) / max(v for values in memory.values() for v in values.values())
    for i, (workload, values) in enumerate(memory.items()):
        left, y = MARGIN + i % columns * (width + GAP), top + i // columns * height
        svg.text(left, y, workload, "panel")
        for runtime in runtimes:
            y += 20
            svg.text(left + 66, y + 4, runtime, "name", "end")
            if runtime in values:
                end = left + 74 + values[runtime] * scale
                svg.parts.append(bar(left + 74, end, y - 7, "faster" if runtime == OURS else "level"))
                svg.text(end + 5, y + 4, f"{values[runtime]:.0f}", "value")
                svg.hit(left, y - 12, width, f"{values[runtime]:.1f} MiB", f"{runtime}, {workload}")
    return svg


def table(heads, rows):
    """As HTML and as Markdown. The first column is text."""
    html = "<table><thead><tr>" + "".join(f"<th>{escape(h)}</th>" for h in heads) + "</tr></thead><tbody>" + "".join(
        "<tr>" + "".join(f"<td>{escape(c)}</td>" for c in row) + "</tr>" for row in rows) + "</tbody></table>"
    def line(cells):
        return "| " + " | ".join(c.replace("|", "\\|") for c in cells) + " |"
    markdown = "\n".join([line(heads), line(["---"] + ["---:"] * (len(heads) - 1)), *map(line, rows)])
    return html, markdown


def sections(results):
    """For each part of the report: the name of its image, a title, a note, the chart, the table, and for the tests of
    a group, which are folded up, a summary of them. Parts with the same summary are folded up together."""
    pairs = bench.comparisons(results)
    groups = results["groups"]
    speeds = {(g["key"], a, b): [bench.speed(t, a, b) for t in g["tests"]] for g in groups for a, b, *_ in pairs}
    headings = [f"{ours} against {theirs}" for _, _, ours, theirs in pairs]
    shown = lambda r: "–" if r is None else number(r)

    drawn = [g for g in groups if any(r is not None for a, b, *_ in pairs for r in speeds[g["key"], a, b])]
    if drawn:
        def total(group, key):
            times = [t["ms"].get(key) for t in group["tests"]]
            return f"{sum(map(statistics.median, times)):,.0f}" if all(times) else "–"
        rows = [[g["title"], *(total(g, c["key"]) for c in results["columns"]),
                 *("–" if (r := bench.mean(speeds[g["key"], a, b])) is None else with_range(r, bench.range_of_means(g["tests"], a, b))
                   for a, b, *_ in pairs)] for g in drawn]
        def bars(a, b):
            for g in drawn:
                r = bench.mean(speeds[g["key"], a, b])
                yield None if r is None else (r, bench.range_of_means(g["tests"], a, b), f"{g['title']}, mean of {len(g['tests'])}")
        panels = [(h, list(bars(a, b))) for h, (a, b, *_) in zip(headings, pairs)]
        yield "overview", "Speed by group", "", speed_chart("Speed by group", "Relative to the other JVM, geometric mean of each group: 1.5× is 50 % faster, to the right",
                                                      panels, [g["title"] for g in drawn]), table(["Group", *(f"{c['name']}, ms in total" for c in results["columns"]), *headings], rows), None
    def less(row, a, b):
        return "–" if (r := bench.speed(row, a, b, "mib")) is None else bench.less_memory(r)
    with_memory = [g for g in groups if g.get("mib")]
    if with_memory:
        rows = [[g["title"], *(bench.milliseconds(g["mib"][c["key"]]) if c["key"] in g["mib"] else "–" for c in results["columns"]),
                 *(less(g, a, b) for a, b, *_ in pairs)] for g in with_memory]
        tests = [{**g, "name": g["title"]} for g in with_memory]
        chart = times_chart("Peak memory by group", "Geometric mean of each group's tests, with the heap that each JVM chooses. To the left is less",
                            tests, pairs, "mib") if pairs else None
        yield "memory-by-group", "Peak memory by group", "", chart, table(["Group", *(f"{c['name']}, MiB" for c in results["columns"]), *headings], rows), None
    for g in groups:
        columns = results["columns"]
        rows = [[t["name"], *(bench.milliseconds(t["ms"][c["key"]]) if c["key"] in t["ms"] else "–" for c in columns),
                 *(shown(bench.speed(t, a, b)) for a, b, *_ in pairs)] for t in g["tests"]]
        chart = times_chart(g["title"], g["note"], g["tests"], pairs) if g in drawn else None
        summary = g["title"], ", ".join(f"{number(r)} {theirs}" for a, b, _, theirs in pairs if (r := bench.mean(speeds[g["key"], a, b])) is not None)
        yield g["key"], g["title"], g["note"], chart, table(["Test", *(f"{c['name']}, ms" for c in columns), *headings], rows), summary
        if pairs and any(t.get("mib") for t in g["tests"]):
            tests = [{"name": t["name"], "mib": t.get("mib", {})} for t in g["tests"]]
            rows = [[t["name"], *(bench.milliseconds(t["mib"][c["key"]]) if c["key"] in t["mib"] else "–" for c in columns),
                     *(less(t, a, b) for a, b, *_ in pairs)] for t in tests]
            title = f"{g['title']}: peak memory"
            chart = times_chart(title, "Of a process that runs only this test, for a second. To the left is less", tests, pairs, "mib")
            yield f"{g['key']}-memory", title, "", chart, table(["Test", *(f"{c['name']}, MiB" for c in columns), *headings], rows), summary
    if results["memory"]:
        runtimes = list(dict.fromkeys(r for values in results["memory"].values() for r in values))
        rows = [[w, *(f"{v[r]:.1f}" if r in v else "–" for r in runtimes)] for w, v in results["memory"].items()]
        yield "memory", "Peak memory in a heap of 64 MiB", "", memory_chart(results["memory"]), table(["MiB", *runtimes], rows), None


def headlines(results):
    """For each comparison: the mean speed, what it is about, and how many tests are as fast."""
    for a, b, ours, theirs in bench.comparisons(results):
        speeds = [r for g in results["groups"] for t in g["tests"] if (r := bench.speed(t, a, b)) is not None]
        if speeds:
            good = sum(not is_slower(r) for r in speeds)
            yield number(bench.mean(speeds)), f"{ours}: speed relative to {theirs}", f"{good} of {len(speeds)} tests as fast or faster" + (
                f"; {number(first)} in the first runs, with the warm-up" if (first := bench.first_runs(results, a, b)) else "")
        ratios = [r for g in results["groups"] for t in g["tests"] if (r := bench.speed(t, a, b, "mib")) is not None]
        if ratios:
            good = sum(not is_slower(r) for r in ratios)
            yield bench.less_memory(bench.mean(ratios)), f"{ours}: peak memory compared with {theirs}", f"less, or at most 10 % more, in {good} of {len(ratios)} tests"


def commit_of(results):
    """As a part of a file name."""
    found = re.match(r"commit (\w+)( with uncommitted changes)?", results["setup"].get("JVMCraft", ""))
    return found[1] + ("-changed" if found[2] else "") if found else "unknown"


def keep_old(directory, results):
    """Move the page and the numbers of another run to the history."""
    old, page, history = directory / "results.json", directory / "index.html", directory / "history"
    if not old.exists():
        return
    before = json.loads(old.read_text(encoding="utf-8"))
    if before["groups"] == results["groups"]:
        return
    history.mkdir(exist_ok=True)
    name = f"{before['date']}-{commit_of(before)}"
    count = 1
    while (history / f"{name}.json").exists():
        count += 1
        name = f"{before['date']}-{commit_of(before)}-{count}"
    old.rename(history / f"{name}.json")
    if page.exists():
        page.rename(history / f"{name}.html")


def earlier(directory):
    """The headlines of the reports in the history, the latest first."""
    reports = [(file.stem, json.loads(file.read_text(encoding="utf-8"))) for file in (directory / "history").glob("*.json")]
    for name, results in sorted(reports, key=lambda r: (r[1]["date"], r[1].get("time", ""), r[0]), reverse=True):
        yield name, [f"{value} {what}" for value, what, _ in headlines(results)]


PAGE = """<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>JVMCraft benchmarks</title><style>
:root { color-scheme: light dark; LIGHT }
@media (prefers-color-scheme: dark) { :root { DARK } }
body { margin: 0; background: var(--page); color: var(--ink); font: 15px/1.5 FONT; }
main { max-width: 912px; margin: 0 auto; padding: 32px 16px 64px; }
h1 { font-size: 26px; margin: 0; } h2 { font-size: 18px; margin: 40px 0 8px; } p { margin: 4px 0; color: var(--ink2); }
.tiles { display: flex; flex-wrap: wrap; gap: 12px; margin: 24px 0; }
.tile, .card { background: var(--surface); border: 1px solid var(--grid); border-radius: 8px; }
.tile { padding: 14px 18px; flex: 1 1 380px; } .tile b { display: block; font-size: 32px; line-height: 1.2; }
.card { margin: 16px 0; padding: 8px; } .card > div { overflow-x: auto; }
details.group { background: var(--surface); border: 1px solid var(--grid); border-radius: 8px; margin: 8px 0; } details.group > summary { padding: 6px 0; color: var(--ink); }
details.group .card { border: 0; margin: 0; padding: 0; }
details { padding: 4px 8px; } summary { cursor: pointer; color: var(--ink2); }
table { border-collapse: collapse; margin: 8px 0; font-size: 13px; font-variant-numeric: tabular-nums; }
th, td { padding: 4px 12px 4px 0; text-align: right; border-bottom: 1px solid var(--grid); } th:first-child, td:first-child { text-align: left; }
th { color: var(--ink2); font-weight: 500; vertical-align: bottom; }
dl { display: grid; grid-template-columns: max-content 1fr; gap: 4px 16px; font-size: 13px; } dt { color: var(--ink2); } dd { margin: 0; overflow-wrap: anywhere; }
.hit { outline: none; } .hit:hover, .hit:focus-visible { fill: var(--ink); fill-opacity: .06; }
#tip { position: fixed; display: none; pointer-events: none; background: var(--surface); border: 1px solid var(--base); border-radius: 6px;
  padding: 6px 10px; font-size: 13px; max-width: 320px; box-shadow: 0 2px 8px rgb(0 0 0 / .15); } #tip b { display: block; } #tip span { color: var(--ink2); }
CHART</style></head><body><main>
BODY
</main><div id="tip" role="status"><b></b><span></span></div><script>
const tip = document.getElementById("tip");
function show(mark, x, y) {
  tip.children[0].textContent = mark.dataset.value; tip.children[1].textContent = mark.dataset.label;
  tip.style.display = "block";
  tip.style.left = Math.min(x + 14, innerWidth - tip.offsetWidth - 8) + "px";
  tip.style.top = Math.max(8, Math.min(y + 14, innerHeight - tip.offsetHeight - 8)) + "px";
}
const hide = () => tip.style.display = "none";
for (const mark of document.querySelectorAll(".hit")) {
  mark.addEventListener("pointermove", e => show(mark, e.clientX, e.clientY));
  mark.addEventListener("pointerleave", hide);
  mark.addEventListener("focus", () => { const r = mark.getBoundingClientRect(); show(mark, r.left, r.bottom - 14); });
  mark.addEventListener("blur", hide);
}
</script></body></html>
"""


def remove_old_images(directory):
    """Those that an earlier report wrote, by its own list."""
    try:
        names = json.loads((directory / "results.json").read_text())["images"]
    except (OSError, ValueError, KeyError):
        return
    for name in names:
        (directory / "images" / Path(name).name).unlink(missing_ok=True)


def write(results, directory, png):
    """index.html, README.md, images/ and results.json. The path of the web page."""
    parts = list(sections(results))
    images = directory / "images"
    images.mkdir(parents=True, exist_ok=True)
    remove_old_images(directory)
    keep_old(directory, results)
    converter = shutil.which("rsvg-convert")
    if png and not converter:
        print("No PNG: rsvg-convert is not installed (librsvg)")
    written = []

    subtitle = f"{results['date']}. Speed relative to another JVM: 1.5× means that JVMCraft is 50 % faster. Means are geometric."
    body = [f"<h1>JVMCraft benchmarks</h1><p>{escape(subtitle)}</p>"]
    text = ["# JVMCraft benchmarks", subtitle]
    tiles = list(headlines(results))
    if tiles:
        body.append('<div class="tiles">' + "".join(
            f'<div class="tile">{escape(what)}<b>{value}</b><p>{escape(count)}</p></div>' for value, what, count in tiles) + "</div>")
        text.append("\n".join(f"- **{value}** {what}: {count}" for value, what, count in tiles))
    if results["failures"]:
        body.append("<h2>Failed</h2><ul>" + "".join(f"<li>{escape(f)}</li>" for f in results["failures"]) + "</ul>")
        text.append("**Failed**\n\n" + "\n".join(f"- {f}" for f in results["failures"]))

    open_group = None
    def fold(summary):
        """Close the group that is open, unless it goes on, and open the next."""
        nonlocal open_group
        if summary == open_group:
            return
        if open_group:
            body.append("</details>")
            text.append("</details>")
        elif "<h2>Tests of each group</h2>" not in body:
            body.append("<h2>Tests of each group</h2>")
            text.append("## Tests of each group")
        if summary:
            line = f"<b>{escape(summary[0])}</b>" + (f": {escape(summary[1])}" if summary[1] else "")
            body.append(f'<details class="group"><summary>{line}</summary>')
            text.append(f"<details><summary>{line}</summary>")
        open_group = summary

    for name, title, note, chart, (html, markdown), summary in parts:
        fold(summary)
        # A chart has its title and note in it.
        heading = "" if chart or summary else f"<h2>{escape(title)}</h2>"
        body.append(f'{heading}<div class="card"><div>{chart.render() if chart else ""}</div>'
                    f"<details{'' if chart else ' open'}><summary>Numbers</summary><div style=\"overflow-x:auto\">{html}</div></details></div>")
        if not summary:
            text.append(f"## {title}")
        if note and not chart:
            text.append(note + ".")
        if chart:
            for suffix, colors in (("", LIGHT), ("-dark", DARK)):
                (images / f"{name}{suffix}.svg").write_text(chart.render(colors), encoding="utf-8")
                written.append(f"{name}{suffix}.svg")
            if png and converter:
                subprocess.run([converter, "--zoom", "2", "-o", images / f"{name}.png", images / f"{name}.svg"], check=True)
                written.append(f"{name}.png")
            text.append(f'<picture><source media="(prefers-color-scheme: dark)" srcset="images/{name}-dark.svg">'
                        f'<img alt="{escape(title)}: the numbers are in the table below" src="images/{name}.svg"></picture>')
        text.append(f"<details><summary>Numbers</summary>\n\n{markdown}\n\n</details>")

    fold(None)

    setup = results["setup"]
    body.append("<h2>What ran</h2><dl>" + "".join(f"<dt>{escape(k)}</dt><dd>{escape(v)}</dd>" for k, v in setup.items()) + "</dl>")
    text.append("## What ran\n\n" + table(["", ""], [[k, f"`{v}`"] for k, v in setup.items()])[1].replace("---:", "---"))
    if history := list(earlier(directory)):
        body.append("<h2>Earlier reports</h2><ul>" + "".join(f'<li><a href="history/{name}.html">{name}</a>: {escape("; ".join(lines))}</li>' for name, lines in history) + "</ul>")
        text.append("## Earlier reports\n\n" + "\n".join(f"- [{name}](history/{name}.json): {'; '.join(lines)}" for name, lines in history))
    text.append("Made by `benchmarks/bench.py`.")

    page = PAGE.replace("FONT", FONT, 1).replace("CHART", css(None), 1)
    for word, colors in (("LIGHT", LIGHT), ("DARK", DARK)):
        page = page.replace(word, " ".join(f"--{k}: {v};" for k, v in colors.items()), 1)
    (directory / "index.html").write_text(page.replace("BODY", "\n".join(body), 1), encoding="utf-8")
    (directory / "README.md").write_text("\n\n".join(text) + "\n", encoding="utf-8")
    (directory / "results.json").write_text(json.dumps({**results, "images": written}, indent=1), encoding="utf-8")
    return directory / "index.html"
