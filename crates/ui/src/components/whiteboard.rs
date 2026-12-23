//! The drawing board, in SVG. The domain crate owns shapes, undo and export.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use dioxus::html::geometry::ElementPoint;
use dioxus::prelude::*;
use evalora_domain::whiteboard::{
    ARROW, BACKGROUND, Board, COLORS, Editor, Geometry, HEIGHT, Point, WIDTH, pen_path,
};

use super::{Button, Icon, Look};
use crate::js;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pen,
    Rectangle,
    Ellipse,
    Connector,
    Text,
    Eraser,
}

const TOOLS: &[(Tool, Icon, &str)] = &[
    (Tool::Rectangle, Icon::Square, "Box"),
    (Tool::Ellipse, Icon::Circle, "Ellipse"),
    (Tool::Connector, Icon::Arrow, "Arrow"),
    (Tool::Text, Icon::Type, "Text"),
    (Tool::Pen, Icon::Edit, "Pen"),
    (Tool::Eraser, Icon::Eraser, "Eraser"),
];

/// What is being drawn, before it becomes a shape.
#[derive(Clone, PartialEq)]
enum Draft {
    Stroke(Vec<Point>),
    Span(Point, Point),
    /// A finished outline or a spot for text, waiting for its words.
    Words(Geometry),
}

fn outline(tool: Tool, from: Point, to: Point) -> Geometry {
    match tool {
        Tool::Ellipse => Geometry::Ellipse { from, to, label: String::new() },
        Tool::Connector => Geometry::Connector { from, to, source: None, target: None },
        _ => Geometry::Rectangle { from, to, label: String::new() },
    }
}

#[component]
pub fn Whiteboard(editor: Signal<Editor>, #[props(default)] onchange: EventHandler<()>) -> Element {
    let mut editor = editor;
    let mut tool = use_signal(|| Tool::Rectangle);
    let mut color = use_signal(|| 0_u8);
    let mut draft = use_signal(|| None::<Draft>);
    let mut words = use_signal(String::new);
    let mut width = use_signal(|| f64::from(WIDTH));
    // The shapes change far less often than the pointer moves.
    let shapes = use_memo(move || editor.read().board().markup());

    let at = move |point: ElementPoint| {
        let scale = f64::from(WIDTH) / width().max(1.0);
        Point {
            x: ((point.x * scale) as f32).clamp(0.0, WIDTH),
            y: ((point.y * scale) as f32).clamp(0.0, HEIGHT),
        }
    };
    let mut place_words = move || {
        let Some(Draft::Words(geometry)) = draft.take() else { return };
        let text = words.take().trim().to_owned();
        let geometry = match geometry {
            Geometry::Rectangle { from, to, .. } => Geometry::Rectangle { from, to, label: text },
            Geometry::Ellipse { from, to, .. } => Geometry::Ellipse { from, to, label: text },
            Geometry::Text { at, .. } if !text.is_empty() => Geometry::Text { at, text },
            _ => return,
        };
        editor.write().add(color(), geometry);
        onchange.call(());
    };
    let press = move |event: PointerEvent| {
        event.prevent_default();
        place_words();
        let point = at(event.element_coordinates());
        match tool() {
            Tool::Pen => draft.set(Some(Draft::Stroke(vec![point]))),
            Tool::Text => draft.set(Some(Draft::Words(Geometry::Text { at: point, text: String::new() }))),
            Tool::Eraser => {
                editor.write().erase_at(point);
                onchange.call(());
            }
            _ => draft.set(Some(Draft::Span(point, point))),
        }
    };
    let mut drag = move |event: PointerEvent| {
        let point = at(event.element_coordinates());
        match &mut *draft.write() {
            Some(Draft::Stroke(points)) => points.push(point),
            Some(Draft::Span(_, to)) => *to = point,
            _ => {}
        }
    };
    let mut release = move || {
        let finished = draft.peek().clone();
        match finished {
            Some(Draft::Stroke(points)) => {
                draft.set(None);
                editor.write().add(color(), Geometry::Pen { points });
                onchange.call(());
            }
            Some(Draft::Span(from, to)) => {
                // A click without a drag draws nothing.
                if (from.x - to.x).abs() + (from.y - to.y).abs() < 16.0 {
                    draft.set(None);
                } else if tool() == Tool::Connector {
                    draft.set(None);
                    editor.write().connect(color(), from, to);
                    onchange.call(());
                } else {
                    draft.set(Some(Draft::Words(outline(tool(), from, to))));
                }
            }
            _ => {}
        }
    };

    let ink = COLORS.get(usize::from(color())).copied().unwrap_or(COLORS[0]);
    let drawing = draft();
    let label_at = match &drawing {
        Some(Draft::Words(Geometry::Text { at, .. })) => Some((at.x, at.y, "translate(0,-50%)")),
        Some(Draft::Words(Geometry::Rectangle { from, to, .. } | Geometry::Ellipse { from, to, .. })) => {
            Some(((from.x + to.x) / 2.0, (from.y + to.y) / 2.0, "translate(-50%,-50%)"))
        }
        _ => None,
    };
    let preview = match drawing {
        Some(Draft::Stroke(points)) => Some(Geometry::Pen { points }),
        Some(Draft::Span(from, to)) => Some(outline(tool(), from, to)),
        Some(Draft::Words(geometry)) => Some(geometry),
        None => None,
    };

    rsx! {
        div { class: "overflow-hidden rounded-lg border border-line bg-surface",
            div { class: "flex flex-wrap items-center gap-1 border-b border-line px-2 py-1.5", role: "toolbar", "aria-label": "Drawing tools",
                for (kind , icon , label) in TOOLS.iter().copied() {
                    Button {
                        key: "{label}",
                        look: if tool() == kind { Look::Primary } else { Look::Quiet },
                        small: true,
                        icon,
                        label,
                        onclick: move |_| tool.set(kind),
                    }
                }
                span { class: "mx-1 h-5 w-px bg-line" }
                for (index , value) in COLORS.iter().enumerate() {
                    button {
                        key: "{value}",
                        r#type: "button",
                        class: "size-5 rounded-full border-2 border-transparent aria-pressed:border-ink",
                        style: "background:{value}",
                        "aria-label": "Color {index + 1}",
                        "aria-pressed": usize::from(color()) == index,
                        onclick: move |_| color.set(index as u8),
                    }
                }
                div { class: "ml-auto flex gap-1",
                    Button { look: Look::Quiet, small: true, icon: Icon::Undo, label: "Undo", disabled: !editor.read().can_undo(), onclick: move |_| { editor.write().undo(); onchange.call(()); } }
                    Button { look: Look::Quiet, small: true, icon: Icon::Redo, label: "Redo", disabled: !editor.read().can_redo(), onclick: move |_| { editor.write().redo(); onchange.call(()); } }
                    Button { look: Look::Quiet, small: true, icon: Icon::Trash, label: "Clear the board", disabled: editor.read().board().is_empty(), onclick: move |_| { editor.write().clear(); onchange.call(()); } }
                    Button { look: Look::Quiet, small: true, icon: Icon::Download, label: "Export as SVG", disabled: editor.read().board().is_empty(), onclick: move |_| export(editor.peek().board()) }
                }
            }
            div {
                class: "relative w-full touch-none select-none",
                style: "aspect-ratio:{WIDTH}/{HEIGHT};background:{BACKGROUND}",
                onresize: move |event| {
                    if let Ok(size) = event.get_content_box_size() {
                        width.set(size.width);
                    }
                },
                svg {
                    class: if tool() == Tool::Eraser { "absolute inset-0 size-full cursor-cell" } else { "absolute inset-0 size-full cursor-crosshair" },
                    view_box: "0 0 {WIDTH} {HEIGHT}",
                    font_family: "sans-serif",
                    font_size: "22",
                    role: "img",
                    "aria-label": editor.read().board().describe(),
                    onpointerdown: press,
                    onpointermove: move |event| {
                        if matches!(&*draft.peek(), Some(Draft::Stroke(_) | Draft::Span(..))) {
                            drag(event);
                        }
                    },
                    onpointerup: move |_| release(),
                    onpointerleave: move |_| release(),
                    defs { dangerous_inner_html: ARROW }
                    // Without pointer events, so positions are always relative to the board.
                    g { class: "pointer-events-none", dangerous_inner_html: "{shapes}" }
                    if let Some(geometry) = preview {
                        g { class: "pointer-events-none", fill: "none", stroke: "{ink}", stroke_width: "3", stroke_dasharray: "8 6",
                            {sketch(&geometry)}
                        }
                    }
                }
                if let Some((x, y, shift)) = label_at {
                    input {
                        class: "absolute w-48 rounded border border-accent bg-canvas px-2 py-1 text-sm text-ink",
                        style: "left:{x / WIDTH * 100.0}%;top:{y / HEIGHT * 100.0}%;transform:{shift}",
                        placeholder: "Label, then Enter",
                        "aria-label": "Label",
                        maxlength: 200,
                        value: "{words}",
                        onmounted: move |event| async move { let _ = event.set_focus(true).await; },
                        oninput: move |event| words.set(event.value()),
                        onkeydown: move |event| {
                            if event.key() == Key::Enter {
                                place_words();
                            } else if event.key() == Key::Escape {
                                draft.set(None);
                                words.set(String::new());
                            }
                        },
                        onblur: move |_| place_words(),
                    }
                }
            }
        }
    }
}

fn sketch(geometry: &Geometry) -> Element {
    match geometry {
        Geometry::Pen { points } => rsx! { path { d: pen_path(points) } },
        Geometry::Rectangle { from, to, .. } => rsx! {
            rect {
                x: "{from.x.min(to.x)}", y: "{from.y.min(to.y)}", rx: "8",
                width: "{(from.x - to.x).abs()}", height: "{(from.y - to.y).abs()}",
            }
        },
        Geometry::Ellipse { from, to, .. } => rsx! {
            ellipse {
                cx: "{(from.x + to.x) / 2.0}", cy: "{(from.y + to.y) / 2.0}",
                rx: "{(from.x - to.x).abs() / 2.0}", ry: "{(from.y - to.y).abs() / 2.0}",
            }
        },
        Geometry::Connector { from, to, .. } => rsx! {
            line { x1: "{from.x}", y1: "{from.y}", x2: "{to.x}", y2: "{to.y}" }
        },
        Geometry::Text { .. } => rsx! {},
    }
}

fn export(board: &Board) {
    js::tell("save", ("whiteboard.svg", "image/svg+xml", BASE64_STANDARD.encode(board.to_svg())));
}

/// A finished drawing. As an image it can show content but never run it.
#[component]
pub fn BoardImage(board: Board) -> Element {
    let data = BASE64_STANDARD.encode(board.to_svg());
    rsx! {
        img { class: "w-full rounded-lg border border-line", src: "data:image/svg+xml;base64,{data}", alt: board.describe() }
    }
}
