//! One task row: a checkbox, the title (double-click to rename), a `↻N` badge, an expand arrow
//! for notes and link, and a menu. Open rows can be dragged onto another row to reorder.
//!
//! The row is rebuilt every frame, so it holds no state of its own. Editors (rename, notes,
//! link) live in [`TasksView`] and are handed in.

use daymark_core::{Task, TaskId, TaskStatus};
use gpui::{
    div, prelude::*, px, App, ClickEvent, Context, Entity, FontWeight, SharedString, WeakEntity,
    Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::date_picker::{DatePicker, DatePickerState};
use gpui_component::input::{Escape, Input, InputState, Textarea, TextareaState};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit_assets::IconName;
use jiff::{civil::Date, ToSpan};

use super::tasks_view::TasksView;
use super::{palette, UiPalette};

/// The `↻N` badge for a task carried over `N` times, if any.
pub fn carry_badge(task: &Task) -> Option<SharedString> {
    (task.carried_over > 0).then(|| format!("↻{}", task.carried_over).into())
}

/// "Today", "Tomorrow", or a short date such as "Wed 4 Mar".
pub fn day_label(day: Date, today: Date) -> SharedString {
    if day == today {
        "Today".into()
    } else if Some(day) == today.checked_add(1.day()).ok() {
        "Tomorrow".into()
    } else {
        day.strftime("%a %-d %b").to_string().into()
    }
}

/// The editors of an expanded row.
#[derive(Clone)]
pub struct Details {
    /// Free-form notes.
    pub notes: Entity<TextareaState>,
    /// The link, opened in the browser.
    pub link: Entity<InputState>,
    /// "Move to": picking a date moves the task to that day.
    pub day: Entity<DatePickerState>,
}

/// What a dragged row carries.
#[derive(Clone)]
pub struct DraggedTask {
    /// The dragged task.
    pub id: TaskId,
    title: SharedString,
}

/// The floating label under the cursor while a row is dragged.
struct DragPreview {
    title: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(p.accent)
            .bg(p.elevated)
            .text_color(p.text)
            .child(self.title.clone())
    }
}

/// A task row.
#[derive(IntoElement)]
pub struct TaskRow {
    task: Task,
    view: WeakEntity<TasksView>,
    today: Date,
    rename: Option<Entity<InputState>>,
    details: Option<Details>,
    show_date: bool,
}

impl TaskRow {
    /// A row for `task`, acting on `view`. `today` is the current app day.
    pub fn new(task: Task, view: WeakEntity<TasksView>, today: Date) -> TaskRow {
        TaskRow {
            task,
            view,
            today,
            rename: None,
            details: None,
            show_date: false,
        }
    }

    /// Shows the task's date on the row (rows outside a day group).
    pub fn show_date(mut self, show: bool) -> TaskRow {
        self.show_date = show;
        self
    }

    /// Shows `input` in place of the title (the row is being renamed).
    pub fn rename(mut self, input: Option<Entity<InputState>>) -> TaskRow {
        self.rename = input;
        self
    }

    /// Shows the notes and link editors under the row.
    pub fn details(mut self, details: Option<Details>) -> TaskRow {
        self.details = details;
        self
    }
}

/// Runs `f` on the view if it still exists.
fn with_view(
    view: &WeakEntity<TasksView>,
    cx: &mut App,
    f: impl FnOnce(&mut TasksView, &mut Context<TasksView>),
) {
    let _ = view.update(cx, f);
}

impl RenderOnce for TaskRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let TaskRow {
            task,
            view,
            today,
            rename,
            details,
            show_date,
        } = self;
        let id = task.id;
        let key = id.0.simple().to_string();
        let open = task.status == TaskStatus::Open;
        let p = palette(cx);
        let mono = cx.theme().mono_font_family.clone();

        let checkbox = Checkbox::new(SharedString::from(format!("check-{key}")))
            .checked(!open)
            .accessibility_label("Done")
            .on_click({
                let view = view.clone();
                move |checked, _, cx| with_view(&view, cx, |v, cx| v.set_done(id, *checked, cx))
            });

        let title = match rename {
            Some(input) => div()
                .flex_1()
                .min_w_0()
                // The input passes on an Escape it has no use for: cancel the rename.
                .on_action({
                    let view = view.clone();
                    move |_: &Escape, _, cx| with_view(&view, cx, |v, cx| v.cancel_rename(cx))
                })
                .child(Input::new(&input).small())
                .into_any_element(),
            None => div()
                .id(SharedString::from(format!("title-{key}")))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.5))
                .text_color(p.text)
                .when(!open, |d| {
                    d.line_through().text_color(p.muted).opacity(0.75)
                })
                .child(task.title.clone())
                .when(open, |d| {
                    let view = view.clone();
                    d.on_click(move |ev: &ClickEvent, window, cx| {
                        if ev.click_count() >= 2 {
                            with_view(&view, cx, |v, cx| v.start_rename(id, window, cx));
                        }
                    })
                })
                .into_any_element(),
        };

        let date = show_date.then(|| {
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(p.muted)
                .child(day_label(task.day, today))
        });
        let badge = carry_badge(&task).map(|text| {
            div()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(p.carry_bg)
                .text_color(p.carry_fg)
                .font_family(mono)
                .text_xs()
                .child(text)
        });

        let expand_icon = if details.is_some() {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let expand = div()
            .flex_shrink_0()
            .debug_selector(|| format!("expand-{}", task.title))
            .child(
                Button::new(SharedString::from(format!("expand-{key}")))
                    .icon(Icon::new(expand_icon).size(px(14.)))
                    .ghost()
                    .xsmall()
                    .text_color(p.muted)
                    .tooltip("Notes and link")
                    .on_click({
                        let view = view.clone();
                        move |_, window, cx| {
                            with_view(&view, cx, |v, cx| v.toggle_details(id, window, cx))
                        }
                    }),
            );

        let menu = open.then(|| {
            div()
                .flex_shrink_0()
                .debug_selector(|| format!("menu-{}", task.title))
                .child(row_menu(&key, &task, &view, &p))
        });

        let mut row = h_flex()
            .id(SharedString::from(format!("row-{key}")))
            .w_full()
            .min_h(px(34.))
            .items_center()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .border_t_2()
            .border_color(gpui::transparent_black())
            .hover(move |s| s.bg(p.hover))
            // Selectors exist only in test builds; tests find rows by title.
            .debug_selector(|| format!("row-{}", task.title))
            .child(
                div()
                    .flex_shrink_0()
                    .debug_selector(|| format!("check-{}", task.title))
                    .child(checkbox),
            )
            .child(title)
            .children(date)
            .children(badge)
            .child(expand)
            .children(menu);
        if open {
            let (day, position) = (task.day, task.position);
            let title: SharedString = task.title.clone().into();
            row = row
                .on_drag(DraggedTask { id, title }, |dragged, _, _, cx| {
                    cx.new(|_| DragPreview {
                        title: dragged.title.clone(),
                    })
                })
                .drag_over::<DraggedTask>(move |s, _, _, _| s.border_color(p.accent))
                .on_drop({
                    let view = view.clone();
                    move |dragged: &DraggedTask, _, cx| {
                        with_view(&view, cx, |v, cx| {
                            v.drop_onto(dragged.id, day, position, cx)
                        })
                    }
                });
        }

        v_flex()
            .child(row)
            .children(details.map(|d| details_panel(&key, id, &d, &view, &p)))
    }
}

/// The ⋯ menu: Move to tomorrow, Pick day (opens the date picker in the details), Drop.
fn row_menu(
    key: &str,
    task: &Task,
    view: &WeakEntity<TasksView>,
    p: &UiPalette,
) -> impl IntoElement {
    let id = task.id;
    let view = view.clone();
    Button::new(SharedString::from(format!("menu-{key}")))
        .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
        .ghost()
        .xsmall()
        .text_color(p.muted)
        .tooltip("More")
        .dropdown_menu(move |menu, _, _| {
            let tomorrow = view.clone();
            let picker = view.clone();
            let dropper = view.clone();
            menu.item(
                PopupMenuItem::new("Move to tomorrow").on_click(move |_, _, cx| {
                    with_view(&tomorrow, cx, |v, cx| v.move_to_tomorrow(id, cx))
                }),
            )
            .item(
                PopupMenuItem::new("Pick day...").on_click(move |_, window, cx| {
                    with_view(&picker, cx, |v, cx| v.pick_day(id, window, cx))
                }),
            )
            .separator()
            .item(
                PopupMenuItem::new("Drop")
                    .on_click(move |_, _, cx| with_view(&dropper, cx, |v, cx| v.drop_task(id, cx))),
            )
        })
}

/// Notes and link editors with Open and Save.
fn details_panel(
    key: &str,
    id: TaskId,
    details: &Details,
    view: &WeakEntity<TasksView>,
    p: &UiPalette,
) -> impl IntoElement {
    v_flex()
        .ml(px(28.))
        .mt_1()
        .mb_2()
        .p_3()
        .gap_2p5()
        .rounded_md()
        .border_1()
        .border_color(p.border)
        .bg(p.elevated)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.muted)
                        .child("Move to"),
                )
                .child(div().w(px(200.)).child(DatePicker::new(&details.day))),
        )
        .child(Textarea::new(&details.notes).small())
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&details.link).small()),
                )
                .child(
                    Button::new(SharedString::from(format!("open-{key}")))
                        .icon(Icon::new(IconName::ExternalLink).size(px(13.)))
                        .label("Open link")
                        .outline()
                        .small()
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| with_view(&view, cx, |v, cx| v.open_link(id, cx))
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("save-{key}")))
                        .label("Save")
                        .primary()
                        .small()
                        .on_click({
                            let view = view.clone();
                            move |_, _, cx| with_view(&view, cx, |v, cx| v.save_details(id, cx))
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn badge_only_when_carried_over() {
        let mut t = Task::new("x", date(2026, 3, 2), 0, jiff::Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(carry_badge(&t), None);
        t.carried_over = 3;
        assert_eq!(carry_badge(&t).as_deref(), Some("↻3"));
    }

    #[test]
    fn day_labels() {
        let today = date(2026, 3, 2);
        assert_eq!(day_label(today, today), "Today");
        assert_eq!(day_label(date(2026, 3, 3), today), "Tomorrow");
        assert_eq!(day_label(date(2026, 3, 4), today), "Wed 4 Mar");
    }
}
