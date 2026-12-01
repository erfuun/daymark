//! Shared Linear-inspired layout primitives built on [`UiPalette`](super::UiPalette).

use gpui::{div, prelude::*, px, AnyElement, App, Div, FontWeight, Hsla, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Icon};

use super::palette;

/// A `1px` horizontal hairline divider using the theme's subtle divider token.
pub(crate) fn hairline(cx: &App) -> Div {
    let p = palette(cx);
    div().w_full().h(px(1.)).bg(p.subtle_divider)
}

/// Top header for a primary view: `18px` semibold title, `13px` baseline-aligned subtitle, and an
/// optional right-aligned action area, with bottom breathing room before content.
pub(crate) fn view_header(
    title: &'static str,
    subtitle: impl Into<SharedString>,
    right: Option<AnyElement>,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let subtitle: SharedString = subtitle.into();

    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .pb_4()
        .child(
            h_flex()
                .items_baseline()
                .gap_2p5()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(title),
                )
                .when(!subtitle.is_empty(), |this| {
                    this.child(
                        div()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(p.muted)
                            .truncate()
                            .child(subtitle),
                    )
                }),
        )
        .when_some(right, |this, el| {
            this.child(div().flex_shrink_0().child(el))
        })
}

/// Compact monospace numeric badge for section and group counts.
pub(crate) fn count_pill(n: usize, cx: &App) -> Div {
    let p = palette(cx);
    let mono = cx.theme().mono_font_family.clone();

    div()
        .px_1p5()
        .py(px(1.))
        .rounded_sm()
        .bg(p.hover)
        .font_family(mono)
        .text_size(px(11.))
        .text_color(p.muted)
        .child(n.to_string())
}

/// Section header with a `12px` medium muted label, optional count pill, and `1px` bottom hairline.
pub(crate) fn section_header(title: &'static str, count: Option<usize>, cx: &App) -> Div {
    let p = palette(cx);

    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .pb_1p5()
        .border_b_1()
        .border_color(p.subtle_divider)
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child(title),
        )
        .when_some(count, |this, n| this.child(count_pill(n, cx)))
}

/// Quiet empty-state card with a `20px` muted Lucide icon, primary message, and optional hint line.
pub(crate) fn empty_state(
    icon: gpui_kit_assets::IconName,
    title: impl Into<SharedString>,
    hint: Option<SharedString>,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let title: SharedString = title.into();

    v_flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap_1p5()
        .py_8()
        .px_4()
        .rounded_md()
        .border_1()
        .border_color(p.subtle_divider)
        .bg(p.elevated)
        .child(Icon::new(icon).size(px(20.)).text_color(p.muted))
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .child(title),
        )
        .when_some(hint, |this, hint| {
            this.child(div().text_size(px(12.)).text_color(p.muted).child(hint))
        })
}

/// A `6px` circular semantic status dot.
pub(crate) fn status_dot(color: Hsla) -> Div {
    div().size(px(6.)).rounded_full().bg(color).flex_shrink_0()
}

/// Restrained status chip: `1px` border, elevated surface, `6px` semantic dot, and concise label.
pub(crate) fn status_pill(
    label: impl Into<SharedString>,
    dot_color: Hsla,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let label: SharedString = label.into();

    h_flex()
        .items_center()
        .gap_1p5()
        .px_2()
        .py(px(2.))
        .rounded_sm()
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .child(status_dot(dot_color))
        .child(div().text_size(px(11.5)).text_color(p.text).child(label))
}

/// Compact `1px` bordered callout banner tinted with `tone_color`.
pub(crate) fn callout_banner(
    text: impl Into<SharedString>,
    tone_color: Hsla,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let text: SharedString = text.into();

    h_flex()
        .w_full()
        .items_center()
        .gap_2p5()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(tone_color.alpha(0.30))
        .bg(tone_color.alpha(0.10))
        .child(status_dot(tone_color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.5))
                .text_color(p.text)
                .child(text),
        )
}
