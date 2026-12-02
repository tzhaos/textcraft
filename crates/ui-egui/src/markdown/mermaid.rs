//! Pure-Rust native vector Mermaid flowchart parser and `egui::Painter` renderer (`v1.9`).
//!
//! Parses `flowchart LR/TD/TB/RL` and `graph LR/TD` diagrams into a deterministic layered
//! node-and-edge layout and paints crisp rounded cards, diamond decisions, smooth cubic
//! Bézier connectors, and arrowheads directly in ArtCraft theme tokens — zero WebView.

use std::collections::{HashMap, VecDeque};

use egui::epaint::CubicBezierShape;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::i18n::tr;
use crate::palette::{EditorPalette, blend_rgb};
use crate::ui_kit::{UiRadius, UiType, paint_smooth_rounded_rect};

/// Visual shape of one parsed Mermaid flowchart node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MermaidShape {
    Rect,
    Rounded,
    Stadium,
    Diamond,
}

/// Flow direction declared in the Mermaid header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MermaidDirection {
    LeftRight,
    TopDown,
}

/// One node in a parsed Mermaid diagram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MermaidNode {
    pub id: String,
    pub label: String,
    pub shape: MermaidShape,
}

/// One directed edge between two Mermaid nodes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MermaidEdge {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    pub dashed: bool,
}

/// Parsed Mermaid flowchart ready for layered vector layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MermaidDiagram {
    pub direction: MermaidDirection,
    pub nodes: Vec<MermaidNode>,
    pub edges: Vec<MermaidEdge>,
}

fn parse_node_token(raw: &str) -> Option<(String, String, MermaidShape)> {
    let trimmed = raw.trim().trim_end_matches(';');
    if trimmed.is_empty() {
        return None;
    }
    let delimiters: [(&str, &str, MermaidShape); 4] =
        [("([", "])", MermaidShape::Stadium), ("[", "]", MermaidShape::Rect), ("(", ")", MermaidShape::Rounded), ("{", "}", MermaidShape::Diamond)];
    for (open, close, shape) in delimiters {
        if let Some(open_idx) = trimmed.find(open)
            && trimmed.ends_with(close)
            && open_idx + open.len() <= trimmed.len() - close.len()
        {
            let id = trimmed[..open_idx].trim();
            if id.is_empty() {
                continue;
            }
            let inner = trimmed[open_idx + open.len()..trimmed.len() - close.len()].trim();
            let label = inner.trim_matches('"').replace("<br/>", "\n").replace("<br>", "\n");
            return Some((id.to_owned(), if label.is_empty() { id.to_owned() } else { label }, shape));
        }
    }
    if trimmed.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return Some((trimmed.to_owned(), trimmed.to_owned(), MermaidShape::Rounded));
    }
    None
}

fn split_edge_line(line: &str) -> Option<(&str, &str, Option<String>, bool)> {
    let connectors: [(&str, bool); 4] = [("-.->", true), ("==>", false), ("--->", false), ("-->", false)];
    for (conn, dashed) in connectors {
        if let Some(idx) = line.find(conn) {
            let lhs = line[..idx].trim();
            let mut rhs = line[idx + conn.len()..].trim();
            let mut edge_label = None;
            if let Some(rest) = rhs.strip_prefix('|')
                && let Some(end_pipe) = rest.find('|')
            {
                let lbl = rest[..end_pipe].trim();
                if !lbl.is_empty() {
                    edge_label = Some(lbl.to_owned());
                }
                rhs = rest[end_pipe + 1..].trim();
            }
            if !lhs.is_empty() && !rhs.is_empty() {
                return Some((lhs, rhs, edge_label, dashed));
            }
        }
    }
    None
}

/// Parses a `flowchart` / `graph` Mermaid source block into a [`MermaidDiagram`].
#[must_use]
pub fn parse_mermaid_flowchart(source: &str) -> Option<MermaidDiagram> {
    let mut lines = source.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("%%"));
    let header = lines.next()?;
    let lower = header.to_ascii_lowercase();
    if !lower.starts_with("flowchart") && !lower.starts_with("graph") {
        return None;
    }
    let direction = if lower.contains("td") || lower.contains("tb") { MermaidDirection::TopDown } else { MermaidDirection::LeftRight };

    let mut nodes: Vec<MermaidNode> = Vec::new();
    let mut id_to_idx: HashMap<String, usize> = HashMap::new();
    let mut edges: Vec<MermaidEdge> = Vec::new();

    let mut upsert_node = |token: &str| -> Option<usize> {
        let (id, label, shape) = parse_node_token(token)?;
        if let Some(&idx) = id_to_idx.get(&id) {
            // Upgrade bare ID node if a labeled declaration appears later.
            if nodes[idx].label == nodes[idx].id && label != id {
                nodes[idx].label = label;
                nodes[idx].shape = shape;
            }
            Some(idx)
        } else {
            let idx = nodes.len();
            id_to_idx.insert(id.clone(), idx);
            nodes.push(MermaidNode { id, label, shape });
            Some(idx)
        }
    };

    for line in lines {
        if line.starts_with("subgraph") || line == "end" || line.starts_with("style ") || line.starts_with("classDef ") {
            continue;
        }
        if let Some((lhs, rhs, label, dashed)) = split_edge_line(line) {
            if let (Some(from), Some(to)) = (upsert_node(lhs), upsert_node(rhs)) {
                edges.push(MermaidEdge { from, to, label, dashed });
            }
        } else {
            let _ = upsert_node(line);
        }
    }

    if nodes.is_empty() {
        return None;
    }
    Some(MermaidDiagram { direction, nodes, edges })
}

fn assign_layers(diagram: &MermaidDiagram) -> Vec<Vec<usize>> {
    let n = diagram.nodes.len();
    let mut indegree = vec![0usize; n];
    let mut adj = vec![Vec::<usize>::new(); n];
    for e in &diagram.edges {
        if e.from != e.to && e.from < n && e.to < n {
            adj[e.from].push(e.to);
            indegree[e.to] += 1;
        }
    }
    let mut rank = vec![0usize; n];
    let mut q = VecDeque::new();
    for (i, &deg) in indegree.iter().enumerate() {
        if deg == 0 {
            q.push_back(i);
        }
    }
    if q.is_empty() && n > 0 {
        q.push_back(0);
    }
    let mut visited = vec![false; n];
    while let Some(u) = q.pop_front() {
        visited[u] = true;
        for &v in &adj[u] {
            if rank[v] <= rank[u] && rank[u] < 16 {
                rank[v] = rank[u] + 1;
            }
            indegree[v] = indegree[v].saturating_sub(1);
            if indegree[v] == 0 && !visited[v] {
                q.push_back(v);
            }
        }
    }
    let max_rank = rank.iter().copied().max().unwrap_or(0);
    let mut layers = vec![Vec::<usize>::new(); max_rank + 1];
    for (idx, r) in rank.into_iter().enumerate() {
        if let Some(slot) = layers.get_mut(r) {
            slot.push(idx);
        }
    }
    layers
}

/// Renders a Mermaid flowchart card natively on `ui` using vector shapes and cubic Bézier curves.
/// Returns `true` if the user clicked `Edit Diagram Source`.
pub fn show_mermaid_card(ui: &mut Ui, diagram: &MermaidDiagram, max_width: f32, palette: &EditorPalette) -> bool {
    let card_w = max_width.max(280.0);
    let layers = assign_layers(diagram);
    let max_in_layer = layers.iter().map(Vec::len).max().unwrap_or(1);

    let node_w = match diagram.direction {
        MermaidDirection::LeftRight => {
            ((card_w - 48.0 - (layers.len().saturating_sub(1) as f32) * 44.0) / layers.len().max(1) as f32).clamp(96.0, 152.0)
        }
        MermaidDirection::TopDown => 164.0,
    };
    let node_h = 46.0_f32;
    let gap_x = 44.0_f32;
    let gap_y = 26.0_f32;

    let canvas_h = match diagram.direction {
        MermaidDirection::LeftRight => ((max_in_layer as f32) * node_h + (max_in_layer.saturating_sub(1) as f32) * gap_y + 44.0).clamp(112.0, 340.0),
        MermaidDirection::TopDown => ((layers.len() as f32) * node_h + (layers.len().saturating_sub(1) as f32) * 34.0 + 44.0).clamp(128.0, 420.0),
    };
    let header_h = 30.0;
    let total_h = header_h + canvas_h;

    let (outer_rect, _) = ui.allocate_exact_size(Vec2::new(card_w, total_h), Sense::hover());
    let painter = ui.painter();

    let card_bg = if palette.is_dark { palette.card_bg } else { blend_rgb(palette.editor_bg, palette.stage_bg, 0.55) };
    paint_smooth_rounded_rect(painter, outer_rect, UiRadius::CARD, card_bg, Stroke::new(1.0, palette.card_divider));

    // Header strip
    let dir_tag = match diagram.direction {
        MermaidDirection::LeftRight => "mermaid · flowchart LR",
        MermaidDirection::TopDown => "mermaid · flowchart TD",
    };
    painter.text(
        Pos2::new(outer_rect.min.x + 14.0, outer_rect.min.y + header_h * 0.5),
        Align2::LEFT_CENTER,
        dir_tag,
        FontId::monospace(11.0),
        palette.gutter_text,
    );
    painter.line_segment(
        [Pos2::new(outer_rect.min.x, outer_rect.min.y + header_h), Pos2::new(outer_rect.max.x, outer_rect.min.y + header_h)],
        Stroke::new(1.0, palette.card_divider),
    );

    // Edit Source mini pill button
    let btn_w = 72.0;
    let btn_rect = Rect::from_min_size(Pos2::new(outer_rect.max.x - btn_w - 10.0, outer_rect.min.y + 4.0), Vec2::new(btn_w, 22.0));
    let btn_resp =
        ui.interact(btn_rect, ui.make_persistent_id(("mermaid_edit_btn", outer_rect.min.x as i32, outer_rect.min.y as i32)), Sense::click());
    let btn_bg = if btn_resp.hovered() { palette.hover_bg } else { palette.editor_bg };
    paint_smooth_rounded_rect(painter, btn_rect, 4.0, btn_bg, Stroke::new(1.0, palette.card_border));
    painter.text(btn_rect.center(), Align2::CENTER_CENTER, tr("Edit"), UiType::proportional(10.5), palette.text_muted);

    // Compute exact node rects centered inside the canvas area
    let canvas_rect = Rect::from_min_max(
        Pos2::new(outer_rect.min.x + 16.0, outer_rect.min.y + header_h + 12.0),
        Pos2::new(outer_rect.max.x - 16.0, outer_rect.max.y - 12.0),
    );
    let mut node_rects = vec![Rect::NOTHING; diagram.nodes.len()];

    match diagram.direction {
        MermaidDirection::LeftRight => {
            let total_w = (layers.len() as f32) * node_w + (layers.len().saturating_sub(1) as f32) * gap_x;
            let start_x = canvas_rect.min.x + ((canvas_rect.width() - total_w) * 0.5).max(0.0);
            for (col, layer) in layers.iter().enumerate() {
                let x = start_x + (col as f32) * (node_w + gap_x);
                let col_h = (layer.len() as f32) * node_h + (layer.len().saturating_sub(1) as f32) * gap_y;
                let start_y = canvas_rect.min.y + ((canvas_rect.height() - col_h) * 0.5).max(0.0);
                for (row, &node_idx) in layer.iter().enumerate() {
                    let y = start_y + (row as f32) * (node_h + gap_y);
                    node_rects[node_idx] = Rect::from_min_size(Pos2::new(x, y), Vec2::new(node_w, node_h));
                }
            }
        }
        MermaidDirection::TopDown => {
            let row_gap = 34.0;
            let total_h = (layers.len() as f32) * node_h + (layers.len().saturating_sub(1) as f32) * row_gap;
            let start_y = canvas_rect.min.y + ((canvas_rect.height() - total_h) * 0.5).max(0.0);
            for (row, layer) in layers.iter().enumerate() {
                let y = start_y + (row as f32) * (node_h + row_gap);
                let row_w = (layer.len() as f32) * node_w + (layer.len().saturating_sub(1) as f32) * 28.0;
                let start_x = canvas_rect.min.x + ((canvas_rect.width() - row_w) * 0.5).max(0.0);
                for (col, &node_idx) in layer.iter().enumerate() {
                    let x = start_x + (col as f32) * (node_w + 28.0);
                    node_rects[node_idx] = Rect::from_min_size(Pos2::new(x, y), Vec2::new(node_w, node_h));
                }
            }
        }
    }

    // Paint smooth cubic Bézier connectors + crisp arrowheads first (underneath nodes)
    for edge in &diagram.edges {
        let r_from = node_rects[edge.from];
        let r_to = node_rects[edge.to];
        let (p0, p3, c1, c2) = match diagram.direction {
            MermaidDirection::LeftRight => {
                let p0 = Pos2::new(r_from.max.x, r_from.center().y);
                let p3 = Pos2::new(r_to.min.x, r_to.center().y);
                let dx = ((p3.x - p0.x) * 0.5).max(18.0);
                (p0, p3, Pos2::new(p0.x + dx, p0.y), Pos2::new(p3.x - dx, p3.y))
            }
            MermaidDirection::TopDown => {
                let p0 = Pos2::new(r_from.center().x, r_from.max.y);
                let p3 = Pos2::new(r_to.center().x, r_to.min.y);
                let dy = ((p3.y - p0.y) * 0.5).max(16.0);
                (p0, p3, Pos2::new(p0.x, p0.y + dy), Pos2::new(p3.x, p3.y - dy))
            }
        };
        let stroke_col = if edge.dashed { palette.gutter_text } else { blend_rgb(palette.accent_solid, palette.text_muted, 0.35) };
        let bez = CubicBezierShape::from_points_stroke([p0, c1, c2, p3], false, Color32::TRANSPARENT, Stroke::new(1.5, stroke_col));
        painter.add(bez);

        // Arrowhead triangle at p3
        let dir = (p3 - c2).normalized();
        let perp = Vec2::new(-dir.y, dir.x);
        let tip = p3;
        let left = tip - dir * 7.0 + perp * 3.8;
        let right = tip - dir * 7.0 - perp * 3.8;
        painter.add(egui::Shape::convex_polygon(vec![tip, left, right], stroke_col, Stroke::NONE));

        if let Some(lbl) = edge.label.as_deref() {
            let mid = Pos2::new((p0.x + p3.x) * 0.5, (p0.y + p3.y) * 0.5 - 8.0);
            painter.text(mid, Align2::CENTER_CENTER, lbl, UiType::proportional(10.0), palette.text_muted);
        }
    }

    // Paint vector nodes
    for (idx, node) in diagram.nodes.iter().enumerate() {
        let rect = node_rects[idx];
        let is_accent = idx == 1 || node.shape == MermaidShape::Diamond;
        let is_last = idx + 1 == diagram.nodes.len() && diagram.nodes.len() > 2;
        let (fill, border, fg) = if is_last {
            (palette.diff_add_bg, palette.diff_add_fg, palette.diff_add_fg)
        } else if is_accent {
            (palette.accent_soft, palette.accent_solid, palette.accent_text)
        } else {
            (palette.editor_bg, palette.card_border, palette.text_normal)
        };
        let radius = match node.shape {
            MermaidShape::Stadium => rect.height() * 0.5,
            MermaidShape::Rounded | MermaidShape::Rect => 7.0,
            MermaidShape::Diamond => 3.0,
        };
        if node.shape == MermaidShape::Diamond {
            let cx = rect.center().x;
            let cy = rect.center().y;
            let pts = vec![Pos2::new(cx, rect.min.y), Pos2::new(rect.max.x, cy), Pos2::new(cx, rect.max.y), Pos2::new(rect.min.x, cy)];
            painter.add(egui::Shape::convex_polygon(pts, fill, Stroke::new(1.3, border)));
        } else {
            painter.rect(rect, CornerRadius::same(radius.round() as u8), fill, Stroke::new(1.3, border), egui::StrokeKind::Inside);
        }
        painter.text(rect.center(), Align2::CENTER_CENTER, &node.label, UiType::proportional(11.5), fg);
    }

    btn_resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flowchart_lr_with_shapes_and_edge_labels() {
        let src = "flowchart LR\nA[Input Event] --> B(Engine Rope)\nB -->|sync| C{Render}\nC -.-> D([Atomic Draft])\n";
        let diag = parse_mermaid_flowchart(src).unwrap();
        assert_eq!(diag.direction, MermaidDirection::LeftRight);
        assert_eq!(diag.nodes.len(), 4);
        assert_eq!(diag.nodes[0].label, "Input Event");
        assert_eq!(diag.nodes[2].shape, MermaidShape::Diamond);
        assert_eq!(diag.nodes[3].shape, MermaidShape::Stadium);
        assert_eq!(diag.edges.len(), 3);
        assert_eq!(diag.edges[1].label.as_deref(), Some("sync"));
        assert!(diag.edges[2].dashed);
        let layers = assign_layers(&diag);
        assert_eq!(layers.len(), 4);
    }
}
