# Daymark Linear-Inspired UI Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild Daymark Desktop's visual system and every view to a Linear-inspired "Obsidian & Amber" desktop interface across Windows 11 Dark and Light modes without changing core engine behavior or test contracts.

**Architecture:** Register `gpui_kit_assets::AllAssets` on the GPUI `Application`, expand `apply_theme` and a small `UiPalette` + `primitives` layer for dark/light tokens, wrap `MainWindow` in `gpui_component::TitleBar` with an inset workspace pane and icon-backed `Sidebar`, and update `TasksView`, `TaskRow`, `BoardView`, `GhSetup`, `BriefingView`, `SettingsView`, and `CaptureView` to use crisp 1px hairlines, Lucide SVGs, semantic status dots, and command-bar framing.

**Tech Stack:** Rust 2021, `gpui-pre =0.3.14`, `gpui-pre-platform =0.3.14`, `gpui-component =0.11.0`, `gpui-kit-assets =0.11.0`, Windows 11 (`Win32`), `#[gpui::test]` (`TestAppContext`).

**Spec:** [2026-12-01-linear-ui-redesign-design.md](file:///C:/Users/erfan/.gemini/antigravity/worktrees/daymark/redesign_modern_ui/docs/superpowers/specs/2026-12-01-linear-ui-redesign-design.md)

## Global Constraints

- Pin exact GPUI crates: `gpui-pre =0.3.14`, `gpui-pre-platform =0.3.14`, `gpui-component =0.11.0`, `gpui-kit-assets =0.11.0` (already locked in `Cargo.lock`).
- No changes to `daymark-core`, `daymark-store`, `daymark-github`, `crates/app/src/engine/`, persistence schemas, `settings.toml` format, or Win32 tray/hotkey plumbing in `crates/app/src/window.rs` / `crates/app/src/shell.rs`.
- No new keyboard navigation systems (`J`/`K` cursor, single-key row actions, `Ctrl+K` command bar) in this pass.
- Preserve every existing `debug_selector(...)` identifier and test helper return format (`carry_badge`, `day_label`, `SettingsView` hotkey hint `"Active: ..."`, `BoardView` test inspection methods).
- Keep row action triggers (`expand` and `menu`) mounted and clickable at rest (muted contrast when unhovered, higher contrast on hover); never unmount them when unhovered.
- Preserve `CaptureWindow` pre-created popup setup and `~16 ms` show budget (no new blocking work or extra allocations on `show`).
- Keep `#090B0F` dark text on `#FE8604` primary buttons in both Dark and Light modes for WCAG contrast (~8.4:1).

## Review Focus

- **Appearance reload dropping brand tokens:** Windows Light/Dark switching calls `Theme::sync_system_appearance`, which reloads stock theme colors. Verify `apply_theme` re-populates both dark (`#090B0F` chrome, `#101218` canvas) and light (`#F3F4F7` chrome, `#FFFFFF` canvas) `ThemeColor` + `UiPalette` tokens and keeps `#090B0F` on `#FE8604` primary buttons (Task 1).
- **Missing SVG icon paths in `AllAssets`:** Any misspelled Lucide icon variant or missing `with_assets(AllAssets)` leaves blank controls (including `TitleBar` min/max/close). Verify every `IconName` used across the app loads non-empty SVG bytes from `AllAssets` (Task 1).
- **Close-to-tray and `MainWindow` selectors under `TitleBar`:** `TitleBar::window_options()` enables client-side titlebar decorations (`appears_transparent: true`, `app_owns_titlebar_drag: true`). Verify `MainWindow` renders `TitleBar`, switches all 5 sections, toggles `board-badge`, and renders `settings-attention` when `Problems` has an entry without `"Settings  •"` text (Task 2).
- **Narrow `760x520` window clipping long task and PR titles:** Long titles must truncate cleanly without pushing `expand`, `menu`, status pills, or timestamps out of bounds. Verify `debug_bounds` of row action triggers and board chips remain valid at `760x520` (Tasks 3 and 4).
- **Quick Capture `104px` height and `Tab`/`Esc` routing:** Adding the `Kbd` footer strip must not intercept `Tab`/`Shift+Tab` or `Escape`. Verify `CaptureView` toggles `Today`/`Tomorrow` on `Tab` and clears/resets to `Today` on `Escape` (Task 6).

---

## File Structure

- Modify: `Cargo.toml` — add `gpui-kit-assets = "=0.11.0"` to `[workspace.dependencies]`.
- Modify: `crates/app/Cargo.toml` — depend on `gpui-kit-assets = { workspace = true }`.
- Modify: `crates/app/src/main.rs` — attach `.with_assets(gpui_kit_assets::AllAssets)` to `gpui_platform::application()`, and open `MainWindow` with `TitleBar::window_options()` and `window_min_size: Some(size(px(760.), px(520.)))`.
- Modify: `crates/app/src/ui/mod.rs` — define `UiPalette` (dark/light workspace, elevated surface, subtle divider, carry tint), `palette(cx: &App) -> UiPalette`, and full dark/light `apply_theme`.
- Create: `crates/app/src/ui/primitives.rs` — reusable UI helpers (`section_header`, `empty_state`, `status_dot`, `status_pill`, `hairline`, `view_header`, `callout_banner`).
- Modify: `crates/app/src/ui/main_window.rs` — integrated `TitleBar`, `196px` `Sidebar` with Lucide icons, bottom-pinned `Settings` with `6px` `#FE8604` `settings-attention` dot, and inset workspace frame (`rounded_tl(px(10.))`, `border_t_1`, `border_l_1`).
- Modify: `crates/app/src/ui/tasks_view.rs` — command-style `add_input` with leading `Plus` icon and trailing `Enter` `Kbd`, updated `Done today` Lucide chevron toggle, `Upcoming` day headers with 1px hairlines, and quiet empty states.
- Modify: `crates/app/src/ui/task_row.rs` — `34px` task rows with Lucide `ChevronRight`/`ChevronDown` and `Ellipsis` buttons (mounted at muted opacity), amber-tinted carry badge, and elevated `1px`-bordered `Details` card with `ExternalLink` icon.
- Modify: `crates/app/src/ui/board.rs` — `RefreshCw` header icon, rate-limit/connecting status pills, custom `status_pill` chips replacing `Tag`, `6px` circular deploy history dots, monospace repo refs, and empty states.
- Modify: `crates/app/src/ui/gh_setup.rs` — elevated `max_w(px(560.))` onboarding card with `Github` icon and monospace CLI command chips.
- Modify: `crates/app/src/ui/briefing.rs` — refined `200px` history rail with `2px` `#FE8604` active accent bar, `Copy`/`Check` icon buttons, and structured section blocks with `5px` colored bullet dots.
- Modify: `crates/app/src/ui/settings_view.rs` — grouped `General`, `Quick Capture`, and `GitHub` sections separated by `hairline` dividers, bordered problem callout banners, and monospace watched-repos `Textarea`.
- Modify: `crates/app/src/ui/capture.rs` — `560x104` command-palette frame with `1px` border, leading `Sunrise` icon, `Today`/`Tomorrow` toggle pill, and bottom `Kbd` hint bar separated by a `1px` hairline.

---

### Task 1: Asset Registration, Dark/Light Theme Tokens, and Shared Primitives

**Files:**
- Modify: `Cargo.toml:13-18`
- Modify: `crates/app/Cargo.toml:14-21`
- Modify: `crates/app/src/main.rs:157-162`
- Modify: `crates/app/src/ui/mod.rs:1-169`
- Create: `crates/app/src/ui/primitives.rs`
- Test: `crates/app/src/ui/mod.rs` (unit/GPUI tests)

**Interfaces:**
- Produces in `crates/app/src/ui/mod.rs`:
  - `pub(crate) struct UiPalette { pub chrome: Hsla, pub workspace: Hsla, pub elevated: Hsla, pub control: Hsla, pub hover: Hsla, pub active: Hsla, pub border: Hsla, pub subtle_divider: Hsla, pub text: Hsla, pub muted: Hsla, pub accent: Hsla, pub accent_fg: Hsla, pub carry_bg: Hsla, pub carry_fg: Hsla, pub success: Hsla, pub warning: Hsla, pub danger: Hsla }`
  - `pub(crate) fn palette(cx: &App) -> UiPalette`
  - `pub fn apply_theme(window: &mut Window, cx: &mut App)`
- Produces in `crates/app/src/ui/primitives.rs`:
  - `pub(crate) fn hairline(cx: &App) -> gpui::Div`
  - `pub(crate) fn view_header(title: &'static str, subtitle: impl Into<SharedString>, right: Option<AnyElement>, cx: &App) -> gpui::Div`
  - `pub(crate) fn section_header(title: &'static str, count: Option<usize>, cx: &App) -> gpui::Div`
  - `pub(crate) fn empty_state(icon: gpui_kit_assets::IconName, title: impl Into<SharedString>, hint: Option<SharedString>, cx: &App) -> gpui::Div`
  - `pub(crate) fn status_dot(color: Hsla) -> gpui::Div`
  - `pub(crate) fn status_pill(label: impl Into<SharedString>, dot_color: Hsla, cx: &App) -> gpui::Div`
  - `pub(crate) fn callout_banner(text: impl Into<SharedString>, tone_color: Hsla, cx: &App) -> gpui::Div`

- [ ] **Step 1: Add `gpui-kit-assets` dependency and register `AllAssets`**

Update `Cargo.toml` (`gpui-kit-assets = "=0.11.0"` under `[workspace.dependencies]`), `crates/app/Cargo.toml` (`gpui-kit-assets = { workspace = true }`), and `crates/app/src/main.rs` (`gpui_platform::application().with_assets(gpui_kit_assets::AllAssets)`).

- [ ] **Step 2: Write failing tests for `AllAssets`, `UiPalette` dark/light tokens, and `apply_theme`**

Add tests in `crates/app/src/ui/mod.rs`:
- `all_used_icons_load_from_assets`: calls `AssetSource::load(&gpui_kit_assets::AllAssets, path)` for `Sunrise`, `Sun`, `CalendarDays`, `GitPullRequest`, `FileText`, `Settings`, `ChevronRight`, `ChevronDown`, `Ellipsis`, `ExternalLink`, `RefreshCw`, `Copy`, `Check`, `Plus`, `Github`, `CircleCheck`, plus `gpui_component::IconName::WindowMinimize`, `WindowMaximize`, `WindowRestore`, `WindowClose`, asserting `Ok(Some(bytes))` and `!bytes.is_empty()`.
- `palette_dark_and_light_keep_contrast_and_distinct_surfaces`: switches `Theme::global_mut(cx).mode` between `ThemeMode::Dark` and `ThemeMode::Light`, applies dark/light overrides via helper `apply_palette_to_theme(&mut Theme)`, and asserts `chrome != workspace`, `primary_foreground == rgb(0x090B0F).into()`, and dark `workspace == rgb(0x101218).into()` while light `workspace == rgb(0xFFFFFF).into()`.

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p daymark-app ui::tests`
Expected: FAIL (new palette types/helpers not defined yet).

- [ ] **Step 4: Implement `UiPalette`, `palette`, `apply_theme`, and `ui/primitives.rs`**

In `crates/app/src/ui/mod.rs`:
- Declare `mod primitives;` and implement `UiPalette::dark()`, `UiPalette::light()`, `palette(cx: &App) -> UiPalette`, and `apply_palette_to_theme(theme: &mut Theme)` called inside `apply_theme` after `Theme::sync_system_appearance(Some(window), cx)`.
- Map every token from the spec table onto `ThemeColor` (`background`, `title_bar`, `title_bar_border`, `sidebar`, `sidebar_border`, `sidebar_foreground`, `sidebar_accent`, `sidebar_accent_foreground`, `sidebar_primary`, `sidebar_primary_foreground`, `popover`, `popover_foreground`, `group_box`, `group_box_foreground`, `secondary`, `secondary_hover`, `secondary_active`, `secondary_foreground`, `border`, `input`, `foreground`, `muted`, `muted_foreground`, `list`, `list_hover`, `list_active`, `list_active_border`, `primary`, `primary_hover`, `primary_active`, `primary_foreground`, `button_primary`, `button_primary_hover`, `button_primary_active`, `button_primary_foreground`, `ring`, `caret`, `success`, `warning`, `danger`).

In `crates/app/src/ui/primitives.rs`:
- Implement the 7 focused layout helpers (`hairline`, `view_header`, `section_header`, `empty_state`, `status_dot`, `status_pill`, `callout_banner`) using `palette(cx)` and `gpui_component::Icon`.

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p daymark-app ui::tests`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml crates/app/Cargo.toml crates/app/src/main.rs crates/app/src/ui/mod.rs crates/app/src/ui/primitives.rs
git commit -m "feat(ui): register AllAssets and add Obsidian & Amber theme primitives"
```

---

### Task 2: Integrated `TitleBar`, Icon `Sidebar`, and Inset Workspace Shell

**Files:**
- Modify: `crates/app/src/main.rs:469-485`
- Modify: `crates/app/src/ui/main_window.rs:1-400`

**Interfaces:**
- Consumes: `palette(cx)` from `ui/mod.rs`, `TitleBar` (`gpui_component::TitleBar`), `gpui_kit_assets::IconName::{Sunrise, CalendarDays, GitPullRequest, FileText, Settings, ChevronRight}`
- Produces: `MainWindow::render` with `TitleBar`, `196px` `Sidebar` (with bottom-pinned `Settings` + `settings-attention` `6px` dot), and inset workspace panel (`rounded_tl(px(10.))`, `border_t_1`, `border_l_1`).

- [ ] **Step 1: Write failing GPUI tests in `crates/app/src/ui/main_window.rs`**

Add `#[gpui::test]` tests:
- `settings_attention_renders_dot_selector_without_text_bullet`: sets `problems.hotkey = Some("busy".into())`, opens `MainWindow`, draws, and asserts `cx.debug_bounds("settings-attention").is_some()` and `Section::Settings` renders cleanly.
- `sidebar_switches_sections_with_titlebar_shell`: opens `MainWindow`, draws, checks `debug_bounds("title-bar").is_some()` (or `"main-workspace"`), switches across `Today`, `Upcoming`, `Board`, `Briefings`, `Settings`, and asserts `main.read_with(cx, |m, _| m.section())` updates for each.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p daymark-app ui::main_window::tests`
Expected: FAIL (`settings-attention` / `main-workspace` selectors not present).

- [ ] **Step 3: Update `main.rs` window options and `MainWindow::render`**

- In `crates/app/src/main.rs` (`show_main`): build `WindowOptions` from `TitleBar::window_options()`, preserving `window_bounds: Some(WindowBounds::Windowed(bounds))` (`960x680`) and setting `window_min_size: Some(size(px(760.), px(520.)))`.
- In `crates/app/src/ui/main_window.rs`:
  - Wrap root in `v_flex().size_full().bg(p.chrome).text_color(p.text)`.
  - Render `TitleBar::new()` at the top with a compact left breadcrumb (`#FE8604` `Sunrise` 14px icon + `"Daymark"` + muted `ChevronRight` + active `section.label()`).
  - Below `TitleBar`, render `h_flex().flex_1().min_h_0()` containing:
    - `Sidebar::new("sidebar").w(px(196.)).collapsible(false)` with top `SidebarMenu` for `[Today, Upcoming, Board, Briefings]` (each with `.icon(...)` using `Sunrise`, `CalendarDays`, `GitPullRequest`, `FileText`; `Board` keeps `.suffix(...)` with `debug_selector(|| "board-badge".into())` styled in `p.carry_bg` / `p.carry_fg`).
    - `.footer(...)` pinning a `SidebarMenu` with `Settings` (`IconName::Settings`) and, when `attention` is true, a `.suffix(...)` rendering a `6px` `#FE8604` circle with `debug_selector(|| "settings-attention".into())` instead of `"Settings  •"`.
    - Right workspace container: `div().debug_selector(|| "main-workspace".into()).flex_1().h_full().min_w_0().rounded_tl(px(10.)).border_t_1().border_l_1().border_color(p.border).bg(p.workspace).overflow_hidden().child(content)`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p daymark-app ui::main_window::tests`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/main.rs crates/app/src/ui/main_window.rs
git commit -m "feat(ui): add integrated TitleBar, icon Sidebar, and inset workspace"
```

---

### Task 3: Redesign `Today`, `Upcoming`, and `TaskRow`

**Files:**
- Modify: `crates/app/src/ui/tasks_view.rs:464-617`
- Modify: `crates/app/src/ui/task_row.rs:127-331`

**Interfaces:**
- Consumes: `palette(cx)`, `view_header`, `section_header`, `empty_state`, `hairline` from `ui/mod.rs` and `ui/primitives.rs`; `Kbd` (`gpui_component::Kbd`), `IconName::{Plus, ChevronRight, ChevronDown, Ellipsis, ExternalLink, CircleCheck}`
- Preserves: `carry_badge` (`"↻N"`), `day_label`, `debug_selector`s (`row-<title>`, `check-<title>`, `wrap-up`, `tasks-error`, `day-<day>`)

- [ ] **Step 1: Write failing GPUI tests in `crates/app/src/ui/tasks_view.rs`**

Add `#[gpui::test]` tests:
- `empty_today_shows_empty_state_selector`: opens `TasksView` with no tasks, draws, and asserts `cx.debug_bounds("today-empty").is_some()` and `cx.debug_bounds("today-add-bar").is_some()`.
- `narrow_window_keeps_long_title_row_actions_bounded`: opens `TasksView` in a `760x520` window (or narrow container), adds a 140-character task title, draws, and asserts `debug_bounds` exist for `row-<title>`, `check-<title>`, and the row's expand/menu actions without panic or zero width.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p daymark-app ui::tasks_view::tests`
Expected: FAIL (`today-empty` / `today-add-bar` not present).

- [ ] **Step 3: Rebuild `TaskRow` (`task_row.rs`) and `TasksView` (`tasks_view.rs`)**

In `crates/app/src/ui/task_row.rs`:
- Keep `carry_badge` and `day_label` unchanged.
- Style `TaskRow::render`: `min_h(px(34.))`, `px_2p5()`, `py_1p5()`, `rounded_md()`, `border_t_2().border_color(gpui::transparent_black())`, `hover(|s| s.bg(p.hover))`, drag-over `border_color(p.accent)`.
- Style `carry_badge` pill with `p.carry_bg` and `p.carry_fg` (`font_family` / tabular feel, `px_1p5`, `py_0p5`, `rounded_sm`, `text_xs`).
- Replace `"▾"` / `"▸"` and `"⋯"` text labels with `Button::new(...).icon(Icon::new(...)).ghost().xsmall()` using `IconName::ChevronDown`, `IconName::ChevronRight`, and `IconName::Ellipsis`. Keep buttons always mounted with muted text color (`p.muted`) at rest; attach `debug_selector`s (`expand-{title}` / `menu-{title}` optional alongside existing `row-{title}` and `check-{title}`).
- Wrap `details_panel` in an elevated inset container (`ml(px(28.))`, `mt_1`, `mb_2`, `p_3`, `rounded_md`, `border_1`, `border_color(p.border)`, `bg(p.elevated)`), adding `IconName::ExternalLink` to the `"Open link"` outline button.

In `crates/app/src/ui/tasks_view.rs`:
- Use `view_header("Today", today, Some(wrap_up_button), cx)` where `"Wrap up day"` uses `.outline().small()`.
- Wrap `add_input` in a `debug_selector(|| "today-add-bar".into())` command bar (`h_flex`, `items_center`, `gap_2`, `px_2p5`, `py_1`, `rounded_md`, `border_1`, `border_color(p.border)`, `bg(p.control)`) with leading `IconName::Plus` (`p.muted`) and trailing `Kbd::new(gpui::Keystroke::parse("enter").unwrap()).outline()`.
- Render `empty_state(IconName::CircleCheck, "Nothing open today", Some("Add a task above or press Ctrl+Alt+Space anywhere.".into()), cx)` with `debug_selector(|| "today-empty".into())` when `self.snapshot.open.is_empty()`.
- Update `Done today` toggle to use `IconName::ChevronDown` / `IconName::ChevronRight` + label + tabular count badge.
- Update `render_upcoming` headers to use `section_header`-style day rows with `1px` `p.subtle_divider`, drag-over accent highlight, and quiet `"Nothing planned"` text.

- [ ] **Step 4: Run all `tasks_view` and `task_row` tests**

Run: `cargo test -p daymark-app ui::tasks_view ui::task_row`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/ui/tasks_view.rs crates/app/src/ui/task_row.rs
git commit -m "feat(ui): redesign Today, Upcoming, and TaskRow in Obsidian & Amber"
```

---

### Task 4: Redesign `BoardView` and `GhSetup`

**Files:**
- Modify: `crates/app/src/ui/board.rs:246-840`
- Modify: `crates/app/src/ui/gh_setup.rs:144-187`

**Interfaces:**
- Consumes: `palette(cx)`, `view_header`, `section_header`, `empty_state`, `status_dot`, `status_pill`, `callout_banner` from `ui/mod.rs` and `ui/primitives.rs`; `IconName::{RefreshCw, Github, GitPullRequest}`
- Preserves: every `debug_selector` (`board-header`, `board-connecting`, `board-refresh`, `board-empty`, `board-store-error`, `waiting-<i>`, `pr-<i>`, `deploy-<i>`, `deploy-<i>-history`, `waiting-error`, `waiting-empty`, `my-prs-error`, `my-prs-empty`, `deploys-note-<i>`, `deploy-error-<i>`, `gh-setup`, `gh-try-again`), and test helpers (`BoardView::row_counts`, `ci_chips`, `setup_message`, `showing_setup`).

- [ ] **Step 1: Write failing GPUI test in `crates/app/src/ui/board.rs`**

Add `#[gpui::test]` test:
- `board_renders_narrow_long_pr_title_with_status_pills_and_history_dots`: populates `waiting`, `my_prs`, and `deploys` (with 5 runs) in a `760x520` window, draws, and asserts `debug_bounds` exist for `waiting-0`, `pr-0`, `deploy-0`, `deploy-0-history`, and `deploy-0-dot-0` (the first circular history dot replacing text glyphs), and `view.read_with(cx, |v, cx| v.ci_chips(cx))` still matches expected text.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p daymark-app ui::board::tests::board_renders_narrow_long_pr_title_with_status_pills_and_history_dots`
Expected: FAIL (`deploy-0-dot-0` selector not present yet).

- [ ] **Step 3: Redesign `BoardView` (`board.rs`) and `GhSetup` (`gh_setup.rs`)**

In `crates/app/src/ui/board.rs`:
- Replace `Tag` chips in `chip(...)` with `status_pill(text, tone_dot_color(tone, &p), cx)` (`1px` subtle border, `bg(p.elevated)`, `6px` semantic dot, concise label). Keep `ci_chip`, `review_chip`, `run_chip`, `run_dot` and test helper `ci_chips` intact so test assertions match.
- Replace Unicode marks inside `deploy-<i>-history` with `6px` circular dots (`status_dot(dot_color(tone))`) spaced `4px` apart (`gap_1`), tagging each dot `debug_selector(move || format!("deploy-{i}-dot-{j}"))`.
- In `row(...)`: `min_h(px(34.))`, `px_2p5()`, `py_1p5()`, `rounded_md()`, `hover(|s| s.bg(p.hover))`, muted monospace-styled `reference`, truncated `title`, `chips`, and right-aligned `when` timestamp.
- In `render_header`: use `RefreshCw` icon on the `Refresh` outline button (`board-refresh`), quiet status indicator for `board-connecting`, and amber-tinted `status_pill` for `header.limited`.
- Use `section_header` for `Waiting on you`, `Your PRs`, and `Deploys` (`max_w(px(900.))`), and `callout_banner` for `board-store-error` and per-section errors.

In `crates/app/src/ui/gh_setup.rs`:
- Wrap `gh-setup` in an elevated `1px` bordered card (`max_w(px(560.))`, `p_6`, `rounded_lg`, `border_1`, `border_color(p.border)`, `bg(p.elevated)`) with `IconName::Github`, clean step typography, monospace styling for CLI commands (`winget install GitHub.cli`, `gh auth login`, `gh auth status`), and `gh-try-again` primary button. Preserve `GhSetup::message(cx)`.

- [ ] **Step 4: Run all `board` tests**

Run: `cargo test -p daymark-app ui::board::tests`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/ui/board.rs crates/app/src/ui/gh_setup.rs
git commit -m "feat(ui): redesign BoardView and GhSetup with status dots and Linear sections"
```

---

### Task 5: Redesign `BriefingView` and `SettingsView`

**Files:**
- Modify: `crates/app/src/ui/briefing.rs:420-610`
- Modify: `crates/app/src/ui/settings_view.rs:328-450`

**Interfaces:**
- Consumes: `palette(cx)`, `hairline`, `view_header`, `section_header`, `empty_state`, `callout_banner` from `ui/mod.rs` and `ui/primitives.rs`; `IconName::{Copy, Check, FileText}`
- Preserves: every `debug_selector` (`history-<day>`, `history-error`, `briefing-title`, `briefing-copied`, `briefing-copy`, `briefing-dismiss`, `briefing-error`, `unavailable-<title>`, `<title>: <line>`, `<title>: <text>`) and `SettingsView` hint text (`"Active: ..."`).

- [ ] **Step 1: Write failing GPUI tests in `briefing.rs` and `settings_view.rs`**

- In `briefing.rs`: `briefing_renders_sections_and_copy_state` verifying `briefing-title`, `briefing-copy`, `briefing-dismiss`, and after clicking `briefing-copy`, `briefing-copied` is visible.
- In `settings_view.rs`: `settings_renders_grouped_sections_and_problem_callouts` setting `problems.settings = Some("bad toml".into())`, opening `SettingsView`, drawing, and asserting `debug_bounds("settings-problem-banner").is_some()` and `hotkey_hint` returns `"Active: Ctrl+Alt+Space"`.

- [ ] **Step 2: Run tests to verify new assertions fail**

Run: `cargo test -p daymark-app ui::briefing::tests ui::settings_view::tests`
Expected: FAIL (`settings-problem-banner` not present).

- [ ] **Step 3: Redesign `BriefingView` (`briefing.rs`) and `SettingsView` (`settings_view.rs`)**

In `crates/app/src/ui/briefing.rs`:
- History rail (`200px`, `border_r_1().border_color(p.border)`, `p_3`, `gap_1`): uppercase/small muted `"Past briefings"` header, compact date buttons (`px_2p5`, `py_1p5`, `rounded_md`) with `p.active` background and a `2px` `#FE8604` left indicator bar when selected.
- Document pane (`max_w(px(720.))`, `p_6`, `gap_5`):
  - Header with `briefing-title`, date subtitle, `"Copied"` pill with `IconName::Check`, `"Copy as Markdown"` outline button with `IconName::Copy`, and `"Dismiss"` primary button.
  - Each `Part` in `sections(briefing)` rendered as a clean block with `section_header`-style title + `1px` `p.subtle_divider`, `5px` circular bullet markers (`#22C55E` on `Done`/`Merged`, `#FE8604` on `Carried over`/`Today`) next to each item (preserving `debug_selector`s), and quiet muted/italic empty & unavailable lines.
  - Use `empty_state(IconName::FileText, "No briefing yet", Some(NOTHING_YET.into()), cx)` when `Shown::Nothing`.

In `crates/app/src/ui/settings_view.rs`:
- Render `max_w(px(720.))`, `p_6`, `gap_5` container with `view_header("Settings", "Preferences and GitHub watch list", None, cx)`.
- Render `problems.settings`, `problems.github`, and `problems.logging` using `callout_banner(...)`, attaching `debug_selector(|| "settings-problem-banner".into())` on the settings error banner.
- Group fields into three sections separated by `hairline(cx)` with `section_header`-style titles:
  1. **General:** `Day starts at (hour, 0-23)` + `Start with Windows` `Switch`.
  2. **Quick Capture:** `Quick-capture hotkey` + `hotkey_hint`.
  3. **GitHub:** `GitHub poll interval (seconds, at least 60)` + `Watched repositories` `Textarea`.
- Keep Save button (`Button::new("save-settings").primary()`) and `Note::Info` / `Note::Error` feedback clean at the bottom.

- [ ] **Step 4: Run all `briefing` and `settings_view` tests**

Run: `cargo test -p daymark-app ui::briefing::tests ui::settings_view::tests`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/ui/briefing.rs crates/app/src/ui/settings_view.rs
git commit -m "feat(ui): redesign BriefingView and SettingsView"
```

---

### Task 6: Redesign Quick Capture Command-Bar Popup (`CaptureView`)

**Files:**
- Modify: `crates/app/src/ui/capture.rs:27-345`

**Interfaces:**
- Consumes: `palette(cx)`, `hairline` from `ui/mod.rs` and `ui/primitives.rs`; `Kbd` (`gpui_component::Kbd`), `IconName::Sunrise`
- Preserves: pre-created hidden `WindowKind::PopUp` architecture, `TaskAdded` event, `IndentInline`/`OutdentInline`/`Escape` handling, `capture` root id, and `~16 ms` show latency.

- [ ] **Step 1: Write failing GPUI test in `crates/app/src/ui/capture.rs`**

Add `#[gpui::test]` test:
- `capture_renders_command_frame_and_toggles_target_without_breaking_esc`: opens `CaptureView`, draws, asserts `cx.debug_bounds("capture-frame").is_some()` and `cx.debug_bounds("capture-target").is_some()`, dispatches `IndentInline` (`Tab` target toggle) to switch to `Tomorrow`, then dispatches `Escape` and verifies text clears and `target` resets to `Today`.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p daymark-app ui::capture::tests`
Expected: FAIL (`capture-frame` / `capture-target` not present).

- [ ] **Step 3: Redesign `CaptureView::render` and `HEIGHT`**

- Update `HEIGHT` from `96.` to `104.` in `crates/app/src/ui/capture.rs` (keep `WIDTH = 560.`).
- Style `CaptureView::render` as a `1px` bordered command-bar card (`debug_selector(|| "capture-frame".into())`, `border_1`, `border_color(p.border)`, `bg(p.workspace)`, `rounded_lg`, `overflow_hidden`).
- Top input row (`px_3p5`, `py_2p5`, `gap_2p5`, `items_center`): `Icon::new(IconName::Sunrise)` in `p.accent` (`15px`), `div().flex_1().child(Input::new(&self.input))`, and `capture-target` pill (`Today` in `p.elevated` + `1px` `p.border` + `p.muted`; `Tomorrow` in `#FE8604` + `#090B0F` text; clickable to toggle too).
- `hairline(cx)` separator, then compact footer (`px_3p5`, `py_1p5`, `bg(p.chrome)`): if `self.error` is `Some(e)`, show danger text; otherwise show `Kbd` keycaps (`enter` add, `tab` switch day, `esc` close) with muted labels.

- [ ] **Step 4: Run all `capture` tests**

Run: `cargo test -p daymark-app ui::capture::tests`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/ui/capture.rs
git commit -m "feat(ui): restyle Quick Capture as a command-bar popup"
```

---

### Task 7: Full Workspace Verification and Visual Check

**Files:**
- Verify: entire workspace (`crates/core`, `crates/store`, `crates/github`, `crates/app`, `xtask`)

- [ ] **Step 1: Run full workspace tests and clippy**

Run:
- `cargo test --workspace`
- `cargo clippy --workspace --all-targets -- -D warnings`
Expected: All tests PASS with 0 failures and 0 clippy warnings.

- [ ] **Step 2: Build and inspect Windows 11 Dark and Light modes**

Run: `cargo run -p daymark-app`
Verify visually across all 5 views (`Today`, `Upcoming`, `Board`, `Briefings`, `Settings`), `GhSetup` (if `gh` disconnected), and Quick Capture (`Ctrl+Alt+Space`):
- Integrated `TitleBar` min/max/close buttons render cleanly and closing hides to tray.
- Dark mode (`#090B0F` chrome, `#101218` inset workspace, `#FE8604` focus/primary) and Windows Light mode (`#F3F4F7` chrome, `#FFFFFF` inset workspace, readable `#090B0F` on `#FE8604` primary buttons) both switch cleanly on system appearance change.
- Minimum window size `760x520` shows no clipped buttons or broken horizontal scrolling.
