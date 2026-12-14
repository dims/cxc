#!/usr/bin/env python3
"""Turns the snapshots that record.py saved into the GIF of the README.

Usage: render.py TAKE.json OUT.gif [--frames DIR]

The script draws both panes with their colours, adds a title to each pane and a caption for each step,
and plays the take faster than it ran. It replaces the path of the demo folder and the name of the
machine, and it stops when a frame still shows the user, the machine or another session.
With --frames it also saves a few frames as PNG files, for a look before the GIF goes into the repository.

It needs Pillow, and the DejaVu and Noto fonts in the places where Ubuntu puts them.
"""
import getpass
import glob
import json
import os
import re
import socket
import sys

from PIL import Image, ImageDraw, ImageFont

COLS = 100
CW, CH, SIZE = 8, 17, 13
PAD, TITLE_H, INNER_X, INNER_Y, GAP, CAPTION_H = 14, 28, 8, 6, 12, 40
WIDTH = 2 * PAD + 2 * INNER_X + COLS * CW
# A take plays at a bit more than twice its speed. A pause is cut to MAX_MS, and the last frame stays for LAST_MS.
SPEED, MIN_GAP_MS, MAX_MS, LAST_MS = 0.45, 70, 1100, 7000

OUTER = (13, 17, 23)
PANE = (22, 27, 34)
BAR = (33, 38, 45)
FG = (201, 209, 217)
CAPTION_BG = (31, 111, 235)
CAPTION_FG = (255, 255, 255)
ANSI = [
    (72, 79, 88), (255, 123, 114), (63, 185, 80), (210, 153, 34), (88, 166, 255), (188, 140, 255), (57, 197, 207), (177, 186, 196),
    (110, 118, 129), (255, 161, 152), (86, 211, 100), (227, 179, 65), (121, 192, 255), (210, 168, 255), (86, 212, 221), (240, 246, 252),
]

CAPTIONS = {
    None: "Claude Code and Codex run in the same folder.",
    "type in Codex": "1. Ask Codex to register, so that other sessions can find it.",
    "registered": "1. Ask Codex to register, so that other sessions can find it.",
    "type in Claude Code": "2. Ask Claude Code to get a review from Codex.",
    "turn started in Codex": "3. The message starts a turn in Codex. Nobody typed in that window.",
    "Codex finished": "4. The answer from Codex arrives in Claude Code.",
    "Claude Code settled": "4. The answer from Codex arrives in Claude Code.",
}

DEJAVU = "/usr/share/fonts/truetype/dejavu/"
NOTO = "/usr/share/fonts/truetype/noto/"
REGULAR = [DEJAVU + "DejaVuSansMono.ttf", DEJAVU + "DejaVuSans.ttf", NOTO + "NotoSansSymbols2-Regular.ttf", NOTO + "NotoSansSymbols-Regular.ttf"]
BOLD = [DEJAVU + "DejaVuSansMono-Bold.ttf", DEJAVU + "DejaVuSans-Bold.ttf", NOTO + "NotoSansSymbols2-Regular.ttf", NOTO + "NotoSansSymbols-Bold.ttf"]
fonts = {False: [ImageFont.truetype(path, SIZE) for path in REGULAR], True: [ImageFont.truetype(path, SIZE) for path in BOLD]}
label_font = ImageFont.truetype(NOTO + "NotoSans-Bold.ttf", 13)
caption_font = ImageFont.truetype(NOTO + "NotoSans-Bold.ttf", 16)
# What each font draws for a character that it does not have.
missing = {id(font): bytes(font.getmask("\U0010fffe")) for group in fonts.values() for font in group}
glyph_font = {}


def font_for(ch, bold):
    """The first font of the list that has the character."""
    key = (ch, bold)
    if key not in glyph_font:
        group = fonts[bold]
        glyph_font[key] = next((font for font in group if bytes(font.getmask(ch)) != missing[id(font)]), group[0])
    return glyph_font[key]


def color256(n):
    if n < 16:
        return ANSI[n]
    if n < 232:
        n -= 16
        levels = [0, 95, 135, 175, 215, 255]
        return (levels[n // 36], levels[n // 6 % 6], levels[n % 6])
    gray = 8 + 10 * (n - 232)
    return (gray, gray, gray)


class Style:
    """The colours and the weight that the escape codes of a pane have set so far."""

    __slots__ = ("fg", "bg", "bold", "dim", "reverse", "underline")

    def __init__(self):
        self.fg = self.bg = None
        self.bold = self.dim = self.reverse = self.underline = False

    def copy(self):
        other = Style()
        for name in Style.__slots__:
            setattr(other, name, getattr(self, name))
        return other

    def apply(self, params):
        codes = [int(code) if code else 0 for code in re.split("[;:]", params)] if params else [0]
        i = 0
        while i < len(codes):
            code = codes[i]
            if code == 0:
                self.__init__()
            elif code == 1:
                self.bold = True
            elif code == 2:
                self.dim = True
            elif code == 4:
                self.underline = True
            elif code == 7:
                self.reverse = True
            elif code == 22:
                self.bold = self.dim = False
            elif code == 24:
                self.underline = False
            elif code == 27:
                self.reverse = False
            elif 30 <= code <= 37:
                self.fg = ANSI[code - 30]
            elif 90 <= code <= 97:
                self.fg = ANSI[code - 90 + 8]
            elif 40 <= code <= 47:
                self.bg = ANSI[code - 40]
            elif 100 <= code <= 107:
                self.bg = ANSI[code - 100 + 8]
            elif code == 39:
                self.fg = None
            elif code == 49:
                self.bg = None
            elif code in (38, 48) and i + 1 < len(codes):
                color = None
                if codes[i + 1] == 5 and i + 2 < len(codes):
                    color, i = color256(codes[i + 2]), i + 2
                elif codes[i + 1] == 2 and i + 4 < len(codes):
                    color, i = tuple(codes[i + 2:i + 5]), i + 4
                if code == 38:
                    self.fg = color
                else:
                    self.bg = color
            i += 1


TOKEN = re.compile(r"\x1b\[([0-9;:]*)m|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;:?]*[A-Za-z]|\x1b[()][A-Z0-9]")


def cells_of(text):
    """Each line of a snapshot as a list of (character, style)."""
    style, lines = Style(), []
    for line in text.split("\n"):
        cells, at = [], 0
        for match in TOKEN.finditer(line):
            cells += [(ch, style) for ch in line[at:match.start()]]
            at = match.end()
            if match.group(1) is not None:
                style = style.copy()
                style.apply(match.group(1))
        cells += [(ch, style) for ch in line[at:]]
        lines.append(cells)
    return lines


def redact(lines, swaps):
    """Replaces each old text by its new text. The new text takes the style of the first character of the old one."""
    for cells in lines:
        for old, new in swaps:
            while True:
                at = "".join(ch for ch, _ in cells).find(old)
                if at < 0:
                    break
                cells[at:at + len(old)] = [(ch, cells[at][1]) for ch in new]
    return lines


def blend(color, other, share):
    return tuple(round(a * share + b * (1 - share)) for a, b in zip(color, other))


# The parts of a cell that a block character fills, as (left, top, right, bottom) in shares of the cell.
BLOCKS = {
    "█": [(0, 0, 1, 1)], "▀": [(0, 0, 1, 0.5)], "▄": [(0, 0.5, 1, 1)], "▌": [(0, 0, 0.5, 1)], "▐": [(0.5, 0, 1, 1)],
    "▎": [(0, 0, 0.25, 1)], "▖": [(0, 0.5, 0.5, 1)], "▗": [(0.5, 0.5, 1, 1)], "▘": [(0, 0, 0.5, 0.5)],
    "▙": [(0, 0, 0.5, 1), (0.5, 0.5, 1, 1)], "▚": [(0, 0, 0.5, 0.5), (0.5, 0.5, 1, 1)], "▛": [(0, 0, 1, 0.5), (0, 0.5, 0.5, 1)],
    "▜": [(0, 0, 1, 0.5), (0.5, 0.5, 1, 1)], "▝": [(0.5, 0, 1, 0.5)], "▞": [(0.5, 0, 1, 0.5), (0, 0.5, 0.5, 1)],
    "▟": [(0.5, 0, 1, 1), (0, 0.5, 0.5, 1)],
}


def draw_pane(draw, lines, x0, y0, rows):
    for row, cells in enumerate(lines[:rows]):
        for col, (ch, style) in enumerate(cells[:COLS]):
            fg, bg = style.fg or FG, style.bg
            if style.reverse:
                fg, bg = bg or PANE, fg
            if style.dim:
                fg = blend(fg, bg or PANE, 0.6)
            x, y = x0 + col * CW, y0 + row * CH
            if bg:
                draw.rectangle([x, y, x + CW - 1, y + CH - 1], fill=bg)
            if ch in (" ", " "):
                continue
            if ch in BLOCKS:
                for left, top, right, bottom in BLOCKS[ch]:
                    box = [x + round(left * CW), y + round(top * CH), x + round(right * CW) - 1, y + round(bottom * CH) - 1]
                    draw.rectangle(box, fill=fg)
            elif ch == "─":
                draw.line([x, y + CH // 2, x + CW - 1, y + CH // 2], fill=fg)
            else:
                font = font_for(ch, style.bold)
                width = font.getlength(ch)
                draw.text((x + max(0, (CW - width) / 2), y + 1), ch, font=font, fill=fg)
            if style.underline:
                draw.line([x, y + CH - 2, x + CW - 1, y + CH - 2], fill=fg)


def window_height(rows):
    return TITLE_H + 2 * INNER_Y + rows * CH


def window(draw, y, height, label, dot):
    draw.rounded_rectangle([PAD, y, WIDTH - PAD - 1, y + height - 1], radius=8, fill=PANE)
    draw.rounded_rectangle([PAD, y, WIDTH - PAD - 1, y + TITLE_H - 1], radius=8, fill=BAR)
    draw.rectangle([PAD, y + TITLE_H - 9, WIDTH - PAD - 1, y + TITLE_H - 1], fill=BAR)
    draw.ellipse([PAD + 12, y + 9, PAD + 22, y + 19], fill=dot)
    draw.text((PAD + 32, y + 5), label, font=label_font, fill=(240, 246, 252))


def render(top, bottom, caption, rows):
    top_h, bottom_h = window_height(rows[0]), window_height(rows[1])
    image = Image.new("RGB", (WIDTH, PAD + top_h + GAP + bottom_h + GAP + CAPTION_H + PAD), OUTER)
    draw = ImageDraw.Draw(image)
    window(draw, PAD, top_h, "Claude Code session", (217, 119, 87))
    draw_pane(draw, top, PAD + INNER_X, PAD + TITLE_H + INNER_Y, rows[0])
    y = PAD + top_h + GAP
    window(draw, y, bottom_h, "Codex session", (86, 211, 100))
    draw_pane(draw, bottom, PAD + INNER_X, y + TITLE_H + INNER_Y, rows[1])
    y += bottom_h + GAP
    draw.rounded_rectangle([PAD, y, WIDTH - PAD - 1, y + CAPTION_H - 1], radius=8, fill=CAPTION_BG)
    draw.text((PAD + 14, y + 8), caption, font=caption_font, fill=CAPTION_FG)
    return image


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    source, out = sys.argv[1], sys.argv[2]
    png_dir = sys.argv[sys.argv.index("--frames") + 1] if "--frames" in sys.argv else None
    take = json.load(open(source))
    folder, entries = take["folder"], take["entries"]
    first = next(entry for entry in entries if "top" in entry)
    rows = [len(first[key].rstrip("\n").split("\n")) for key in ("top", "bottom")]

    host, user = socket.gethostname(), getpass.getuser()
    plans = [(f" · Claude {plan}", "") for plan in ("Enterprise", "Team", "Max", "Pro")]
    swaps = [(folder, "~/src/" + os.path.basename(folder)), (host + ":", ""), (" (from managed settings)", ""), *plans]

    # Nothing of the user, of the machine or of another session may be left in a frame.
    forbidden = {user, host, os.path.dirname(folder), "managed settings"}
    for path in glob.glob(os.path.expanduser("~/.claude/sessions/[0-9]*.json")):
        try:
            record = json.load(open(path))
        except (OSError, ValueError):
            continue
        if record.get("cwd") != folder:
            forbidden.update({record.get("name"), record.get("cwd")})

    states, caption = [], CAPTIONS[None]
    for entry in entries:
        if "mark" in entry:
            caption = CAPTIONS[entry["mark"]]
            if states:
                states.append((entry["t"], states[-1][1], states[-1][2], caption))
            continue
        top, bottom = (redact(cells_of(entry[key]), swaps) for key in ("top", "bottom"))
        plain = "\n".join("".join(ch for ch, _ in cells) for cells in top + bottom)
        found = sorted(word for word in forbidden if word and word in plain)
        if found:
            sys.exit(f"the frame at {entry['t']} seconds still shows: {found}")
        # The answer can show in Claude Code before Codex has ended its turn.
        if "Message from @" in "".join(ch for cells in top for ch, _ in cells):
            caption = CAPTIONS["Codex finished"]
        states.append((entry["t"], top, bottom, caption))

    # Play faster than the take ran, and merge frames that come too close together.
    frames, durations, held = [], [], 0.0
    for i, (t, top, bottom, caption) in enumerate(states):
        last = i == len(states) - 1
        held += LAST_MS if last else min((states[i + 1][0] - t) * 1000 * SPEED, MAX_MS)
        if held < MIN_GAP_MS and not last:
            continue
        frames.append(render(top, bottom, caption, rows))
        durations.append(round(held / 10) * 10)
        held = 0.0

    if png_dir:
        os.makedirs(png_dir, exist_ok=True)
        for share in (0, 0.12, 0.25, 0.4, 0.55, 0.7, 0.85, 1):
            index = round(share * (len(frames) - 1))
            frames[index].save(os.path.join(png_dir, f"frame-{index:03d}.png"))

    # One palette for all frames keeps the colours steady and the file small.
    picks = [frames[round(share * (len(frames) - 1))] for share in (0, 0.3, 0.6, 1)]
    height = frames[0].height
    sheet = Image.new("RGB", (WIDTH, height * len(picks)))
    for i, pick in enumerate(picks):
        sheet.paste(pick, (0, height * i))
    palette = sheet.quantize(colors=96, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE)
    indexed = [frame.quantize(palette=palette, dither=Image.Dither.NONE) for frame in frames]
    indexed[0].save(out, save_all=True, append_images=indexed[1:], duration=durations, loop=0, optimize=False, disposal=1)
    print(f"{len(frames)} frames, {sum(durations) / 1000:.1f} seconds, {WIDTH}x{height}, {os.path.getsize(out) / 1e6:.2f} MB, written to {out}")


main()
