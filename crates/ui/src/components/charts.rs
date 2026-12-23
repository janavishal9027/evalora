//! Charts drawn with plain elements: they scale with the page, need no script,
//! and offer the same numbers as a table.

use dioxus::prelude::*;
use evalora_domain::api::Count;

use super::{Button, Icon, Look};

#[derive(Clone, PartialEq)]
pub struct Series {
    pub name: &'static str,
    /// Which of the theme's series colors, from 1 to 5. A measure keeps its color everywhere.
    pub color: u8,
    pub values: Vec<i64>,
}

/// The highest gridline: four equal steps of a round size.
fn scale(highest: i64) -> i64 {
    let mut unit = 1;
    loop {
        for step in [1, 2, 5] {
            if step * unit * 4 >= highest {
                return step * unit * 4;
            }
        }
        unit *= 10;
    }
}

/// Daily bars. All series share one axis, so they must have the same unit.
#[component]
pub fn BarChart(title: String, days: Vec<String>, series: Vec<Series>) -> Element {
    let mut table = use_signal(|| false);
    let top = scale(series.iter().flat_map(|line| &line.values).copied().max().unwrap_or(0));
    let label_every = days.len().div_ceil(7).max(1);
    let total = |line: &Series| line.values.iter().sum::<i64>();
    let empty = series.iter().all(|line| total(line) == 0);
    rsx! {
        section { class: "rounded-lg border border-line bg-surface p-5", "aria-label": "{title}",
            div { class: "mb-4 flex items-center justify-between gap-3",
                h2 { class: "text-base", "{title}" }
                div { class: "flex items-center gap-3",
                    if series.len() > 1 {
                        for line in &series {
                            span { key: "{line.name}", class: "flex items-center gap-1.5 text-xs text-soft",
                                span { class: "size-2.5 rounded-xs", style: "background:var(--series-{line.color})" }
                                "{line.name}"
                            }
                        }
                    }
                    Button {
                        look: Look::Quiet,
                        small: true,
                        icon: if table() { Icon::Trend } else { Icon::Table },
                        label: if table() { "Show chart" } else { "Show table" },
                        onclick: move |_| table.toggle(),
                    }
                }
            }
            if table() {
                div { class: "h-52 overflow-y-auto",
                    table { class: "w-full text-left",
                        thead { class: "sticky top-0 bg-surface text-xs text-soft",
                            tr {
                                th { class: "py-1 font-medium", "Day" }
                                for line in &series {
                                    th { key: "{line.name}", class: "py-1 text-right font-medium", "{line.name}" }
                                }
                            }
                        }
                        tbody { class: "tabular-nums",
                            for (index , day) in days.iter().enumerate() {
                                tr { key: "{day}", class: "border-t border-line",
                                    td { class: "py-1", "{day}" }
                                    for line in &series {
                                        td { key: "{line.name}", class: "py-1 text-right", "{line.values[index]}" }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                div { class: "flex h-52 gap-2",
                    div { class: "flex w-7 flex-col justify-between pb-5 text-right text-[11px] leading-none text-soft tabular-nums", "aria-hidden": "true",
                        for step in (0..=4).rev() {
                            span { key: "{step}", "{top / 4 * step}" }
                        }
                    }
                    div { class: "relative min-w-0 flex-1",
                        div { class: "absolute inset-x-0 top-1 bottom-6 flex flex-col justify-between", "aria-hidden": "true",
                            for step in 0..5 {
                                span { key: "{step}", class: "h-px bg-line" }
                            }
                        }
                        if empty {
                            p { class: "absolute inset-0 grid place-items-center pb-6 text-soft", span { class: "bg-surface px-2", "No activity in this period" } }
                        }
                        ul { class: "absolute inset-x-0 top-1 bottom-0 flex gap-0.5",
                            for (index , day) in days.iter().enumerate() {
                                li { key: "{day}", tabindex: "0", class: "group relative flex min-w-0 flex-1 flex-col outline-none",
                                    div { class: "flex flex-1 items-end justify-center gap-0.5 rounded-sm group-hover:bg-raised/60 group-focus:bg-raised/60",
                                        for line in &series {
                                            span {
                                                key: "{line.name}",
                                                class: "w-full max-w-6 rounded-t",
                                                style: "height:{line.values[index] as f64 / top as f64 * 100.0}%;background:var(--series-{line.color})",
                                            }
                                        }
                                    }
                                    span { class: "h-6 overflow-visible pt-2 text-center text-[11px] leading-none whitespace-nowrap text-soft",
                                        if index % label_every == 0 { "{day}" }
                                    }
                                    div { class: "pointer-events-none absolute bottom-full left-1/2 z-10 mb-1 hidden -translate-x-1/2 rounded-md border border-line bg-surface px-2.5 py-1.5 text-xs whitespace-nowrap shadow-float group-hover:block group-focus:block", role: "tooltip",
                                        p { class: "text-soft", "{day}" }
                                        for line in &series {
                                            p { key: "{line.name}", class: "flex items-center gap-1.5",
                                                span { class: "size-2 rounded-xs", style: "background:var(--series-{line.color})" }
                                                "{line.name}: "
                                                strong { "{line.values[index]}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Named amounts, largest first. Every bar is labelled, so one color is enough.
#[component]
pub fn Breakdown(title: String, items: Vec<Count>, color: u8) -> Element {
    let total: i64 = items.iter().map(|item| item.count).sum();
    let highest = items.iter().map(|item| item.count).max().unwrap_or(0).max(1);
    rsx! {
        section { class: "rounded-lg border border-line bg-surface p-5",
            h2 { class: "mb-4 text-base", "{title}" }
            if total == 0 {
                p { class: "py-6 text-center text-soft", "Nothing to show yet" }
            } else {
                dl { class: "grid gap-3",
                    for item in items {
                        div { key: "{item.label}",
                            div { class: "mb-1 flex justify-between gap-3",
                                dt { "{item.label}" }
                                dd { class: "text-soft tabular-nums", "{item.count} ({item.count * 100 / total}%)" }
                            }
                            div { class: "h-2 rounded-full bg-raised", "aria-hidden": "true",
                                div { class: "h-full rounded-full", style: "width:{item.count * 100 / highest}%;background:var(--series-{color})" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::scale;

    #[test]
    fn axes_end_on_round_numbers() {
        assert_eq!([0, 3, 4, 5, 13, 28, 90].map(scale), [4, 4, 4, 8, 20, 40, 200]);
    }
}
