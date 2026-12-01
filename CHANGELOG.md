# Changelog

## Unreleased

## 4.2.0 - 2026-12-01

### Arabic & Bidirectional Text

- **Container-bounded automatic Arabic right-alignment (`rtl_align`)**: Arabic-first rows now right-align inside their own horizontal container (full terminal rows, bordered TUI boxes like OpenCode, or sidebars) without crossing into adjacent panels or shifting multi-column tables. Neutral prompts (`>`, `❯`, `~ ❯`) move with Arabic lines and mirror naturally via Unicode BiDi; English-led lines and quoted Arabic filenames in English errors stay left-aligned.
- Added three alignment modes in **Settings → Appearance** (`rtl_align`): `Auto` (default, container-bounded across primary and alternate screens), `Primary only` (primary screen only, leaving `?1049h` TUIs at their grid coordinates), and `Left`.
- Fixed trailing spaces after an embedded English word inside an Arabic sentence (`تمام ineeed `) so the space and caret move left of the English word instead of walking rightward over the preceding Arabic word.
- Fixed Space key input inside the Agent panel editor (`draw_editor_box`) so trailing spaces after Arabic advance the caret cleanly, and added first-strong right-alignment inside both the Agent panel and Composer input boxes.
- Added Arabic folding (tashkeel, tatweel, alef/hamza, teh marbuta, alef maksura, presentation forms) to single-pane scrollback search (`Ctrl+Shift+F`).

### Terminal Protocols & Rendering

- **Kitty Graphics Protocol**: Pure safe-Rust APC parser (PNG, RGBA, RGB, chunked `m=1/0` transfers, query/transmit/put/delete, 32 MiB/pane cap) with a cached `wgpu` textured-quad pipeline and per-pane scissor clipping.
- **Next-Gen VT modes**: Added SIMD `memchr` escape scanning for Mode `2027` emoji grapheme coalescing (ZWJ sequences, skin tones, regional indicator flags), Mode `2031` dynamic light/dark theme reporting (`?996n` / `?2031h`), explicit BiDi control (`CSI 8 h/l`), and `OSC 9;4` progress reporting surfaced in pane status.
- **Text decorations & typography**: Added SGR 58 underline color support with wavy undercurl, dotted, and dashed underlines; added opt-in OpenType programming font ligatures (`font_ligatures`, live in **Settings → Appearance**); generalized software block cursor detection for explicit-RGB TUI cursors.
- Added configurable scrollback history (`scrollback_lines`, `1,000`–`100,000`, live in **Settings → Behaviour**) with null-safe `config.json` deserialization.
- Isolated `alacritty_terminal` strictly inside `twitty-core` via `twitty_core::vt`, removing it from the runtime dependencies of all other workspace crates.

### AI, Composer & MCP

- **Interactive Agent / Provider / Model pickers**: Clicking the Agent panel CLI/provider pill, the Composer model pill, or right-clicking the top-bar agent pill opens a native menu with all local CLIs (`codex`, `claude`, `opencode`, `gemini`, `agy`), direct API providers (`Claude`, `OpenAI`, `Gemini`, `Ollama`), curated model presets, and a direct link to **Settings → AI**.
- **Composer input mode toggle**: Added a clickable mode pill (`Shell`, `AI command`, `Ask agent`) in the Composer header (`Ctrl+Shift+Space`) so pressing Enter dispatches directly to the selected mode.
- Expanded `twitty mcp` to 14 local tools (adding `twitty_focus_pane`, `twitty_close_pane`, `twitty_new_tab`, `twitty_send_key`, and `twitty_set_status`).
- Added `start_line`/`end_line` slicing to Agent `read_file`, `glob`/`case_insensitive` filtering to Agent `search`, and recent journal history loading.
- Fixed Agent pane command startup race when opening a new split/tab (waits for `OSC 133 A` or 700 ms fallback with a 120 s watchdog), fixed HTTP provider error mapping (`404`/`429`/`5xx`), respected system proxies instead of forcing `.proxy(None)`, and updated the default Gemini model to `gemini-2.5-flash`.

### Workspace, Review & SSH

- Added drag-and-drop file support (`DroppedFile`), pasting shell-quoted paths into the active pane, Agent panel, Composer, or Review comment box.
- Made the Git Review panel resizable by dragging its edge, persisted via `review_panel_width`.
- Added right-click on the sidebar toggle button (and keyboard actions) to collapse all open side panels together.
- Aligned `twitty-remote` `ReplayBuffer` rollover on UTF-8 and ANSI CSI boundaries to prevent corrupted partial escape sequences on SSH reconnect.

## 4.1.0 - 2026-11-27

### AI

- **CLI-first local AI** with zero API key requirement: prefers `codex` by default alongside installed local CLIs (`codex`, `claude`, `gemini`, `opencode`, `agy`).
- Improved `codex exec` output extraction (`--color never` with private `0600` temp output file) and `agy` text output mode.
- One-click CLI switcher pills directly in **Settings → AI** and in the **Agent panel** header (`{cli} ⇄`), restarting the idle engine and persisting the choice.
- New **`agent.launch`** command (*Launch coding agent…*) to start any installed coding CLI in a split (`Enter`) or new tab (`Alt+Enter`) at the focused directory.
- Private `agy` hook wrapper installed alongside `claude` (`0700`) so live agent status and notifications report to Twitty automatically.
- Extracted a shared `WireProtocol` trait with single-pass request redaction in `twitty-ai`.

### SSH & Workspaces

- New interactive **SSH connect palette** (`ssh.connect`, `Ctrl+Shift+S`) loading `~/.ssh/config` hosts off-thread, tracking recent destinations, and accepting ad-hoc `user@host` or `user@host:session` input (`Enter` for a persistent SSH tab, `Alt+Enter` for an SSH split).
- Quick-SSH icon button in the sidebar footer beside *New tab*, clickable **Reconnect SSH** button on disconnected sidebar cards, and `ssh.reconnect` command.
- SSH right-click context menu actions on SSH panes and tabs: *Reconnect SSH*, *Split on same SSH host*, and *Copy SSH destination*.
- **Workspace accent color tags** (`blue`, `green`, `amber`, `red`, `purple`, `teal`) shown on sidebar cards, persisted across session restore, controllable from the tab context menu (*Cycle tab color* / *Clear tab color*) and via the control socket (`workspace.set_color` / `tab.color`).

### Workflows & Command Blocks

- **Parameterized workflows** supporting `{{param}}` and `{{param:default}}` placeholders with an interactive palette parameter prompt (`Tab`/`Shift+Tab` between parameters, `Enter` to advance/run, `Alt+Enter` to review in Composer) and sanitized substitution.
- Background workflow indexing into `twitty-store` (`drive_index`) alongside unified 2-lane persistent Composer background workers.
- Command block power-ups: **Copy as Markdown** (with safe backtick fences), **Bookmark / Pin** (`block.toggle-bookmark`, `block.next-bookmark`, amber card strip indicator), **Save as workflow…** (opens **Settings → Commands** pre-filled), and **Send to Agent panel**.

### Review, Rendering & Arabic UI

- Interactive **hunk staging and unstaging** (`Shift+S` / `Shift+U`) in the Review panel.
- **Layered GPU render passes** for overlays and side panels, eliminating CPU text-run clipping across modals, plus viewport culling in Agent panel cards and cached sidebar card measurements.
- Unified `crates/twitty-core/i18n/ar.json` to consistent Modern Standard Technical Arabic with catalog-driven Arabic plural forms (`format_arabic_plural`).
- Modularized `twitty-core` terminal implementation (`terminal/{mod,osc,search,snapshot}.rs`) and added a `remote_protocol` fuzz target.

## 4.0.0 - 2026-11-26

### Arabic text

- Right-to-left Arabic phrases now read right-to-left even after a shell prompt (`❯ مرحبا hello` shows `hello` left of `مرحبا`), while English sentences containing an Arabic word keep reading left-to-right.
- Selection, background colors, and underlines follow drawn right-to-left glyphs; trailing punctuation and symbols (`تم ✓`, `مرحبا!`) stay on the Arabic side, and adjacent Latin words and numbers stay grouped.
- Embedded Noto Naskh Arabic ensures Arabic renders on machines without a system Arabic font, while installed system fonts still take precedence.
- Roughly 5× faster Arabic row shaping (full-screen redraw down from 77 ms to 18 ms) and ~4× cheaper Arabic scrolling by naming the Arabic font up front instead of falling back per word.
- Input method (IME) support draws composition inline at the cursor with the candidate popup anchored to the caret and no bleed-through of underlying text.
- Arabic punctuation (`،`, `؛`, `؟`) and closing quotes after URLs are no longer absorbed into clickable links.

### Look

- New **Twitty Dark** (default) and **Twitty Light** themes, alongside `tokyo-night`, `catppuccin-mocha`, `gruvbox-dark`, `dracula`, `nord`, `one-dark`, `solarized-dark`, `github-light`, and per-field `colors` overrides.
- Theme-derived chrome surfaces with unified window translucency, smooth 120–160 ms transitions (`reduce_motion` disables animation), and bundled Inter + IBM Plex Sans Arabic proportional UI fonts (`ui_font_family`, `ui_accent`).
- Compact 36 px top bar (`top_bar`) with a sidebar toggle, bilingual command-palette search field, focused Git diff badge, and unread notification bell.
- 24 px pane headers (`pane_headers`) with program/agent icons, titles, split and close buttons, zoom indicator, and focus/attention outlines.
- Redesigned command palette with proportional UI typography, rounded surfaces, and shortcut keycaps.
- Pixel-exact box drawing (double, heavy, and dashed lines, including fixed `╬` and `╓╖╙╜` joins) and block elements; OSC 4 program color redefinition; full-width block cursor over wide CJK/emoji cells; accurate colors on non-sRGB surfaces.

### Sidebar & workspaces

- Vertical workspace sidebar (`sidebar`: `"right"`, `"left"`, `"hidden"`; `sidebar_width`) showing each tab's title, working directory, Git branch, listening TCP ports, running/exit/agent state, unread count, and latest message, with hover close, drag-to-reorder, and a New tab button.
- Hidden-sidebar tab strip uses rounded pills with hover-to-close and a plus button.
- Tabs and split panes (`Ctrl+Shift+T`, `Ctrl+Shift+E`, `Ctrl+Shift+O`, `Ctrl+Shift+W`, `Alt+Arrow`, draggable dividers) open in the focused pane's directory on Linux, with pane zoom (`Ctrl+Shift+Z`), outline flash (`Ctrl+Shift+H`), tab rename (`Ctrl+Shift+N`), close other panes (`Ctrl+Shift+K`), tab reordering (`Ctrl+Shift+PageUp`/`PageDown`), and reopen closed tab (`Ctrl+Shift+Alt+T`).
- Session restore (`restore_session`) reopens tabs, split sizes, directories, titles, focus, sidebar visibility, and SSH sessions saved on normal window close.
- Project switcher (`Ctrl+Shift+L`) combines recent pane directories with Git repositories discovered under `project_roots`.
- Named layouts (save, open, and delete split trees per tab) and opt-in broadcast input to all panes of the active tab (`Esc-Esc` to turn off).
- Scrollback search (`Ctrl+Shift+F`) and Arabic-aware **Search all terminals** (`Ctrl+Shift+G`) across every tab and pane.
- Desktop notifications (`desktop_notifications` via `notify-send`), notification history (`Ctrl+Shift+I`), and unread jumps (`Ctrl+Shift+J` / `Ctrl+Shift+U`).
- Custom workflow commands in `config.json` and per-project `.twitty/commands.json` with English/Arabic titles and `insert` or `run` execution modes.

### Command blocks

- Automatic shell integration (`shell_integration`) for bash, zsh, and fish providing OSC 133 command marks and OSC 7 working directories, with per-build script caching so updates take effect immediately.
- Rounded command block cards (`block_cards`, default `true`) behind main-screen rows with a status strip and hover/selected toolbar (copy command, copy output, ask agent, rerun without newline, duration and exit status); hidden on alternate-screen programs.
- Keyboard navigation between blocks (`Ctrl+Shift+Up`/`Down`) and quick output copy (`Ctrl+Shift+Y`).

### Composer

- Multi-line Arabic-aware command composer (`Ctrl+Shift+Space`; `composer`: `"off"`, `"on-demand"`, `"always"`) docked below the focused pane with bracketed-paste submission.
- History browsing, spec-driven and dynamic completions with Arabic-aware matching and inline ghost suggestions, shell syntax highlighting, and non-blocking pre-run lint marks for unknown commands, unclosed quotes/brackets, and trailing operators.

### AI

- Built-in read-only AI assistant (`ai`, `ai_agent`, `ai_timeout_secs`) powered by locally installed coding-agent CLIs (`claude`, `codex`, `gemini`, `opencode`) — Twitty never stores API keys or makes network calls itself.
- Natural-language command generation in the composer and **Explain error** / **Suggest a fix** on failed command blocks, with one-time privacy consent and review-before-run.
- Interactive **Ask an agent** (`Ctrl+Shift+A`, `agent_command`) opens a local agent in a split with fenced context from the selected block or screen.
- Claude Code hook integration (`claude_hooks`) via a private `claude` wrapper on `PATH` reports live per-pane status (`working` / `needs input` / `done`) and notifications without modifying user Claude settings.

### Settings

- In-app bilingual Settings overlay (`Ctrl+,`) covering Appearance, Behaviour, Keys, and About with live theme and font pickers, search, and atomic `config.json` saving.
- Invalid configuration entries display visible warnings at startup without overwriting hand-edited `config.json` files; `font_family` matches case-insensitively and out-of-range values are clamped.

- Customizable keyboard shortcuts: remap or unbind any command under `keybindings` in `config.json` or live in **Settings → Keys**, with warnings for unknown commands, invalid chords, and conflicts; the palette and Settings always show the effective chord, and shortcuts keep working on Arabic keyboard layouts.
- Interface language choice (`ui_language`: `"auto"`, `"en"`, `"ar"`) in **Settings → Appearance**, applied live to the whole interface.
- First-run welcome screen with language selection and a short tour, shown once on a fresh install and reopenable from the command palette.

### Performance

- Shaped UI labels are cached across frames (tab bar and sidebar label building ~60× cheaper), a four-pane frame builds ~34% faster, and search across all panes is ~18% faster.
- Heavy output is parsed in bounded slices shared fairly across busy panes, so input and redraws stay responsive without slowing large floods; hidden windows skip painting and cursor-blink wake-ups.
- `TWITTY_PERF=1` prints startup phases, frame build/render p50/p95, and memory use.

### SSH

- Persistent Linux SSH tabs via `twitty ssh` and `tab.new-ssh` that verify and upload `twitty-remote` automatically over OpenSSH.
- Remote shells survive dropped connections, replay up to 256 KiB of recent output on reattach, show connection state in the sidebar, and reopen from session restore.

### Control socket

- Private Unix control socket (`control_socket`) and `twitty ctl` CLI for managing tabs and panes, sending input, reading output, posting notifications, and listing or running trusted commands.
- cmux v2 JSON-RPC and minimal v1 hook compatibility (`cmux_compat`), exposing `TWITTY_*` and `CMUX_*` pane variables while stripping inherited ones.

### Review panel

- Side-by-side Git code review panel (`Ctrl+Shift+R`) showing uncommitted changes (`git diff HEAD`) and untracked files with foldable files, line numbers, tinted diff lines, and Arabic-shaped text.
- Comment on any line (click its line number or press `c`) to paste `path:line: comment` into the tab's coding agent without auto-sending; **Commit** inserts `git commit` without running it.
- Runs Git off the UI thread with fixed arguments, timeouts, size/file/line bounds, and external diff/textconv drivers disabled.

### Terminal & input

- Bounded output batching keeps the screen responsive and `Ctrl+C` immediate during heavy output floods.
- Clickable OSC 8 hyperlinks and plain URLs (`Ctrl+Click`), plus configurable blinking cursor (`cursor_blink`, solid while typing or unfocused).
- Input and platform fixes: layout-aware `Ctrl+letter` on AZERTY and other layouts, single-pane/single-tab passthrough for `Alt+Arrow` and `Ctrl+Tab`/`PageUp`/`PageDown`, clean kitty keyboard release handling, fixed Shift+drag mouse reporting and trackpad zoom increments, and no extra console window on Windows release builds.

### Packaging

- Relicensed to AGPL-3.0-or-later with third-party notices in `licenses/`.
- Linux desktop integration: bilingual `twitty.desktop` (matching Wayland `app_id` / X11 `WM_CLASS`), AppStream metainfo (`dev.twitty.Twitty.metainfo.xml`), 16–512 px PNG + scalable SVG hicolor icons, and a release tarball `install.sh` targeting `~/.local` or `/usr/local`.
- AUR packages (`twitty-bin` and `twitty-git` with `.SRCINFO`), an `x86_64` AppImage build, a Windows release zip archive, and release automation scripts (`scripts/release.sh`, `scripts/aur-checksums.sh`).

### Security

- `Ctrl+Click` on a `file://` link to an executable, script, or launcher (`.desktop`, `.AppImage`, `.exe`, `.bat`, or execute-bit set) opens its folder instead of running it, and links to remote hosts are refused.
- Holding `Ctrl` over a link previews its real target in the status line with bidi and control characters replaced by the Unicode replacement character (U+FFFD).
- Bidi overrides, embeddings, and isolates (U+202A–202E, U+2066–2069) in program output and titles are neutralized to prevent Trojan Source spoofing.
- OSC payloads exceeding 8 MiB are cut and ignored; row-cache keys use a per-process random seed; concealed text (`\e[8m`) stays hidden from transparency, selection, and search.
- Per-project `.twitty/commands.json` workflows require explicit SHA-256 trust confirmation in `trust.json` and cannot be run untrusted or auto-trusted over the control socket.
- Private `0700`/`0600` permissions on control sockets, hook wrappers, and state files; inherited terminal variables (`KITTY_WINDOW_ID`, `TMUX`, `CMUX_*`, etc.) are stripped; clipboard paste via `command.run` is blocked.

## 3.0.0 — 2026-10-11

Twitty is now a native Rust terminal (wgpu + cosmic-text + alacritty_terminal). It replaces the earlier Tauri/xterm.js app. This release builds on the native rewrite from the `v2-native` line. The 2.1.0 line is archived on the `archive/old-main` branch.

### Arabic and mixed text
- Latin words, commit hashes and numbers inside Arabic are wrapped in LRI/PDI isolates, so `7abaf40` no longer splits into `7 … abaf40`.
- While typing Arabic, the cursor sits on the left of the text. Spaces typed after an Arabic word stay on its left instead of jumping to the right.
- Arabic harakat and other combining marks are kept on their letters.
- Wide characters (CJK, emoji) no longer add extra spaces. Latin text after icons and emoji stays on the grid.

### New
- Mouse selection: drag for characters, double-click for a word, triple-click for a line. Releasing the mouse copies, and the highlight then clears. Ctrl+Shift+C also copies. Hold Shift to select inside apps that capture the mouse.
- See-through window background (`background_opacity`, adjustable with Ctrl+Shift+wheel).
- `cursor_style` option: `block`, `beam` or `underline`. The cursor turns hollow when the window is unfocused.
- Scrollback that actually renders, with smooth trackpad scrolling. Typing jumps back to the bottom.
- HiDPI support (scale factor and live monitor changes).
- Window title, bell, OSC 4/10/11/12 color replies, and OSC 52 copy (clipboard reads are refused).
- Software GPU fallback for VMs and remote desktops.
- Linux release binary next to the Windows one.

### Fixes
- Bracketed paste is honored, and the paste-end marker is stripped from pasted text so it can't inject commands. Windows CRLF line endings are no longer doubled.
- Full key encoding: Alt/Meta, F1–F12, Ctrl/Shift/Alt with arrows, Home/End, PgUp/PgDn, Insert/Delete, plus Ctrl+Space, Ctrl+/, Ctrl+Backspace. AltGr layouts type correctly.
- Inverse, dim, hidden, underline, double underline and strikethrough are rendered.
- The character under a block cursor stays readable.
- Mouse reporting: motion only on cell change, drag mode (1002), legacy X10 encoding with clamped coordinates, and modifier bits.
- Windows uses PowerShell 7, then Windows PowerShell, then `%COMSPEC%`. `TWITTY_SHELL` accepts arguments.
- The window closes when the shell exits instead of respawning it forever.
- The config lives in `%APPDATA%` on Windows and `$XDG_CONFIG_HOME` elsewhere. It is saved once on exit, and keys Twitty doesn't know are kept.
- PTY writes run on their own thread, so large pastes don't freeze the window.
- The surface recovers after it is lost or outdated (resize, GPU reset).

### Project
- Removed the legacy web app, its scripts and assets, and the outdated design docs. README rewritten for the native app.
- CI runs fmt, clippy and tests, builds Windows and Linux binaries, and publishes releases with notes taken from this changelog.

### Not carried over from 2.1.0
Kitty keyboard protocol, scrollback search (Ctrl+Shift+F), embedded Noto Naskh Arabic font, `font_family` option, and IME preedit.

## 1.x — legacy web app

Versions 1.0–1.2.1 were the Tauri + React + xterm.js app, removed in 3.0.0.

### 1.2.1 — 2026-07-26

#### Security and release integrity

- Updated the vulnerable development-only PostCSS and transitive Quick XML
  dependencies, patched an Anyhow soundness advisory, and added high-severity
  npm and Rust dependency audits to CI.
- Hardened the native Content Security Policy against object embeds, base URL
  rewriting, and form submissions.
- Made Vite fail closed when Tauri's fixed development port is already occupied.
- Added weekly Dependabot coverage for npm, Cargo, and GitHub Actions.
- Added SHA-256 checksum generation for future GitHub release assets.
- Documented the `TWITTY_SHELL` trust boundary, unsigned installer status, and
  the current single-session model.

### 1.2.0 — 2026-07-26

#### Brand and installer

- Introduced the Twitty bidirectional terminal mark across the app, installer,
  uninstaller, Start Menu, desktop shortcut, and browser demo.
- Added branded NSIS welcome, finish, and task-page artwork.
- Added English and Arabic installer languages.
- Switched to a current-user install under `%LOCALAPPDATA%\Twitty` so normal
  setup does not require Administrator privileges.
- Added explicit install-directory and Start Menu shortcut choices.
- Kept the desktop shortcut optional and off by default.
- Embedded the WebView2 bootstrapper and blocked accidental downgrades.
- Replaced the old setup license copy with a concise professional bilingual
  EULA.

#### Terminal

- Restored full ANSI and 24-bit color rendering in native WebView2.
- Fixed Arabic word spacing, mixed Arabic/English paragraph direction, and
  ANSI-split Arabic ordering without changing PTY data.
- Reduced native terminal startup time and hardened ConPTY UTF-8/session
  handling.
