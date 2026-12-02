# Daymark Linear-Inspired UI Redesign

Date: 2026-12-01
Status: Draft (pending builder check and user approval)

## Intent and Why

Daymark's current desktop UI (`crates/app/src/ui/` and `crates/app/src/main.rs`) relies on stock `gpui-component` defaults laid onto a flat dark navy canvas (`#0A0E1C`). It overrides only four dark-mode colors in `apply_theme`, uses the native Windows titlebar above a custom sidebar, substitutes Unicode glyphs (`▸`, `▾`, `⋯`, `•`, `✓`, `✗`, `●`) for icons, and presents empty states and form screens as plain text lines.

The goal of this redesign is to give Daymark a Linear-inspired desktop look and feel ("Obsidian and Amber") that feels crisp, structured, and intentional in both dark and light Windows modes, while preserving every existing view, workflow, and test contract.

## Goals, Non-Goals, and Anti-Goals

### Goals
- Replace the native Windows titlebar on `MainWindow` with an integrated `gpui_component::TitleBar` (`34px`) and frame the main view inside an inset workspace panel with `1px` hairline borders and layered surfaces.
- Register `gpui_kit_assets::AllAssets` on the GPUI `Application` in `crates/app/src/main.rs` so `TitleBar` window controls, `gpui-component` widgets, and view navigation/actions render real Lucide SVG icons instead of Unicode characters or blank space.
- Expand `apply_theme` in `crates/app/src/ui/mod.rs` into a full dark and light `ThemeColor` token system: near-neutral obsidian surfaces in dark mode, clean alabaster surfaces in light mode, hairline borders, and `#FE8604` amber reserved for the brand mark, active focus rings, primary actions, and subtle carry/attention markers.
- Rebuild the visual layout, typography hierarchy, row density, status indicators, section headers, and empty states across `MainWindow`, `TasksView`, `TaskRow`, `BoardView`, `GhSetup`, `BriefingView`, `SettingsView`, and `CaptureView`.

### Non-Goals
- No new keyboard navigation mechanics (`J`/`K` row cursor, single-key row actions, or `Ctrl+K` command bar) in this pass. Those are deferred to a separate follow-up.
- No changes to `daymark-core`, `daymark-store`, `daymark-github`, `crates/app/src/engine/`, persistence formats, `settings.toml` schema, or Win32 tray/hotkey logic.
- No changes to pinned GPUI versions in `docs/decisions/0003-gpui-pre-pinning.md` (`gpui-pre =0.3.14`, `gpui-pre-platform =0.3.14`, `gpui-component =0.11.0`; `gpui-kit-assets =0.11.0` is already locked in `Cargo.lock`).

### Anti-Goals
- Breaking existing `#[gpui::test]` suites or removing/renaming `debug_selector(...)` strings and test-facing model helpers.
- Regressing `CaptureWindow` show latency (~16 ms pre-created popup budget) or breaking Win32 close-to-tray and focus-restore behavior in `crates/app/src/window.rs`.
- Flooded orange fills or loud colored pill tags that recreate the current visual clash.

## Constraints

- **Toolkit and pinning:** Built strictly on `gpui-pre =0.3.14`, `gpui-component =0.11.0`, and `gpui-kit-assets =0.11.0` (matching the workspace lockfile). `crates/app/Cargo.toml` must add `gpui-kit-assets = "=0.11.0"` if referenced directly by `crates/app/src/main.rs`.
- **Platform:** Windows 11 desktop (`Win32` via `window.rs`) plus GPUI's headless `TestAppContext` for tests.
- **Test contracts to preserve:**
  - Keep all existing `debug_selector(...)` names (`board-badge`, `row-<title>`, `check-<title>`, `wrap-up`, `tasks-error`, `gh-setup`, `gh-try-again`, `board-header`, `board-connecting`, `board-refresh`, `board-empty`, `board-store-error`, `waiting-<i>`, `pr-<i>`, `deploy-<i>`, `deploy-<i>-history`, `waiting-error`, `waiting-empty`, `my-prs-error`, `my-prs-empty`, `deploys-note-<i>`, `deploy-error-<i>`, `history-<day>`, `history-error`, `briefing-title`, `briefing-copied`, `briefing-copy`, `briefing-dismiss`, `briefing-error`, `unavailable-<title>`, `<title>: <line>`, `<title>: <text>`).
  - Keep test helper return values intact (`TaskRow::carry_badge` returning `"↻N"`, `day_label`, `SettingsView` hotkey hint text `"Active: ..."`, `BoardView` test inspection methods).
  - Keep row action triggers mounted and clickable in layout (do not unmount/omit `expand` or `menu` buttons when not hovered; use subtle muted contrast at rest and higher contrast on hover).

## Approaches

Three ways of building this were evaluated:

1. **Full `gpui-component` token system + bundled Lucide icons + bespoke row and section chrome (Chosen)**
   Register `gpui_kit_assets::AllAssets` in `main.rs`, adopt `TitleBar`, populate all relevant `ThemeColor` tokens in `apply_theme`, and rebuild the view layouts, section chrome, status dots/pills, and icon usage while keeping `gpui-component` interactive widgets (`Input`, `Textarea`, `Checkbox`, `DatePicker`, `Switch`, `PopupMenu`, `Button`, `Kbd`, `Sidebar`).
   - *Tradeoffs:* Ships cleanly, preserves focus handling, scroll behavior, and existing `#[gpui::test]` coverage, while accepting `gpui-component`'s baseline geometry for `DatePicker` and `Input`.
   - *Why chosen:* Unlocking `AllAssets`, `TitleBar`, and the full `ThemeColor` map removes the root cause of the stock look with low maintenance risk, and individual custom elements (status dots, hairline cards, capture frame) can still be composed directly with `gpui::div`.

2. **Hand-rolled GPUI primitives for chrome, sidebar, buttons, checkboxes, and tags**
   Keep `gpui-component` only for text inputs and `DatePicker`, and reimplement window controls, sidebar items, buttons, checkboxes, tooltips, and menus from `gpui::div`.
   - *Tradeoffs:* Complete pixel control over every press animation and widget border, at the cost of duplicating disabled states, focus rings, dropdown anchoring, and Win32 titlebar hit-testing.
   - *Why not chosen:* High code volume and risk of subtle Windows chrome or test regressions for little gain over Approach 1.

3. **Switch UI layer to WebView or another toolkit (Ruled out)**
   Ruled out by `ADR 0003`, the ~16 ms `CaptureWindow` popup latency budget, and the existing `#[gpui::test]` suite.

## The Design

### 1. Asset Registration and Brand Mark
- In `crates/app/src/main.rs`, configure `gpui_platform::application().with_assets(gpui_kit_assets::AllAssets)` before `.run(...)`.
- Confirm `test_support.rs` either registers `AllAssets` or runs cleanly without panics in headless tests.
- Embed or draw a minimal geometric horizon/sun mark (`14px`–`16px`) for the sidebar/titlebar brand header, using `#FE8604` for the sun arc and muted foreground for the horizon line, or use `IconName::Sunrise` in `#FE8604`.

### 2. Color and Surface Token System (`crates/app/src/ui/mod.rs`)

Replace the four-color override in `apply_theme` with a complete dark and light token map applied after `Theme::sync_system_appearance(Some(window), cx)`.

| Role | Dark ("Obsidian & Amber") | Light ("Alabaster & Amber") | Theme / Helper Target |
|---|---|---|---|
| Chrome / Window / Titlebar / Sidebar | `#090B0F` | `#F3F4F7` | `theme.title_bar`, `theme.sidebar`, `theme.background` |
| Inset Workspace Canvas | `#101218` | `#FFFFFF` | Workspace container background |
| Elevated Card / Details / Popover | `#151821` | `#F9FAFB` | `theme.popover`, `theme.group_box`, details panel |
| Input / Control Fill | `#141720` | `#FFFFFF` | `theme.secondary`, input backgrounds |
| Hover Surface | `rgba(255,255,255,0.05)` | `rgba(15,23,42,0.045)` | `theme.list_hover`, `theme.sidebar_accent`, `theme.secondary_hover` |
| Active Nav / Selected Row | `rgba(255,255,255,0.075)` | `rgba(15,23,42,0.07)` | `theme.list_active` |
| Primary Border / Hairline | `rgba(255,255,255,0.08)` | `rgba(15,23,42,0.09)` | `theme.border`, `theme.input`, `theme.sidebar_border`, `theme.title_bar_border` |
| Subtle Divider | `rgba(255,255,255,0.05)` | `rgba(15,23,42,0.06)` | Section / row hairlines |
| Primary Text | `#ECEEF2` | `#111318` | `theme.foreground`, `theme.sidebar_foreground` |
| Muted Text | `#7B8291` | `#636A79` | `theme.muted_foreground` |
| Brand Accent (Focus / Primary CTA) | `#FE8604` (hover `#FF9929`, active `#DF7400`) | `#E57600` (hover `#FE8604`, active `#C96600`) | `theme.primary`, `theme.button_primary`, `theme.ring`, `theme.list_active_border`, `theme.caret` |
| Foreground on Primary Accent | `#090B0F` | `#FFFFFF` (or `#090B0F` on `#FE8604`—verify >= 4.5:1 contrast; `#090B0F` on `#FE8604` is ~8.4:1) | `theme.primary_foreground`, `theme.button_primary_foreground` |
| Carry / Attention Tint | `rgba(254,134,4,0.13)` bg, `#FFA23A` text | `rgba(229,118,0,0.12)` bg, `#B85A00` text | Carry badge, board sidebar pill |
| Semantic Success / Warning / Danger | `#22C55E` / `#F59E0B` / `#EF4444` | `#16A34A` / `#D97706` / `#DC2626` | `theme.success`, `theme.warning`, `theme.danger` |

Note on `primary_foreground`: `#090B0F` on `#FE8604` gives high contrast (~8.4:1), whereas white on `#FE8604` is low contrast. Keep `#090B0F` text on `#FE8604` primary buttons in both themes.

### 3. Main Window Chrome and Navigation (`main.rs`, `main_window.rs`)

- **Window Options (`main.rs`):** Open `MainWindow` using `TitleBar::window_options()` (keeping `window_bounds` centered at `960x680` and setting `window_min_size` to `760x520` so the layout never crushes). Keep `on_window_should_close` in `MainWindow::new` so closing hides to the tray.
- **Root Layout (`MainWindow::render`):**
  - Vertical stack: `TitleBar::new()` (`34px`) on top, horizontal split below (`Sidebar` + inset workspace).
  - `TitleBar` left content: compact subtle brand label (`"Daymark"`) and current section name (`"Today"`, `"Upcoming"`, `"Board"`, `"Briefings"`, `"Settings"`) separated by a muted `/` or chevron, leaving the right side clear for `TitleBar`'s native Windows minimize/maximize/close controls.
  - `Sidebar` (`196px` fixed, non-collapsible, on chrome background `#090B0F` / `#F3F4F7`):
    - Top spacing + primary nav group (`Today`, `Upcoming`, `Board`, `Briefings`), each with a `14px` Lucide icon (`sunrise` or `sun`, `calendar-days`, `git-pull-request`, `file-text`).
    - Active nav item: `rgba(255,255,255,0.075)` dark / `rgba(15,23,42,0.07)` light fill, primary foreground text, `#FE8604` active icon tint, `rounded_md`, `px_2p5`, `py_1p5`.
    - `Board` badge (`board-badge` debug selector preserved): compact tabular count pill in carry/attention tint (`rgba(254,134,4,0.15)` bg, `#FFA23A` dark / `#B85A00` light text, `rounded_sm`, `text_xs`).
    - `Settings` pinned to the bottom of the sidebar via a spacer above the footer group (`settings` icon). When `attention` is true (`problems.settings`, `problems.hotkey`, or `problems.logging`), render a `6px` `#FE8604` dot badge on the right of the `Settings` row instead of `"Settings  •"`.
  - **Inset Workspace Panel:**
    - Wraps the active view on the right (`flex_1`, `h_full`) in `rounded_tl(px(10.))`, `border_t_1()`, `border_l_1()`, `border_color(theme.border)`, `bg(workspace_bg)`, `overflow_hidden()`.

### 4. View-by-View Specifications

#### Shared Typography and Primitives
- **View header:** `18px` (`text_lg` / `px(18.)`) semibold title, `13px` muted subtitle/date aligned to baseline, right-aligned secondary/primary action buttons. Bottom `12px`–`16px` breathing room before content.
- **Section header:** `12px` medium-weight muted label (`text_color(muted)`), optional tabular count pill (`px_1p5`, `rounded_sm`, subtle surface fill), and a `1px` hairline bottom border (`subtle_divider`).
- **Empty state block:** Clean vertical or inline quiet card/block (`py_8` or `py_6` with a `1px` dashed/hairline border or subtle surface tint), `20px` muted Lucide icon (`check-circle` / `calendar` / `git-pull-request` / `file-text`), `13.5px` primary message, and `12px` muted helper line (e.g. pointing to `Ctrl+Alt+Space` on Today when empty).

#### Today and Upcoming (`tasks_view.rs`, `task_row.rs`)
- **Quick-add bar (`Today`):** Styled `Input::new(&self.add_input)` with a leading muted `plus` icon (`14px`) inside or beside a `1px` bordered surface (`#141720` dark / `#FFFFFF` light) and a trailing `Kbd` hint (`Enter`) so it reads like a command input rather than an unstyled text box.
- **Task Row (`TaskRow`):**
  - Height ~`34px` (`py_1p5`, `px_2p5`), `rounded_md`, transparent `2px` top drop-indicator border that highlights `#FE8604` on `drag_over`.
  - Hover background (`theme.list_hover`), `13.5px` title (`truncate`), clean `Checkbox`.
  - Metadata on the right: optional short date (`Upcoming` / `Later` rows, `12px` muted), carry badge (`↻N` via `carry_badge` in subtle amber tint `rgba(254,134,4,0.12)` + `rounded_sm` + monospace/tabular styling), expand toggle button using Lucide `chevron-down` / `chevron-right` (`14px`), and row `⋯` menu using Lucide `ellipsis` (`14px`). Both icon buttons use `.ghost().xsmall()` with muted foreground at rest and full foreground on hover, staying mounted for click targets and tests.
- **Expanded `Details` panel (`details_panel`):**
  - Indented under the title (`ml(px(28.))`, `mt_1`, `mb_2`, `p_3`), wrapped in an elevated `1px` bordered surface (`rounded_md`, `bg(elevated)`, `border_1`, `border_color(theme.border)`).
  - Clean two-row structure: `"Move to"` label + `DatePicker` on a compact top row, `Textarea` notes in the middle, and link `Input` + `Open link` (outline button with `external-link` icon) + `Save` (primary button) at the bottom.
- **Done today:** Collapsible trigger with Lucide `chevron-down` / `chevron-right`, `"Done today"`, and tabular count badge; completed rows rendered at reduced opacity with strikethrough.
- **Upcoming:** `720px`–`760px` max width, crisp day group headers (`Today`, `Tomorrow`, `Wed 4 Mar`, `Later`) with `1px` hairline divider and `#FE8604` drop target highlight; empty days collapse to a compact `12px` muted `"Nothing planned"` line.

#### GitHub Board and Setup (`board.rs`, `gh_setup.rs`)
- **Board header:** `"Board"` title + relative freshness (`"Updated 3 min ago"`) + status indicator for `"Connecting to GitHub…"` (`board-connecting`) or rate-limit warning pill (`amber` tint) + `"Refresh"` button (`refresh-cw` icon, loading state).
- **Sections (`Waiting on you`, `Your PRs`, `Deploys`):** `max_w(px(900.))` container, clean section headers with count pills, and rows styled consistently with `TaskRow` (`px_2p5`, `py_1p5`, `rounded_md`, hover surface).
- **Row layout:**
  - Monospace muted reference (`owner/name#123`) in a subtle fixed/tabular slot on the left, truncated title in the middle (`flex_1`), compact status pills on the right, and tabular relative time (`3 min ago`) pinned at the far right edge.
  - Replace bright `gpui-component::Tag` boxes with restrained custom status chips: `1px` subtle border + elevated background + a `6px` semantic dot (`#22C55E` passing/approved, `#EF4444` failing/changes requested, `#F59E0B` running/conflicts, `#7B8291` pending/draft/issue/assigned) and concise label. Preserve `BoardView`'s `ci_chips()` test output and existing `debug_selector`s.
  - **Deploys:** Replace Unicode `✓`/`✗`/`●`/`–` history marks inside `deploy-<i>-history` with `6px` circular semantic dots (`rounded_full`) spaced `4px` apart, alongside a monospace branch pill.
- **GitHub Setup (`gh_setup.rs`):** Centered or top-left `max_w(px(560.))` elevated `1px` bordered card (`gh-setup`) with a `github` Lucide icon, clear step instructions, monospace command snippets (`winget install GitHub.cli`, `gh auth login`), and `"Try again"` primary button (`gh-try-again`).

#### Briefings (`briefing.rs`)
- **Two-pane split:** Left `"Past briefings"` rail (`200px`, `1px` right hairline border) + right scrollable document pane (`max_w(px(720.))`, generous `p_6`–`p_8` padding).
- **History rail:** Uppercase/small muted `"Past briefings"` label, compact date items (`px_2p5`, `py_1p5`, `rounded_md`) with subtle active fill and a `2px` `#FE8604` left indicator bar (or active text weight) on the selected day.
- **Document pane:**
  - Header with title (`briefing-title`), weekday/month date subtitle, `"Copied"` confirmation with `check` icon (`briefing-copied`), `"Copy as Markdown"` outline button with `copy` icon (`briefing-copy`), and `"Dismiss"` primary button (`briefing-dismiss`).
  - Briefing sections (`Done`, `Merged`, `Carried over`, `Today`, `Waiting on you`) rendered as clean stacked groups with `1px` bottom hairlines or subtle elevated cards, crisp `5px` bullet dots (`#FE8604` on `Today`/`Carried over`, `#22C55E` on `Done`/`Merged`, muted on empty), and clean italic muted styling for `GitHub unavailable`.

#### Settings (`settings_view.rs`)
- `max_w(px(720.))` container with `"Settings"` header and compact `1px` bordered callout banners at top for `problems.settings` (danger tint), `problems.github`, and `problems.logging` (muted/warning tint).
- Group controls into three clean sections separated by `1px` hairlines (`subtle_divider`):
  1. **General:** `Day starts at` input + `Start with Windows` `Switch`.
  2. **Quick Capture:** `Quick-capture hotkey` input + live status hint (`"Active: ..."` / error).
  3. **GitHub:** `GitHub poll interval` input + `Watched repositories` `Textarea` with monospace styling and example syntax hint.
- Bottom action bar with `"Save"` primary button (`Saving...` while in flight) and inline semantic feedback notes (`Note::Info` / `Note::Error`).

#### Quick Capture Popup (`capture.rs`)
- Keep pre-created `WindowKind::PopUp` architecture and `~16 ms` show budget untouched (`WIDTH = 560.`, `HEIGHT = 104.` — up 8px from `96.` if needed for clean vertical padding; no new async work or heavy allocation on `show`).
- Style the popup root as a floating command palette: `1px` crisp border (`rgba(255,255,255,0.14)` dark / `rgba(15,23,42,0.14)` light), `bg(#12151C)` dark / `bg(#FFFFFF)` light, `rounded_lg` inner framing.
- Top row: muted `sunrise` or `plus` icon (`15px`), clean input (`Input::new(&self.input)`), and clickable/Tab-toggled target badge (`Today` in subtle neutral pill vs `Tomorrow` in `#FE8604` with `#090B0F` text).
- Bottom footer bar separated by a `1px` subtle hairline: compact keyboard keycaps (`Enter` add · `Tab` toggle day · `Esc` close) on the left, or error message in danger color if a save fails.

## What's Left to the Builder

- Fine-tuning exact spacing (`px`, `gap`, `rounded`) around `gpui-component` `Input`, `Textarea`, `DatePicker`, and `Switch` once compiled and visually verified on Windows 11.
- Deciding whether shared tokens and helper builders (section header, status dot chip, empty state block, hairline divider) live in `crates/app/src/ui/mod.rs` or in small sibling modules such as `ui/theme.rs` and `ui/chrome.rs`.
- Verifying contrast and border visibility in both Windows 11 Dark Mode and Light Mode, and updating `docs/images/today.png` if documentation screenshots are refreshed separately.
