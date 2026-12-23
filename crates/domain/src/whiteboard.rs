//! The whiteboard document: shapes, editing history, SVG export and a text
//! description that lets a language model assess a drawing without vision.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const WIDTH: f32 = 1600.0;
pub const HEIGHT: f32 = 1000.0;
pub const COLORS: &[&str] = &["#ede7dc", "#e8835f", "#5aa3dd", "#46b585", "#d9a33c", "#a88ce0"];
pub const BACKGROUND: &str = "#1c1915";
/// The arrowhead that connectors refer to.
pub const ARROW: &str = r##"<marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0L10 5L0 10z" fill="context-stroke"/></marker>"##;
const MAX_SHAPES: usize = 2_000;
const MAX_POINTS: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Geometry {
    Pen {
        points: Vec<Point>,
    },
    Rectangle {
        from: Point,
        to: Point,
        label: String,
    },
    Ellipse {
        from: Point,
        to: Point,
        label: String,
    },
    /// An arrow. When an end lies on a shape, the id is kept so the diagram's
    /// meaning ("API connects to database") survives.
    Connector {
        from: Point,
        to: Point,
        source: Option<u32>,
        target: Option<u32>,
    },
    Text {
        at: Point,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Shape {
    pub id: u32,
    /// Index into [`COLORS`], so a client can never inject markup through a colour.
    pub color: u8,
    pub geometry: Geometry,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Board {
    pub shapes: Vec<Shape>,
}

fn bounds(a: Point, b: Point) -> (f32, f32, f32, f32) {
    (a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length_squared = dx * dx + dy * dy;
    let t = if length_squared == 0.0 {
        0.0
    } else {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / length_squared).clamp(0.0, 1.0)
    };
    (p.x - (a.x + t * dx)).hypot(p.y - (a.y + t * dy))
}

impl Shape {
    pub fn css_color(&self) -> &'static str {
        COLORS.get(usize::from(self.color)).copied().unwrap_or(COLORS[0])
    }

    /// Whether the eraser or a connector end at `p` touches this shape.
    pub fn touches(&self, p: Point) -> bool {
        const REACH: f32 = 12.0;
        match &self.geometry {
            Geometry::Pen { points } => match points.as_slice() {
                [only] => (p.x - only.x).hypot(p.y - only.y) <= REACH,
                points => points.windows(2).any(|w| distance_to_segment(p, w[0], w[1]) <= REACH),
            },
            Geometry::Rectangle { from, to, .. } | Geometry::Ellipse { from, to, .. } => {
                let (x, y, w, h) = bounds(*from, *to);
                (x - REACH..=x + w + REACH).contains(&p.x) && (y - REACH..=y + h + REACH).contains(&p.y)
            }
            Geometry::Connector { from, to, .. } => distance_to_segment(p, *from, *to) <= REACH,
            Geometry::Text { at, text } => {
                let width = text.chars().count() as f32 * 12.0;
                (at.x - REACH..=at.x + width).contains(&p.x) && (at.y - 28.0..=at.y + REACH).contains(&p.y)
            }
        }
    }

    fn name(&self) -> Option<String> {
        let (kind, label) = match &self.geometry {
            Geometry::Rectangle { label, .. } => ("box", label),
            Geometry::Ellipse { label, .. } => ("ellipse", label),
            Geometry::Text { text, .. } => ("text", text),
            Geometry::Pen { .. } | Geometry::Connector { .. } => return None,
        };
        let label = label.trim();
        Some(if label.is_empty() {
            format!("unlabelled {kind} #{}", self.id)
        } else {
            format!("\"{label}\"")
        })
    }
}

impl Board {
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// The topmost box or ellipse under a point, for attaching connectors.
    pub fn anchor_at(&self, p: Point) -> Option<u32> {
        let mut shapes = self.shapes.iter().rev();
        shapes
            .find(|s| {
                matches!(s.geometry, Geometry::Rectangle { .. } | Geometry::Ellipse { .. }) && s.touches(p)
            })
            .map(|s| s.id)
    }

    pub fn next_id(&self) -> u32 {
        self.shapes.iter().map(|s| s.id).max().map_or(1, |id| id.saturating_add(1))
    }

    /// Rejects documents too large to store or render.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.shapes.len() > MAX_SHAPES {
            return Err("The drawing has too many shapes.");
        }
        for shape in &self.shapes {
            let too_big = match &shape.geometry {
                Geometry::Pen { points } => points.len() > MAX_POINTS,
                Geometry::Rectangle { label: text, .. }
                | Geometry::Ellipse { label: text, .. }
                | Geometry::Text { text, .. } => text.chars().count() > 500,
                Geometry::Connector { .. } => false,
            };
            if too_big {
                return Err("A shape in the drawing is too large.");
            }
        }
        Ok(())
    }

    /// The drawing as SVG elements. Text from people is escaped.
    pub fn markup(&self) -> String {
        let mut svg = String::new();
        for shape in &self.shapes {
            let color = shape.css_color();
            // Writing to a String cannot fail.
            let _ = match &shape.geometry {
                Geometry::Pen { points } => write!(
                    svg,
                    r#"<path d="{}" fill="none" stroke="{color}" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>"#,
                    pen_path(points)
                ),
                Geometry::Rectangle { from, to, label } => {
                    let (x, y, w, h) = bounds(*from, *to);
                    write!(
                        svg,
                        r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="none" stroke="{color}" stroke-width="3"/>{}"#,
                        centered(label, x + w / 2.0, y + h / 2.0, color)
                    )
                }
                Geometry::Ellipse { from, to, label } => {
                    let (x, y, w, h) = bounds(*from, *to);
                    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
                    write!(
                        svg,
                        r#"<ellipse cx="{cx}" cy="{cy}" rx="{}" ry="{}" fill="none" stroke="{color}" stroke-width="3"/>{}"#,
                        w / 2.0,
                        h / 2.0,
                        centered(label, cx, cy, color)
                    )
                }
                Geometry::Connector { from, to, .. } => write!(
                    svg,
                    r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{color}" stroke-width="3" marker-end="url(#arrow)"/>"#,
                    from.x, from.y, to.x, to.y
                ),
                Geometry::Text { at, text } => {
                    write!(svg, r#"<text x="{}" y="{}" fill="{color}">{}</text>"#, at.x, at.y, escape(text))
                }
            };
        }
        svg
    }

    /// A complete SVG file, for exports and reports.
    pub fn to_svg(&self) -> String {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="sans-serif" font-size="22"><rect width="100%" height="100%" fill="{BACKGROUND}"/><defs>{ARROW}</defs>{}</svg>"##,
            self.markup()
        )
    }

    /// Describes the diagram in words for the evaluator.
    pub fn describe(&self) -> String {
        if self.is_empty() {
            return "The whiteboard is empty.".into();
        }
        let name = |id: Option<u32>| {
            id.and_then(|id| self.shapes.iter().find(|s| s.id == id))
                .and_then(Shape::name)
                .unwrap_or_else(|| "empty space".into())
        };
        let named: Vec<_> = self.shapes.iter().filter_map(Shape::name).collect();
        let links: Vec<_> = self
            .shapes
            .iter()
            .filter_map(|s| match s.geometry {
                Geometry::Connector { source, target, .. } => {
                    Some(format!("{} -> {}", name(source), name(target)))
                }
                _ => None,
            })
            .collect();
        let strokes = self.shapes.iter().filter(|s| matches!(s.geometry, Geometry::Pen { .. })).count();
        let list = |items: Vec<String>| if items.is_empty() { "none".into() } else { items.join("; ") };
        format!("Elements: {}. Connections: {}. Freehand strokes: {strokes}.", list(named), list(links))
    }
}

pub fn pen_path(points: &[Point]) -> String {
    let mut path = String::new();
    for (index, point) in points.iter().enumerate() {
        let _ = write!(path, "{}{:.1} {:.1}", if index == 0 { 'M' } else { 'L' }, point.x, point.y);
    }
    if let [only] = points {
        // A zero-length line with round caps renders as a dot.
        let _ = write!(path, "L{:.1} {:.1}", only.x, only.y);
    }
    path
}

fn centered(label: &str, x: f32, y: f32, color: &str) -> String {
    if label.is_empty() {
        return String::new();
    }
    format!(
        r#"<text x="{x}" y="{y}" fill="{color}" text-anchor="middle" dominant-baseline="middle">{}</text>"#,
        escape(label)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A board with undo and redo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Editor {
    board: Board,
    undo: Vec<Board>,
    redo: Vec<Board>,
}

impl Editor {
    const HISTORY: usize = 100;

    pub fn new(board: Board) -> Self {
        Self { board, ..Self::default() }
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    fn change(&mut self, next: Board) {
        if next == self.board {
            return;
        }
        if self.undo.len() == Self::HISTORY {
            self.undo.remove(0);
        }
        self.undo.push(std::mem::replace(&mut self.board, next));
        self.redo.clear();
    }

    pub fn add(&mut self, color: u8, geometry: Geometry) {
        let mut next = self.board.clone();
        next.shapes.push(Shape { id: next.next_id(), color, geometry });
        self.change(next);
    }

    /// Adds an arrow, attaching its ends to whatever shapes they touch.
    pub fn connect(&mut self, color: u8, from: Point, to: Point) {
        let (source, target) = (self.board.anchor_at(from), self.board.anchor_at(to));
        self.add(color, Geometry::Connector { from, to, source, target });
    }

    /// Removes the topmost shape under a point, along with arrows left dangling.
    pub fn erase_at(&mut self, p: Point) {
        let Some(id) = self.board.shapes.iter().rev().find(|s| s.touches(p)).map(|s| s.id) else { return };
        let mut next = self.board.clone();
        next.shapes.retain(|s| {
            s.id != id
                && !matches!(s.geometry, Geometry::Connector { source, target, .. }
                    if source == Some(id) || target == Some(id))
        });
        self.change(next);
    }

    pub fn clear(&mut self) {
        self.change(Board::default());
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.board, previous));
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.board, next));
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    fn diagram() -> Editor {
        let mut editor = Editor::default();
        editor.add(0, Geometry::Rectangle { from: at(0.0, 0.0), to: at(100.0, 60.0), label: "API".into() });
        editor.add(
            1,
            Geometry::Ellipse { from: at(300.0, 0.0), to: at(400.0, 60.0), label: "Postgres".into() },
        );
        editor.connect(0, at(100.0, 30.0), at(300.0, 30.0));
        editor
    }

    #[test]
    fn describes_what_is_connected() {
        let text = diagram().board().describe();
        assert!(text.contains(r#""API" -> "Postgres""#), "{text}");
    }

    #[test]
    fn erasing_a_box_removes_its_arrows() {
        let mut editor = diagram();
        editor.erase_at(at(50.0, 30.0));
        assert_eq!(editor.board().shapes.len(), 1);
        editor.undo();
        assert_eq!(editor.board().shapes.len(), 3);
        editor.redo();
        assert_eq!(editor.board().shapes.len(), 1);
    }

    #[test]
    fn a_new_change_discards_redo() {
        let mut editor = diagram();
        editor.undo();
        assert!(editor.can_redo());
        editor.add(0, Geometry::Text { at: at(5.0, 500.0), text: "note".into() });
        assert!(!editor.can_redo());
    }

    #[test]
    fn svg_escapes_labels() {
        let mut editor = Editor::default();
        editor.add(200, Geometry::Text { at: at(1.0, 1.0), text: "<script>&".into() });
        let svg = editor.board().to_svg();
        assert!(svg.contains("&lt;script&gt;&amp;") && !svg.contains("<script>"));
    }

    #[test]
    fn oversized_boards_are_rejected() {
        let points = vec![at(0.0, 0.0); MAX_POINTS + 1];
        let board = Board { shapes: vec![Shape { id: 1, color: 0, geometry: Geometry::Pen { points } }] };
        assert!(board.validate().is_err());
    }
}
