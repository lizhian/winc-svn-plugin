"""Virtualized file rows for the SVN window. Coordinates use Tk logical pixels."""
from pathlib import Path
import sys
import tkinter as tk
from tkinter import font
from svn_ui import text

MAC = sys.platform == "darwin"
MOD = "Command" if MAC else "Control"
DARK = dict(bg="#25292f", fg="#cfd4dd", sub="#9ca5b3", muted="#828c9a", edge="#535b67",
            hover="#30363f", selected="#354b64", accent="#85bcfb", plus="#65c4aa",
            minus="#ee8b88", warn="#e7b674", ink="#182736", field="#25292f", soft="#334050")
LIGHT = dict(bg="#f7f8fa", fg="#252b33", sub="#535f70", muted="#677384", edge="#a8b1bc",
             hover="#e9edf2", selected="#d5e7fb", accent="#2164aa", plus="#18765b",
             minus="#bd4647", warn="#965400", ink="#ffffff", field="#ffffff", soft="#dfebfa")


def fit(face, value, width, tail=False):
    if width <= 0:
        return ""
    if face.measure(value) <= width:
        return value
    low, high = 0, len(value)
    while low < high:
        mid = (low + high + 1) // 2
        part = value[-mid:] if tail else value[:mid]
        if face.measure(part + "…") <= width:
            low = mid
        else:
            high = mid - 1
    if not low:
        return ""
    return "…" + value[-low:] if tail else value[:low] + "…"


def rounded(c, x, y, right, bottom, radius, fill, outline="", width=1):
    r = radius
    c.create_polygon(x+r, y, right-r, y, right, y, right, y+r, right, bottom-r,
                     right, bottom, right-r, bottom, x+r, bottom, x, bottom,
                     x, bottom-r, x, y+r, x, y, smooth=True, splinesteps=12,
                     fill=fill, outline=outline, width=width)


class Tool(tk.Canvas):
    """Compact focusable toolbar or commit button, including keyboard activation."""
    def __init__(self, parent, ui, label, command, *, primary=False, icon=False):
        self.ui, self.label, self.command = ui, label, command
        self.primary, self.icon, self.enabled = primary, icon, True
        self.face = ui.icon if icon else ui.small
        s = ui.px
        super().__init__(parent, bg=parent["bg"], highlightthickness=0, bd=0,
                         width=s(30) if icon else self.face.measure(label) + s(23),
                         height=s(29), takefocus=1, cursor="hand2")
        self.hot = False
        self.bind("<Enter>", lambda e: self.hover(True))
        self.bind("<Leave>", lambda e: self.hover(False))
        for event in ("<FocusIn>", "<FocusOut>", "<Configure>"):
            self.bind(event, self.paint)
        for event in ("<ButtonRelease-1>", "<Return>", "<space>"):
            self.bind(event, self.activate)

    def activate(self, event):
        if self.enabled and (event.num != 1 or self.hot):
            self.command()
        return "break"

    def hover(self, hot):
        self.hot = hot
        self.paint()

    def enable(self, on):
        self.enabled = on
        self.configure(cursor="hand2" if on else "", takefocus=int(on))
        self.paint()

    def paint(self, event=None):
        self.delete("all")
        p, s = self.ui.p, self.ui.px
        w, h = self.winfo_width(), self.winfo_height()
        hot = self.enabled and self.hot
        fill = p["accent"] if self.primary and self.enabled else p["soft"]
        if self.icon:
            fill = p["hover"] if hot else self["bg"]
        elif hot:
            fill = p["selected"] if not self.primary else p["fg"]
        color = p["ink"] if self.primary else p["fg" if hot else "sub"]
        if not self.enabled:
            color = p["muted"]
        rounded(self, 1, 1, w-1, h-1, s(7), fill,
                p["accent"] if self.focus_get() == self else "")
        if not self.icon:
            self.create_text(w/2, h/2, text=self.label, font=self.face, fill=color)
            return
        x, y = w/2, h/2
        stroke = dict(fill=color, width=max(1.4, s(1)), capstyle="round", joinstyle="round")
        if self.label == "history":
            self.create_arc(x-s(6), y-s(6), x+s(6), y+s(6), start=165, extent=326,
                            style="arc", outline=color, width=stroke["width"])
            self.create_line(x-s(6), y-s(6), x-s(6), y-s(1), x-s(2), y-s(1), **stroke)
            self.create_line(x, y-s(3), x, y, x+s(3), y+s(2), **stroke)
        elif self.label == "refresh":
            self.create_arc(x-s(6), y-s(6), x+s(6), y+s(6), start=51, extent=319,
                            style="arc", outline=color, width=stroke["width"])
            self.create_line(x+s(6), y-s(7), x+s(6), y-s(3), x+s(2), y-s(3), **stroke)
        elif self.label == "fold":
            rounded(self, x-s(6), y-s(3), x+s(6), y+s(6), s(3), "", color, stroke["width"])
            self.create_line(x-s(4), y-s(6), x+s(4), y-s(6), **stroke)
            self.create_line(x-s(3), y+s(1), x+s(3), y+s(1), **stroke)
        else:
            for dx in (-5, 0, 5):
                self.create_oval(x+s(dx-1), y-s(1), x+s(dx+1), y+s(1), fill=color, outline="")


def glyph(name):
    ext = Path(name).suffix.lower()
    if ext in (".md", ".mdx"):
        return "#", "accent"
    if ext in (".sh", ".zsh", ".bat", ".ps1"):
        return ">_", "plus"
    if ext in (".json", ".yml", ".yaml", ".toml"):
        return "{}", "warn"
    if ext in (".xml", ".html", ".vue", ".jsx", ".tsx"):
        return "<>", "minus"
    if ext in (".png", ".jpg", ".jpeg", ".svg", ".webp"):
        return "▧", "plus"
    if ext in (".go", ".py", ".ts", ".js", ".rs", ".c", ".h", ".java", ".css", ".sql"):
        return {".java": "J", ".css": "#", ".sql": "DB"}.get(ext, ext[1:].upper()), (
            "warn" if ext in (".java", ".js", ".rs") else "accent")
    return "▤", "sub"


class FileList(tk.Canvas):
    def __init__(self, parent, ui):
        super().__init__(parent, bg=ui.p["bg"], bd=0, highlightthickness=0,
                         takefocus=1, width=1, height=1)
        self.ui, self.s, self.p = ui, ui.px, ui.p
        self.rh = max(self.s(27), ui.body.metrics("linespace") + self.s(6))
        self.items, self.groups, self.folded = [], {}, set()
        self.top, self.cursor, self.hot, self.anchor = 0, -1, -1, -1
        self.hot_action = None
        self.selected = set()
        self.delay = self.drag = None
        self.mark = font.Font(family=ui.body.actual("family"), size=-self.s(11), weight="bold")
        self.bind("<Configure>", self.paint)
        self.bind("<FocusIn>", self.paint)
        self.bind("<FocusOut>", self.paint)
        self.bind("<Motion>", self.motion)
        self.bind("<Leave>", lambda e: self.hover(-1))
        self.bind("<Button-1>", self.press)
        self.bind("<Double-Button-1>", lambda e: self.press(e, True))
        self.bind("<B1-Motion>", self.scroll_drag)
        self.bind("<ButtonRelease-1>", lambda e: setattr(self, "drag", None))
        self.bind("<Button-3>", self.context)
        if MAC:
            self.bind("<Button-2>", self.context)
            self.bind("<Control-Button-1>", self.context)
        self.bind("<MouseWheel>", self.wheel)
        self.bind("<Button-4>", lambda e: self.scroll(-3))
        self.bind("<Button-5>", lambda e: self.scroll(3))
        for key in ("Up", "Down", "Home", "End", "Prior", "Next", "Left", "Right",
                    "space", "Return", "Menu"):
            self.bind("<" + key + ">", self.key)
        self.bind("<Shift-F10>", self.context)
        self.bind(f"<{MOD}-a>", self.select_all)
        self.bind(f"<{MOD}-o>", self.open_current)

    @property
    def capacity(self):
        return max(1, self.winfo_height() // self.rh)

    def rebuild(self):
        old = self.items[self.cursor] if 0 <= self.cursor < len(self.items) else None
        self.groups = self.ui.data.groups()
        self.items = []
        for title, members in self.groups.items():
            self.items.append(title)
            if title not in self.folded:
                self.items.extend(members)
        self.selected.intersection_update(r.path for r in self.items if not isinstance(r, str))
        self.cursor = next((i for i, item in enumerate(self.items)
                            if getattr(item, "path", item) == getattr(old, "path", old)),
                           min(max(0, self.cursor), len(self.items)-1))
        self.anchor = self.cursor
        self.scroll(0)

    def scroll(self, delta):
        self.top = max(0, min(self.top + delta, len(self.items) - self.capacity))
        self.hot, self.hot_action = -1, None
        self.paint()

    def wheel(self, event):
        delta = event.delta if MAC else int(event.delta / 120) * 3
        self.scroll(-delta or (-1 if event.delta > 0 else 1))
        return "break"

    def scroll_drag(self, e):
        if self.drag is not None:
            self.scroll(round((e.y - self.drag) * len(self.items) / self.winfo_height()) - self.top)

    def actions(self, row):
        if isinstance(row, str) or row.path not in self.ui.data.files:
            return []
        result = []
        if self.ui.data.can_check(row):
            mark = ("−", text("action.unstage-selected")) if self.ui.checked(row) else (
                "+", text("action.stage-selected"))
            result.append((*mark, lambda: self.ui.toggle([row])))
        if row.code not in "D!":
            result.append(("↗", text("action.open-selected"), lambda: self.ui.open_file(row)))
        if row.code not in "?~ ":
            result.append(("↶", text("action.revert-selected"), lambda: self.ui.revert(row)))
        return result

    def hover(self, index, action=None):
        if (self.hot, self.hot_action) != (index, action):
            self.hot, self.hot_action = index, action
            if not self.ui.busy:
                title = "" if action is None else self.actions(self.items[index])[action][1]
                self.ui.status.configure(text=title)
            self.paint()

    def motion(self, e):
        i = self.top + e.y // self.rh
        slot = (self.winfo_width() - self.s(34) - e.x) // self.s(25)
        if 0 <= i < len(self.items):
            self.hover(i, slot if 0 <= slot < len(self.actions(self.items[i])) else None)
        else:
            self.hover(-1)
        self.configure(cursor="hand2" if self.hot >= 0 else "")

    def members(self, item):
        if isinstance(item, str):
            return self.groups[item]
        if item.path in self.selected and len(self.selected) > 1:
            return [r for r in self.ui.data.rows if r.path in self.selected]
        return [item]

    def select_all(self, event):
        self.selected = {r.path for r in self.items if not isinstance(r, str)}
        self.paint()
        return "break"

    def open_current(self, event):
        if self.cursor >= 0 and not isinstance(self.items[self.cursor], str):
            self.ui.open_file(self.items[self.cursor])
        return "break"

    def select(self, i, extend=False, extra=False):
        self.cursor = i
        item = self.items[i]
        if extend and self.anchor >= 0:
            a, b = sorted((self.anchor, i))
            self.selected = {r.path for r in self.items[a:b+1] if not isinstance(r, str)}
        else:
            self.anchor = i
            if not extra:
                self.selected.clear()
            if not isinstance(item, str):
                self.selected.symmetric_difference_update([item.path])
        self.paint()

    def fold(self, title):
        self.folded.symmetric_difference_update([title])
        self.rebuild()

    def press(self, event, double=False):
        self.focus_set()
        if self.delay is not None:
            self.after_cancel(self.delay)
            self.delay = None
        if event.x >= self.winfo_width() - self.s(10) and len(self.items) > self.capacity:
            self.drag = self.winfo_height() * self.capacity / len(self.items) / 2
            self.scroll_drag(event)
            return
        index = self.top + event.y // self.rh
        if index >= len(self.items):
            return
        item = self.items[index]
        self.cursor = index
        slot = (self.winfo_width() - self.s(34) - event.x) // self.s(25)
        if index == self.hot and slot == self.hot_action:
            if not double:
                self.actions(item)[slot][2]()
        elif self.s(17) <= event.x < self.s(42):
            if not double:
                self.ui.toggle(self.members(item))
        elif isinstance(item, str):
            if not double:
                self.fold(item)
        else:
            extend, extra = event.state & 1, event.state & (8 if MAC else 4)
            self.select(index, extend, extra)
            if not extend and not extra:
                if double:
                    self.ui.open_file(item)
                else:
                    self.delay = self.after(300, lambda: self.preview(item))

    def preview(self, item):
        self.delay = None
        self.ui.compare(item)

    def context(self, event):
        key = event.type == tk.EventType.KeyPress
        index = self.cursor if key else self.top + event.y // self.rh
        if not 0 <= index < len(self.items):
            return
        self.focus_set()
        item = self.items[index]
        if not isinstance(item, str) and item.path not in self.selected:
            self.select(index)
        self.ui.context(item, self.members(item),
                        self.winfo_rootx() + self.s(45) if key else event.x_root,
                        self.winfo_rooty() + (index-self.top+1)*self.rh if key else event.y_root)

    def key(self, event):
        if not self.items:
            return "break"
        key = event.keysym
        item = self.items[self.cursor]
        if key == "space":
            self.ui.toggle(self.members(item))
        elif key == "Menu":
            self.context(event)
        elif key in ("Return", "Left", "Right"):
            if isinstance(item, str):
                if key == "Return" or (key == "Right") == (item in self.folded):
                    self.fold(item)
            elif key == "Return":
                self.ui.compare(item)
        else:
            moves = {"Up": -1, "Down": 1, "Prior": -self.capacity, "Next": self.capacity,
                     "Home": -len(self.items), "End": len(self.items)}
            index = max(0, min(len(self.items)-1, self.cursor + moves[key]))
            self.select(index, event.state & 1)
            self.scroll(min(0, index - self.top) + max(0, index - self.top - self.capacity + 1))
        return "break"

    def check(self, y, state, enabled):
        s, p = self.s, self.p
        x, r = s(29), s(6)
        color = p["accent" if state else "edge"]
        if not enabled:
            color = p["hover"]
        rounded(self, x-r, y-r, x+r, y+r, s(3), color if state else "", color, s(1))
        if state == 1:
            self.create_line(x-s(3), y, x-s(1), y+s(2), x+s(4), y-s(3),
                             width=s(2), fill=p["ink"], joinstyle="round")
        elif state == 2:
            self.create_line(x-s(3), y, x+s(3), y, width=s(2), fill=p["ink"])

    def label(self, x, y, value, face, color="fg", anchor="w"):
        self.create_text(x, y, text=value, font=face, fill=self.p[color], anchor=anchor)

    def stats(self, right, y, values):
        for n, sign, color in [(values[1], "−", "minus"), (values[0], "+", "plus")]:
            if n:
                label = sign + str(n)
                self.label(right, y, label, self.ui.small, color, "e")
                right -= self.ui.small.measure(label) + self.s(8)
        return right

    def paint(self, event=None):
        self.delete("all")
        ui, p, s = self.ui, self.p, self.s
        w, h = self.winfo_width(), self.winfo_height()
        if not self.items:
            self.label(w/2, h/2, ui.empty, ui.body, "sub", "center")
            return
        for i in range(self.top, min(len(self.items), self.top+self.capacity+1)):
            item = self.items[i]
            top = (i-self.top) * self.rh
            y = top + self.rh // 2
            right = w - s(17)
            group = isinstance(item, str)
            picked = not group and item.path in self.selected
            if i == self.hot or picked:
                rounded(self, s(2), top, w-s(9), top+self.rh, s(5), p["selected" if picked else "hover"])
            if self.cursor == i and self.focus_get() == self:
                rounded(self, s(2), top+1, w-s(9), top+self.rh-1, s(5), "", p["accent"])
            if group:
                members = self.groups[item]
                if item in self.folded:
                    points = (7, -4, 11, 0, 7, 4)
                else:
                    points = (5, -2, 9, 2, 13, -2)
                self.create_line(*[s(z) + (y if j % 2 else 0) for j, z in enumerate(points)],
                                 fill=p["muted"], width=s(2), joinstyle="round")
                eligible = [r for r in members if ui.data.can_check(r)]
                checked = sum(ui.checked(r) for r in eligible)
                self.check(y, 0 if not checked else 1 if checked == len(eligible) else 2, bool(eligible))
                self.label(right, y, str(len(members)), ui.small, "muted", "e")
                right -= ui.small.measure(str(len(members))) + s(10)
                totals = [sum((ui.data.counts.get(r.path) or (0, 0))[k] for r in members) for k in (0, 1)]
                right = self.stats(right, y, totals)
                self.label(s(43), y, fit(ui.small, item, right-s(50)), ui.small, "sub")
                continue
            self.check(y, int(ui.checked(item)), ui.data.can_check(item))
            color = {"M": "accent", "C": "minus", "!": "warn", "D": "minus", "~": "warn"}
            self.label(right, y, item.code, ui.small, color.get(item.code, "plus"), "e")
            actions = self.actions(item) if self.hot == i else []
            if actions:
                for slot, (symbol, _, _) in enumerate(actions):
                    x = w-s(46)-slot*s(25)
                    if self.hot_action == slot:
                        rounded(self, x-s(10), y-s(10), x+s(10), y+s(10), s(5), p["selected"])
                    self.label(x, y, symbol, ui.icon, "fg" if self.hot_action == slot else "sub", "center")
                right = x-s(13)
            else:
                right = self.stats(right-s(22), y, ui.data.counts.get(item.path) or (0, 0))
            path = Path(item.path)
            symbol, color = ("▸", "sub") if item.path in ui.data.folders else glyph(path)
            self.label(s(52), y, symbol, self.mark, color, "center")
            name = (path.name or item.path) + ("/" if item.path in ui.data.folders else "")
            directory = str(path.parent) if path.parent != Path(".") else ""
            start = s(66)
            title = fit(ui.body, name, right-start-s(4))
            self.label(start, y, title, ui.body)
            start += ui.body.measure(title) + s(9)
            if directory:
                self.label(start, y, fit(ui.small, directory, right-start-s(4), True), ui.small, "muted")
        if len(self.items) > self.capacity:
            length = max(s(18), h*self.capacity/len(self.items))
            top = (h-length)*self.top/(len(self.items)-self.capacity)
            rounded(self, w-s(6), top, w-s(2), top+length, s(2), p["edge"])
