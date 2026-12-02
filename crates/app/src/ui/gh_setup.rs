//! The GitHub setup screen, shown on the Board while GitHub is not connected, and the one
//! function that connects (used at startup and by "Try again").

use std::sync::Arc;
use std::time::Duration;

use daymark_github::{GhError, GitHubSource};
use gpui::{div, prelude::*, px, App, Context, FontWeight, SharedString, Subscription, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit_assets::IconName;

use super::{palette, GhConnector, UiDeps, UiPalette};
use crate::runtime::Rt;

/// Longest wait for `gh auth token` before giving up on this attempt.
pub const GH_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(20);

/// Runs `connector` (token discovery through `gh`, then the client) on the runtime's blocking
/// pool, never on the UI thread, and gives up waiting after [`GH_DISCOVERY_TIMEOUT`].
pub async fn connect_github(
    rt: Rt,
    connector: GhConnector,
) -> Result<Arc<dyn GitHubSource>, GhError> {
    match rt
        .run_blocking(GH_DISCOVERY_TIMEOUT, move || connector())
        .await
    {
        Ok(Some(result)) => result,
        Ok(None) => Err(GhError::Network(format!(
            "gh did not answer within {} s",
            GH_DISCOVERY_TIMEOUT.as_secs()
        ))),
        Err(e) => Err(GhError::Network(format!("token discovery failed: {e}"))),
    }
}

/// What the screen says for `problem`: a heading and the lines under it.
fn guidance(problem: &GhError) -> (&'static str, Vec<String>) {
    const WHY: &str = "Daymark reads GitHub through your GitHub CLI login.";
    match problem {
        GhError::GhMissing => (
            "Install the GitHub CLI",
            vec![
                WHY.to_string(),
                "Install GitHub CLI: winget install GitHub.cli".to_string(),
                "Then run: gh auth login".to_string(),
                "Choose Try again when you are done.".to_string(),
            ],
        ),
        GhError::NotLoggedIn => (
            "Sign in to GitHub",
            vec![
                WHY.to_string(),
                "Run: gh auth login".to_string(),
                "Choose Try again when you are done.".to_string(),
            ],
        ),
        other => (
            "GitHub is not connected",
            vec![
                other.to_string(),
                "Check that `gh auth status` works in a terminal, then choose Try again."
                    .to_string(),
            ],
        ),
    }
}

/// The setup screen. It shows while `Problems::github` is set and clears it once "Try again"
/// connects.
pub struct GhSetup {
    deps: UiDeps,
    /// A "Try again" is running.
    connecting: bool,
    _problems: Subscription,
}

impl GhSetup {
    /// Creates the screen.
    pub fn new(deps: UiDeps, cx: &mut Context<Self>) -> GhSetup {
        let problems = cx.observe(&deps.problems, |_, _, cx| cx.notify());
        GhSetup {
            deps,
            connecting: false,
            _problems: problems,
        }
    }

    /// Runs token discovery again off the UI thread. On success the engine gets the client,
    /// the problem clears, the board refreshes and the poll loop resumes; on failure the new
    /// error replaces the old one. Ignored while an attempt is running.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        if self.connecting {
            return;
        }
        self.connecting = true;
        cx.notify();
        let UiDeps {
            rt,
            engine,
            connect_gh,
            ..
        } = self.deps.clone();
        cx.spawn(async move |this, cx| {
            let connected = match connect_github(rt.clone(), connect_gh).await {
                // The engine's locks are only taken on the runtime.
                Ok(source) => rt
                    .run(async move { engine.set_github(Some(source)) })
                    .await
                    .map_err(|e| GhError::Network(e.to_string())),
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| this.finish(connected, cx));
        })
        .detach();
    }

    fn finish(&mut self, connected: Result<(), GhError>, cx: &mut Context<Self>) {
        self.connecting = false;
        let problem = connected.err();
        match &problem {
            None => tracing::info!("GitHub connected"),
            Some(e) => tracing::warn!("GitHub still not connected: {e}"),
        }
        let ok = problem.is_none();
        self.deps.problems.update(cx, |p, cx| {
            p.github = problem;
            cx.notify();
        });
        if ok {
            self.deps.board.update(cx, |m, cx| drop(m.refresh(cx)));
            // The poll loop pauses while GitHub is missing; this resumes it. Its first refresh
            // joins the one just started rather than repeating it.
            self.deps.wake_board.notify_one();
        }
        cx.notify();
    }

    fn lines(&self, cx: &App) -> Option<(&'static str, Vec<String>)> {
        self.deps.problems.read(cx).github.as_ref().map(guidance)
    }
}

fn code_chip(cmd: &str, mono: &SharedString, p: &UiPalette) -> gpui::Div {
    div()
        .px_1p5()
        .py(px(1.))
        .rounded_sm()
        .border_1()
        .border_color(p.border)
        .bg(p.control)
        .font_family(mono.clone())
        .text_size(px(12.))
        .text_color(p.text)
        .child(cmd.to_string())
}

fn render_step_line(line: String, mono: &SharedString, p: &UiPalette) -> gpui::AnyElement {
    const COMMANDS: [&str; 3] = [
        "winget install GitHub.cli",
        "gh auth login",
        "gh auth status",
    ];
    for cmd in COMMANDS {
        if let Some(pos) = line.find(cmd) {
            let before = line[..pos].trim_end_matches('`').trim_end().to_string();
            let after = line[pos + cmd.len()..]
                .trim_start_matches('`')
                .trim_start()
                .to_string();
            return h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .text_size(px(13.))
                .text_color(p.muted)
                .when(!before.is_empty(), |r| r.child(before))
                .child(code_chip(cmd, mono, p))
                .when(!after.is_empty(), |r| r.child(after))
                .into_any_element();
        }
    }
    div()
        .text_size(px(13.))
        .text_color(p.muted)
        .child(line)
        .into_any_element()
}

impl Render for GhSetup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mono = cx.theme().mono_font_family.clone();
        let (title, lines) = self
            .lines(cx)
            .unwrap_or(("GitHub is not connected", Vec::new()));
        let connecting = self.connecting;
        div().p_6().child(
            v_flex()
                .id("gh-setup")
                .debug_selector(|| "gh-setup".into())
                .max_w(px(560.))
                .p_6()
                .gap_4()
                .rounded_lg()
                .border_1()
                .border_color(p.border)
                .bg(p.elevated)
                .child(
                    h_flex()
                        .items_center()
                        .gap_2p5()
                        .child(
                            h_flex()
                                .size(px(30.))
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .border_1()
                                .border_color(p.border)
                                .bg(p.control)
                                .child(
                                    Icon::new(IconName::Github).size(px(16.)).text_color(p.text),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(title),
                        ),
                )
                .child(
                    v_flex().gap_2().children(
                        lines
                            .into_iter()
                            .map(|line| render_step_line(line, &mono, &p)),
                    ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .pt_1()
                        .child(
                            div().debug_selector(|| "gh-try-again".into()).child(
                                Button::new("gh-try-again")
                                    .primary()
                                    .small()
                                    .label("Try again")
                                    .loading(connecting)
                                    .disabled(connecting)
                                    .on_click(cx.listener(|this, _, _, cx| this.try_again(cx))),
                            ),
                        )
                        .when(connecting, |row| {
                            row.child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(p.muted)
                                    .child("Checking gh..."),
                            )
                        }),
                ),
        )
    }
}

#[cfg(test)]
impl GhSetup {
    /// Everything the screen says, one line each.
    pub fn message(&self, cx: &App) -> String {
        self.lines(cx)
            .map(|(title, lines)| format!("{title}\n{}", lines.join("\n")))
            .unwrap_or_default()
    }
}
