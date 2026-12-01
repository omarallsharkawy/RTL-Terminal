<div align="center">

<img src="docs/assets/twitty-logo.png" alt="Twitty logo" width="112">

# Twitty

**Native GPU-rendered terminal emulator with Arabic and bidirectional text support.**

Twitty is written in Rust (`wgpu`, `cosmic-text`, `alacritty_terminal`). Arabic letters join properly with harakat, right-to-left text aligns inside its container, and English words, commit hashes, and numbers stay intact inside Arabic lines. The terminal grid stays logical, so shells and TUI apps never see modified bytes.

[![Build](https://github.com/omarallsharkawy/RTL-Terminal/actions/workflows/build.yml/badge.svg)](https://github.com/omarallsharkawy/RTL-Terminal/actions/workflows/build.yml)
&nbsp;·&nbsp; Rust · wgpu · cosmic-text · alacritty_terminal · AGPL-3.0-or-later

</div>

## Screenshots

> Release screenshots live in [`docs/screenshots/`](docs/screenshots/README.md).

| Twitty Dark | Twitty Light |
| --- | --- |
| ![Twitty Dark workspace with Arabic output, command blocks, and sidebar](docs/screenshots/twitty-dark.png) | ![Twitty Light workspace with theme-derived chrome](docs/screenshots/twitty-light.png) |

| Arabic UI & mixed RTL text | Git review panel & command composer |
| --- | --- |
| ![Arabic UI layout with right-to-left mixed text and box-drawn tables](docs/screenshots/arabic-rtl.png) | ![Side-by-side Git code review panel and multi-line command composer](docs/screenshots/review-and-composer.png) |

## What's new in 4.2.0

Compared to 4.1.0, this release focuses on bidirectional layout inside modern TUIs, terminal protocol support, and direct AI/composer controls:

- **Container-bounded Arabic alignment (`rtl_align`)**: Arabic-first lines now right-align automatically inside their own horizontal container (full terminal rows, bordered TUI boxes like OpenCode, or sidebars) without bleeding across panels or breaking multi-column tables. Neutral prompts (`>`, `❯`, `~ ❯`) move with Arabic lines and mirror via Unicode BiDi, while English-led lines stay on the left. Choose between `Auto`, `Primary only`, and `Left` in **Settings → Appearance**.
- **Mixed Arabic/English cursor and space fixes**: Pressing Space after an embedded English word inside an Arabic sentence (for example `تمام ineeed `) now keeps the space and cursor on the left of the English word instead of walking right over the Arabic text. Also fixed Space input freezing the caret inside the Agent panel editor.
- **Direct Agent, Provider, and Model pickers**: Clicking the provider/CLI pill in the Agent panel, the model pill in the Composer, or right-clicking the top-bar agent pill opens a menu listing all local CLIs (`codex`, `claude`, `opencode`, `gemini`, `agy`), direct API providers (`Claude`, `OpenAI`, `Gemini`, `Ollama`), model presets, and a shortcut to **Settings → AI**.
- **Composer mode switcher**: The multi-line Composer (`Ctrl+Shift+Space`) now includes a direct mode pill (`Shell`, `AI command`, `Ask agent`) alongside the model picker.
- **Kitty Graphics Protocol & modern VT modes**: Added inline image rendering over the Kitty Graphics Protocol (PNG, RGBA, RGB, chunked transfers, GPU textured-quad pipeline), Mode `2027` emoji grapheme coalescing (ZWJ sequences, skin tones, country flags), Mode `2031` dynamic light/dark theme reporting, explicit BiDi (`CSI 8 h/l`), `OSC 9;4` progress reporting, and SGR 58 colored undercurl/dotted/dashed underlines.
- **Quality of life & core architecture**: Added OpenType font ligatures (`font_ligatures`), configurable scrollback (`scrollback_lines`, 1,000 to 100,000 lines), Arabic-folding single-pane search (`Ctrl+Shift+F`), drag-and-drop file path pasting, draggable Review panel width (`review_panel_width`), collapsible side panels (right-click sidebar toggle), 14 local MCP tools (`twitty mcp`), and full isolation of `alacritty_terminal` inside `twitty-core`.

See [`CHANGELOG.md`](CHANGELOG.md) for the full list of changes and bug fixes.

## Features

**Arabic and bidirectional text**
- Contextual Arabic shaping with harakat (تشكيل) attached to their base letters, plus an embedded Noto Naskh Arabic fallback when no system Arabic font is available.
- Automatic first-strong direction with container-bounded right-alignment (`auto`, `primary`, or `left`). Arabic lines align cleanly inside boxes, chat bubbles, and sidebars while tables and status bars stay pinned to their columns.
- Latin words, commit hashes, and numbers inside Arabic stay whole and in order (`7abaf40`, `v4.2.0`, `2026`). Selection, cell backgrounds, underlines, and caret placement follow the drawn glyphs.
- Input methods (`fcitx5`, `ibus`, Windows IME) compose inline at the cursor with caret-anchored candidate popups.

**Terminal protocols and rendering**
- Full ANSI and 24-bit color, pixel-exact box drawing and block elements, SGR 58 underline colors, wavy undercurl, dotted/dashed underlines, and optional OpenType programming ligatures (`font_ligatures`).
- Kitty Graphics Protocol inline images rendered via `wgpu` with per-pane clipping and bounded per-pane memory.
- Emoji grapheme coalescing (Mode `2027` for ZWJ chains, skin tone modifiers, and flags), dynamic theme polarity notifications (Mode `2031`), explicit BiDi control (`CSI 8 h/l`), Kitty keyboard protocol, and `OSC 9;4` progress reporting.
- Clickable OSC 8 and plain URLs (`Ctrl+Click`) with target preview and safe `file://` handling, Trojan Source bidi stripping, HiDPI scaling, and software GPU fallback.

**Workspaces, sidebar, and navigation**
- Vertical workspace sidebar (`right`, `left`, or `hidden`) showing each tab's title, working directory, Git branch, listening TCP ports, running/exit/agent state, accent color tag, unread count, and latest message. Drag tabs to reorder, or hide side panels at once by right-clicking the sidebar button.
- Tabs and split panes with zoom (`Ctrl+Shift+Z`), focus flash (`Ctrl+Shift+H`), tab rename (`Ctrl+Shift+N`), close other panes (`Ctrl+Shift+K`), reopen closed tab (`Ctrl+Shift+Alt+T`), and session restore.
- Bilingual English/Arabic command palette (`Ctrl+Shift+P`), project switcher (`Ctrl+Shift+L`), named split layouts, opt-in broadcast input, parameterized custom workflows (`.twitty/commands.json` with SHA-256 trust), Arabic-folding scrollback search (`Ctrl+Shift+F`), and cross-pane search (`Ctrl+Shift+G`).
- Desktop notifications (`notify-send`), notification history (`Ctrl+Shift+I`), unread jumps (`Ctrl+Shift+J` / `Ctrl+Shift+U`), and drag-and-drop file path insertion.

**Command blocks and multi-line composer**
- Automatic bash, zsh, and fish shell integration emitting OSC 133 command marks and OSC 7 working directories.
- Rounded command block cards on the main screen with status strips, keyboard navigation (`Ctrl+Shift+Up`/`Down`), bookmarks, Markdown copy, output copy (`Ctrl+Shift+Y`), and a hover toolbar.
- Multi-line Arabic-aware command composer (`Ctrl+Shift+Space`) with `Shell` / `AI command` / `Ask agent` modes, model picker, command history, completions, inline ghost suggestions, syntax highlighting, and pre-run lint marks.

**Built-in Agent panel, AI, and Git review**
- Docked Agent panel supporting local coding CLIs (`codex`, `claude`, `opencode`, `gemini`, `agy`) and direct API providers (Claude, OpenAI, Gemini, Ollama) with OS keyring storage, interactive provider/model menus, command/patch approval cards, and project memory.
- Built-in AI helpers in the composer and failed command blocks (**Explain error** / **Suggest a fix**) with one-time consent and review before running.
- Zero-edit hook wrappers for Claude Code (`claude_hooks`) and `agy` reporting per-pane status and notifications over the control socket, plus a local MCP server (`twitty mcp`) exposing 14 pane and workspace tools.
- Resizable side-by-side Git code review panel (`Ctrl+Shift+R`) for uncommitted changes and untracked files, with hunk staging/unstaging (`Shift+S` / `Shift+U`), Arabic-shaped diffs, and line comments pasted into the tab's coding agent.

**Themes, settings, SSH, and control socket**
- Ten built-in themes (**Twitty Dark**, **Twitty Light**, `tokyo-night`, `catppuccin-mocha`, `gruvbox-dark`, `dracula`, `nord`, `one-dark`, `solarized-dark`, `github-light`) plus per-color overrides, unified window opacity, bundled Inter and IBM Plex Sans Arabic UI fonts, and an in-app bilingual Settings screen (`Ctrl+,`).
- Persistent Linux SSH tabs (`twitty ssh` and `Ctrl+Shift+S` connect palette) backed by `twitty-remote` with automatic upload, reconnect, UTF-8/ANSI-aligned 256 KiB replay, and session restore.
- Private Unix control socket (`twitty ctl`) with cmux v2 JSON-RPC and v1 hook compatibility.

## Install

### Linux

Works on Wayland and X11. Every release includes `SHA256SUMS.txt`.

**Arch Linux (AUR):**

```bash
yay -S twitty-bin    # prebuilt release binaries
# or build from source:
yay -S twitty-git
```

**AppImage (portable, no install required):**

Download `twitty-<version>-linux-x86_64.AppImage` from the [latest release](https://github.com/omarallsharkawy/RTL-Terminal/releases/latest), make it executable, and run it:

```bash
chmod +x twitty-*-linux-x86_64.AppImage
./twitty-*-linux-x86_64.AppImage
```

Host Vulkan/OpenGL drivers are used directly (no GPU drivers are bundled), and `twitty-remote` is included alongside `twitty` for persistent SSH tabs.

**Release tarball (with desktop entry and icons):**

Download `twitty-<version>-linux-x86_64.tar.gz` from the [latest release](https://github.com/omarallsharkawy/RTL-Terminal/releases/latest), then:

```bash
tar -xzf twitty-*-linux-x86_64.tar.gz
cd twitty-*-linux-x86_64
./install.sh                  # installs to ~/.local (binaries, .desktop, icons, metainfo)
# or system-wide:
sudo ./install.sh --system    # installs to /usr/local
```

### Windows

Download `twitty-<version>-windows-x86_64.zip` from the [latest release](https://github.com/omarallsharkawy/RTL-Terminal/releases/latest), extract it, and run `twitty.exe`. Every release includes `SHA256SUMS.txt`. Builds are not code-signed yet, so SmartScreen may warn about an unknown publisher.

### From source

Requires [Rust](https://rustup.rs/) (stable, MSRV 1.90).

```bash
git clone https://github.com/omarallsharkawy/RTL-Terminal.git
cd RTL-Terminal
cargo build --release
./target/release/twitty
```

## Usage

### Shortcuts

| Action | Keys (default) |
| --- | --- |
| Command palette (`palette.open`) | Ctrl+Shift+P |
| Compose command (`composer.open`) | Ctrl+Shift+Space |
| Settings (`settings.open`) | Ctrl+, |
| Copy selection (`edit.copy`) | Release mouse, or Ctrl+Shift+C |
| Paste (`edit.paste`) | Ctrl+Shift+V, or middle-click |
| Search scrollback (`search.open`) | Ctrl+Shift+F (Arabic tashkeel/variant folding; Enter = older, Shift+Enter = newer, Esc closes) |
| Search all terminals (`search.all`) | Ctrl+Shift+G (2+ characters, Arabic-aware; Enter jumps to match, Esc closes) |
| Select word / line | Double-click / triple-click |
| Select inside vim, OpenCode, Claude Code, etc. | Hold Shift while dragging |
| Zoom in / out / reset (`zoom.in`, `zoom.out`, `zoom.reset`) | Ctrl+= / Ctrl+- / Ctrl+0, or Ctrl+wheel |
| Background transparency | Ctrl+Shift+wheel |
| Open a link (OSC 8 or plain URL) | Ctrl+Click |
| New tab / close pane (`tab.new`, `pane.close`) | Ctrl+Shift+T / Ctrl+Shift+W |
| Reopen last closed tab (`tab.reopen`) | Ctrl+Shift+Alt+T |
| Switch to tab 1–9 | Ctrl+Shift+1 … Ctrl+Shift+9 |
| Rename tab (`tab.rename`) | Ctrl+Shift+N |
| Next / previous tab (`tab.next`, `tab.prev`) | Ctrl+Tab / Ctrl+Shift+Tab, or Ctrl+PageDown / Ctrl+PageUp |
| Move tab left / right (`tab.move-left`, `tab.move-right`) | Ctrl+Shift+PageUp / Ctrl+Shift+PageDown |
| Open project switcher (`project.open`) | Ctrl+Shift+L (Enter: tab or switch, Alt+Enter: split) |
| Connect over SSH (`ssh.connect`) | Ctrl+Shift+S (Enter: tab, Alt+Enter: split) |
| Split right / split down (`split.right`, `split.down`) | Ctrl+Shift+E / Ctrl+Shift+O |
| Toggle pane zoom (`pane.zoom`) | Ctrl+Shift+Z |
| Close other panes in tab (`pane.close-others`) | Ctrl+Shift+K |
| Flash focused pane outline (`pane.flash`) | Ctrl+Shift+H |
| Focus adjacent pane (`focus.*`) | Alt+Arrow keys, or click the pane |
| Jump to newest / next unread (`notifications.jump-unread`, `attention.next`) | Ctrl+Shift+J / Ctrl+Shift+U |
| Resize split or side panel | Drag the divider or panel edge |
| Toggle workspace sidebar (`sidebar.toggle`) | Ctrl+Shift+B (right-click toolbar button to hide all side panels) |
| Open notification list (`notifications.list`) | Ctrl+Shift+I |
| Previous / next command block (`block.prev`, `block.next`) | Ctrl+Shift+Up / Ctrl+Shift+Down |
| Copy command block output (`block.copy-output`) | Ctrl+Shift+Y |
| Ask a coding agent (`agent.ask`) | Ctrl+Shift+A |
| Review Git changes (`review.toggle`) | Ctrl+Shift+R |

All shortcuts can be remapped or unbound in `config.json` under `"keybindings"`, or edited live in **Settings → Keys** (`Ctrl+,`). With a single pane, `Alt+Arrow` passes through to the shell; with a single tab, `Ctrl+Tab` and `Ctrl+PageUp`/`PageDown` pass through as well.

### Configuration

Config lives at `~/.config/twitty/config.json` (`%APPDATA%\twitty\config.json` on Windows). Every key is optional:

```json
{
  "font_size": 14.5,
  "background_opacity": 0.78,
  "cursor_style": "beam",
  "rtl_align": "auto",
  "font_ligatures": false,
  "scrollback_lines": 10000
}
```

| Key | Values |
| --- | --- |
| `font_size` | `8` to `48` |
| `font_family` | Terminal monospace font, e.g. `JetBrains Mono`. Falls back to system monospace and embedded Noto Naskh Arabic. |
| `font_ligatures` | `false` (default) or `true` to enable OpenType ligatures (`->`, `!=`, `===`) on LTR runs. |
| `rtl_align` | `"auto"` (default, right-aligns Arabic-first rows inside their container), `"primary"` (primary screen only, leaves alternate-screen TUIs left-aligned), or `"left"`. |
| `scrollback_lines` | Scrollback history per pane: `1000` to `100000` (default `10000`). |
| `ui_font_family` | Proportional UI font. Defaults to bundled Inter (Latin) and IBM Plex Sans Arabic (Arabic). |
| `ui_language` | `"auto"` (default, follows system locale), `"en"`, or `"ar"`. |
| `ui_accent` | Chrome accent in `#rgb` or `#rrggbb`. Defaults to the theme cursor color. |
| `top_bar`, `pane_headers` | Both default to `true`. Set to `false` to hide. |
| `reduce_motion` | `false` (default). Set to `true` to disable chrome animations and cursor blink. |
| `block_cards` | `true` (default) renders OSC 133 command blocks as rounded cards with a hover toolbar. Set to `false` for thin gutter markers. |
| `background_opacity` | `0.2` to `1.0` |
| `cursor_style` | `"block"`, `"beam"`, or `"underline"`. Programs that set their own shape still win. |
| `cursor_blink` | `true` (default) or `false`. Stays solid while typing or unfocused. |
| `sidebar` | `"right"` (default), `"left"`, or `"hidden"`. |
| `sidebar_width` | Sidebar width in logical pixels (default `180`, clamped `140`–`480`). |
| `review_panel_width` | Optional saved width of the resizable Git review panel in logical pixels. |
| `desktop_notifications` | `true` (default) sends desktop notifications via `notify-send` for unfocused panes. |
| `composer` | `"off"`, `"on-demand"` (default, `Ctrl+Shift+Space`), or `"always"`. |
| `shell_integration` | `true` (default) loads bash/zsh/fish integration for OSC 133 blocks and OSC 7 cwd. |
| `record_history` | `true` (default) stores redacted shell-integration command history in SQLite. Commands starting with a space are skipped. |
| `restore_session` | `true` (default) restores tabs, splits, directories, titles, and SSH sessions on launch. |
| `agent_command` | Default CLI for Agent actions (e.g. `"codex"`, `"claude"`, `"opencode"`, `"gemini"`, `"agy"`). |
| `ai` | `true` (default) enables built-in AI helpers in the composer and failed blocks. |
| `ai_agent` | Optional CLI override for built-in AI helpers. Falls back to `agent_command`, then `PATH`. |
| `ai_timeout_secs` | Timeout in seconds for non-interactive AI requests (default `60`, clamped `5`–`300`). |
| `project_roots` | Directories scanned for git repositories in the project switcher (default `["~/Projects", "~/src", "~/code"]`). |
| `commands` | Global custom workflow commands shown in the command palette. |
| `keybindings` | Map of command IDs to a chord string, chord array, or `null` / `""` to unbind. |
| `control_socket` | `true` (default) listens on a private Unix socket (`0600` in a `0700` dir) for `twitty ctl`, `twitty mcp`, and hooks. |
| `cmux_compat` | `true` (default) sets `CMUX_SOCKET_PATH`, `CMUX_WORKSPACE_ID`, and `CMUX_SURFACE_ID`. |
| `claude_hooks` | `true` (default) installs private `claude` and `agy` hook wrappers on `PATH` inside Twitty shells. |
| `theme`, `colors` | Built-in theme name and optional per-color overrides. |

Zoom, opacity, and panel width changes are saved on exit. Unrecognized keys in `config.json` are preserved.

#### Themes

Set `theme` to any built-in name (case-insensitive; spaces or underscores work in place of dashes):

`twitty-dark` (default), `twitty-light`, `tokyo-night`, `catppuccin-mocha`, `gruvbox-dark`, `dracula`, `nord`, `one-dark`, `solarized-dark`, `github-light`

Override individual colors with `colors` (`#rgb` or `#rrggbb`). `ansi` accepts up to 16 entries in standard palette order:

```json
{
  "theme": "dracula",
  "colors": {
    "background": "#000000",
    "cursor": "#ff79c6",
    "ansi": ["#21222c", "#ff5555"]
  }
}
```

#### Keybindings

Override or unbind built-in commands under `"keybindings"`, or edit them live in **Settings → Keys** (`Ctrl+,`):

```json
{
  "keybindings": {
    "tab.new": "Alt+T",
    "composer.open": ["Alt+Enter", "F6"],
    "pane.flash": null
  }
}
```

Shortcuts use physical key fallbacks so they keep working on Arabic and other non-Latin keyboard layouts. Plain typing chords without `Ctrl`/`Alt`/`Super` are rejected so normal input is never swallowed.

### Session restore

Closing the window writes tabs, split ratios, pane directories, titles, workspace colors, focus, and SSH identities to `$XDG_STATE_HOME/twitty/session.json` (`~/.local/state/twitty/session.json` on Unix, `%LOCALAPPDATA%\twitty\session.json` on Windows). No scrollback, commands, or environment variables are saved. Closing the last pane clears the saved session. Set `"restore_session": false` to disable.

### Persistent SSH tabs

Run `twitty ssh user@host --name work` on Linux, or open the SSH connect palette with `Ctrl+Shift+S`. From inside a Twitty shell (`TWITTY_SOCKET` set), it adds a tab to the active window.

Keep `twitty-remote` next to `twitty`. Twitty verifies and uploads it over OpenSSH to compatible Linux hosts. Remote shells survive dropped connections and replay up to 256 KiB (aligned on UTF-8 and ANSI escape boundaries) on reattach. On the remote host, run `~/.cache/twitty/bin/twitty-remote-<version> list` or `kill <name>` to manage sessions.

### Custom commands (workflows)

Add custom commands globally under `"commands"` in `config.json`, or per repository in `.twitty/commands.json`. Project files require one-time SHA-256 trust confirmation stored in `$XDG_STATE_HOME/twitty/trust.json`; modifying the file prompts again. Commands support `{{param}}` and `{{param:default}}` placeholders:

```json
{
  "commands": [
    {
      "name": "Run tests",
      "name_ar": "شغّل الاختبارات",
      "command": "cargo test {{filter:}}",
      "mode": "run",
      "cwd": ".",
      "description": "Run the Rust test suite"
    }
  ]
}
```

- `mode`: `"insert"` (default) pastes the command without a newline; `"run"` executes it in a split or tab.

### Control socket, cmux compatibility, and MCP

When `control_socket` is enabled, Twitty listens on `$XDG_RUNTIME_DIR/twitty/twitty-<pid>.sock` (`0600` inside a `0700` dir).

- **`twitty ctl`** and **cmux v2 JSON-RPC / v1 hooks**: Manage workspaces/tabs (`workspace.*`, `tab.*`), panes/surfaces (`pane.*`, `surface.*`), notifications (`notification.*`), sidebar visibility (`sidebar.*`), and trusted commands (`command.list`, `command.run`).
- **`twitty mcp`**: Runs a local stdio Model Context Protocol server over the control socket exposing 14 tools (`twitty_list_panes`, `twitty_read_pane`, `twitty_send_text`, `twitty_send_key`, `twitty_split_pane`, `twitty_focus_pane`, `twitty_close_pane`, `twitty_new_tab`, `twitty_set_status`, `twitty_notify`, `twitty_list_commands`, `twitty_run_command`, `twitty_list_workspaces`, `twitty_get_active_pane`).

| Variable | Meaning |
| --- | --- |
| `TWITTY_SOCKET` / `TWITTY_PANE_ID` | Control socket path and current pane ID |
| `CMUX_SOCKET_PATH` | Control socket path (when `cmux_compat` is enabled) |
| `CMUX_WORKSPACE_ID` | Stable ID of the pane's tab |
| `CMUX_SURFACE_ID` | Current pane ID |

### Git review panel

Press `Ctrl+Shift+R` to open the resizable side-by-side Git diff panel on the right (`git diff HEAD` plus untracked files). Drag its left edge to resize.

- Navigate with arrows or `j`/`k`, jump files with `n`/`p`, fold files with `Enter`, and stage or unstage hunks with `Shift+S` / `Shift+U`.
- Click a line number or press `c` to write a comment; pressing `Enter` pastes `path:line: comment (line: "…")` into the tab's coding agent without sending it.
- **Commit** pastes `git commit` into the focused pane without running it.

### Shell

On Linux and macOS Twitty launches `$SHELL` (falling back to `/bin/bash`; remote SSH helper sessions run `$SHELL -l`). On Windows it tries PowerShell 7 (`pwsh.exe`), Windows PowerShell, then `%COMSPEC%`. Override with `TWITTY_SHELL`:

```bash
TWITTY_SHELL="bash --norc" twitty
```

## How Arabic rendering works

A terminal grid is fixed-width cells; Arabic is cursive and right-to-left. Twitty keeps the grid logical and handles bidi only at draw time:

1. **Untouched terminal state.** `alacritty_terminal` (isolated inside `twitty-core`) parses the PTY stream into cells normally. Shells and TUIs never see altered bytes.
2. **Segment and container detection.** Each row splits at box-drawing characters, background region boundaries, and wide gaps. Under `rtl_align = "auto"`, standalone Arabic-first segments detect their enclosing container (full row, bordered box, tinted panel, or sidebar) and right-align inside those bounds without touching tables or adjacent panels.
3. **Full bidi shaping.** `cosmic-text` shapes Arabic joining and harakat, applies first-strong direction (`RLM` / `LRM`), isolates embedded Latin words and numbers with `LRI…PDI`, and keeps trailing spaces and punctuation attached to the active RTL phrase.
4. **Cell mapping.** Every shaped glyph maps back to its source cell byte offset so cursors, selections, backgrounds, underlines, and mouse clicks track what is drawn on screen.
5. **Grid-locked everything else.** Plain Latin text, icons, and coalesced emoji stay pinned to grid columns, box drawing renders as crisp GPU geometry, and Kitty graphics draw through a dedicated textured-quad pipeline.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

| Path | Responsibility |
| --- | --- |
| `crates/twitty-core/` | Terminal VT state (`alacritty_terminal` isolated behind `vt.rs`), PTY, shell integration, Kitty graphics parser, command blocks, secret redaction, layout math, colors, bidi, and CPU row shaping |
| `crates/twitty-style/` | Design tokens, card/panel spacing, and display metrics |
| `crates/twitty-render/` | Row cache, block card and cell quads (undercurl/SGR 58), SDF shapes, `wgpu` quad/shape/image pipelines, and `glyphon` text rendering |
| `crates/twitty-scene/` | CPU frame composition for panes, chrome, sidebar, composer, agent panel, review panel, settings, and overlays |
| `crates/twitty-ui/` | Window-free UI state: config, commands, key/mouse input, palette, settings, context menus, composer, review, sidebar, agent panel, workflows, and projects |
| `crates/twitty-ai/` | Local coding CLI and direct API providers (Claude, OpenAI, Gemini, Ollama), tool execution, journals, and prompt formatting |
| `crates/twitty-store/` | Local SQLite database (history, memory, workflow index with FTS5) and OS keyring secret store |
| `crates/twitty-control/` | Control socket protocol, `twitty ctl` CLI, cmux compatibility, Claude/`agy` hooks, and `twitty mcp` stdio server |
| `crates/twitty-remote/` | Headless Linux `twitty-remote` daemon for persistent SSH sessions |
| `src/` | `winit` application loop (`app/`), pane/workspace sessions (`session/`), GPU `Renderer` (`render/`), and binaries (`twitty`, `twitty-remote`) |

See [ARCHITECTURE.md](ARCHITECTURE.md), [docs/adr/](docs/adr/), and [CONTRIBUTING.md](CONTRIBUTING.md) for details.

CI runs `fmt`, `clippy`, and tests on Linux and Windows, checks MSRV (1.90) and dependency licenses, and builds Linux and Windows release artifacts when a `v*` tag is pushed.

## License

Twitty is licensed under the [GNU Affero General Public License v3.0 or later](LICENSE) (AGPL-3.0-or-later). Releases up to 3.0.0 were licensed under MIT OR Apache-2.0.

Twitty includes or adapts code from these projects (license copies in [`licenses/`](licenses/)):

- [cmux-gtk](https://github.com/douglas/cmux-gtk), AGPL-3.0-or-later ([`licenses/cmux-gtk.txt`](licenses/cmux-gtk.txt)), a Linux port of
- [cmux](https://github.com/manaflow-ai/cmux), GPL-3.0-or-later ([`licenses/cmux.txt`](licenses/cmux.txt)).
- [Warp](https://github.com/warpdotdev/warp), AGPL-3.0 with its UI framework under MIT ([`licenses/warp-AGPL.txt`](licenses/warp-AGPL.txt), [`licenses/warp-MIT.txt`](licenses/warp-MIT.txt)).

[`licenses/NOTICE.md`](licenses/NOTICE.md) lists which files derive from each project. Contributions submitted to Twitty are licensed under AGPL-3.0-or-later unless stated otherwise. The Twitty name and logo are not licensed for forks or derivative products.
