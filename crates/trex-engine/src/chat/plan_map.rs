//! Dónde va cada ficha y cada flecha de un mapa, para el ancho que haya. Las flechas y las fichas se calculan en las
//! mismas coordenadas, también al ampliar o estrechar el chat. Las posiciones de las fichas son de su centro.
use crate::chat::plan_diagram::VisualPlan;

pub type Point = (f32, f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stroke { Move(Point), Line(Point), Cubic(Point, Point, Point), Quad(Point, Point) }

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Card { pub x: f32, pub y: f32, pub width: f32, pub height: f32,
    /// De la primera columna, cuando hay varias entradas: se dibuja como una rama subrayada.
    pub entry: bool, pub compact: bool }

#[derive(Debug, Clone, PartialEq)]
pub struct Tag { pub x: f32, pub y: f32, pub width: f32, pub label: String }

#[derive(Debug, Clone, PartialEq)]
pub struct Route { pub path: Vec<Stroke>, pub arrows: Vec<[Point; 3]>, pub back: bool, pub tag: Option<Tag> }

#[derive(Debug, Clone, PartialEq)]
pub struct PlanLayout { pub cards: Vec<Card>, pub routes: Vec<Route>, pub width: f32, pub height: f32 }

struct Edge { left: usize, right: usize, back: bool, side: bool, track: usize }

fn spread(at: usize, count: usize) -> f32 { if count < 2 { 0. } else { at as f32 / (count - 1) as f32 - 0.5 } }
/// Como `clamp`, sin fallar cuando no cabe: manda el máximo.
fn within(value: f32, min: f32, max: f32) -> f32 { value.min(max).max(min) }
fn letters(text: &str) -> f32 { text.encode_utf16().count() as f32 }

/// Los tramos que no comparten columnas pueden reutilizar el mismo carril.
fn lane(tracks: &mut Vec<Vec<usize>>, left: usize, right: usize) -> usize {
    let row = tracks.iter().position(|used| used.iter().all(|x| *x < left || *x > right)).unwrap_or_else(|| { tracks.push(Vec::new()); tracks.len() - 1 });
    tracks[row].extend(left..=right);
    row
}

fn tag(tags: &mut Vec<Tag>, x: f32, y: f32, space: f32, label: &str) -> Option<Tag> {
    if label.is_empty() || space < 32. { return None; }
    let width = space.min(letters(label) * 7. + 10.);
    if tags.iter().any(|tag| (tag.y - y).abs() < 19. && (tag.x - x).abs() < (tag.width + width) / 2. + 3.) { return None; }
    tags.push(Tag { x, y, width, label: label.into() });
    tags.last().cloned()
}

pub fn plan_map(plan: &VisualPlan, available: f32) -> PlanLayout {
    let mut levels = plan.levels();
    let mut rank = vec![0; plan.steps.len()];
    for (column, group) in levels.iter().enumerate() { for at in group { rank[*at] = column; } }
    let (links, count) = (&plan.links, levels.len());
    let entries = levels[0].len() > 1;
    let (mut above, mut below) = (Vec::new(), Vec::new());
    let edges: Vec<Edge> = links.iter().map(|link| {
        let back = rank[link.from] >= rank[link.to];
        let (left, right) = if back { (link.to, link.from) } else { (link.from, link.to) };
        let adjacent = rank[right] == rank[left] + 1;
        let pair = links.iter().any(|other| other.from == link.to && other.to == link.from);
        // Dos curvas laterales para el intercambio con una rama. Entre dos fichas centrales la vuelta va por debajo.
        let side = adjacent && (!back || (pair && levels[rank[right]].len() > 1));
        let track = if side { 0 } else { lane(if back { &mut below } else { &mut above }, rank[left], rank[right]) };
        Edge { left, right, back, side, track }
    }).collect();

    // En cadenas muy largas el lienzo conserva un ancho mínimo legible.
    let width = available.max(count as f32 * if count > 5 { 116. } else { 62. });
    let narrow = width < 440.;
    let weights: Vec<f32> = levels.iter().enumerate().map(|(column, group)| {
        let longest = |of: &dyn Fn(&str) -> f32| group.iter().map(|at| of(&plan.steps[*at].label)).fold(0., f32::max);
        let length = longest(&letters);
        if column == 0 && entries { return within(76. + length * 8., 155., 194.); }
        if group.len() >= 4 { return 222.; }
        if narrow {
            // En paneles estrechos importa la palabra más larga, no el título entero.
            let word = longest(&|label| label.split_whitespace().map(letters).fold(0., f32::max));
            return if word <= 6. { 105. } else { (100. + 8.5 * word).min(196.) };
        }
        within(75. + length * 6.4, if column + 1 == count { 115. } else { 148. }, 184.)
    }).collect();
    let spaces: Vec<f32> = (1..count).map(|column| {
        let labeled = edges.iter().zip(links).any(|(edge, link)| edge.side && rank[edge.left] + 1 == column && !link.label.is_empty());
        if labeled || levels[column].len() >= 4 { 118. } else if narrow { 39. } else { 68. }
    }).collect();
    let margin = if narrow { 32. } else { 62. };
    let units = weights.iter().chain(&spaces).sum::<f32>() + margin;
    let scale = (width / units).min(1.08);
    let step_height = within(144. * scale, 94., 146.);
    let heights: Vec<f32> = levels.iter().enumerate().map(|(column, group)| if column == 0 && entries { within(53. * scale, 42., 62.) } else if group.len() >= 4 { within(68. * scale, 56., 70.) } else { step_height }).collect();
    let pitch: Vec<f32> = levels.iter().enumerate().map(|(column, group)| if column == 0 && entries { (scale * 94.).max(66.) } else { heights[column] + if group.len() >= 4 { 15. } else { within(scale * 49., 26., 52.) } }).collect();
    let tallest = levels.iter().enumerate().map(|(column, group)| (group.len() - 1) as f32 * pitch[column] + heights[column]).fold(0., f32::max);
    let padding = within(34. * scale, 20., 40.);
    let tracks = |used: &Vec<Vec<usize>>, first: f32| if used.is_empty() { 0. } else { first + (used.len() - 1) as f32 * 25. };
    let top = tracks(&above, 24.) + padding;
    let bottom = top + tallest;
    let height = bottom + tracks(&below, 28.) + padding;
    let mid = (top + bottom) / 2.;
    let extra = if count > 1 { within((width - scale * units) / (count - 1) as f32, 0., 100.) } else { 0. };
    let mut x = (width - scale * (units - margin) - extra * (count - 1) as f32) / 2.;
    let mut cards = vec![Card::default(); plan.steps.len()];
    for (column, group) in levels.iter_mut().enumerate() {
        let (wide, tall, many) = (weights[column] * scale, heights[column], group.len());
        let entry = column == 0 && entries;
        let center = |at: usize| {
            let parents: Vec<f32> = edges.iter().filter(|edge| edge.side && edge.right == at).map(|edge| cards[edge.left].y).collect();
            if parents.is_empty() { mid } else { parents.iter().sum::<f32>() / parents.len() as f32 }
        };
        // Orden estable por posición de las entradas para evitar cruces.
        let mut centers: Vec<(usize, f32)> = group.iter().map(|at| (*at, center(*at))).collect();
        centers.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (row, (at, center)) in centers.iter().enumerate() {
            let y = if many == 1 { within(*center, top + tall / 2., bottom - tall / 2.) } else { mid + (row as f32 - (many - 1) as f32 / 2.) * pitch[column] };
            cards[*at] = Card { x: x + wide / 2., y, width: wide, height: tall, entry, compact: !entry && many >= 4 };
        }
        *group = centers.into_iter().map(|(at, _)| at).collect();
        x += wide + spaces.get(column).copied().unwrap_or(0.) * scale + extra;
    }

    let size = within(5. * scale, 2.7, 5.);
    let head = |x: f32, y: f32, dx: f32, dy: f32| {
        let one = (x + size * (-1.7 * dx + dy), y + size * (-1.7 * dy - dx));
        [(x, y), one, (one.0 - 2. * size * dy, one.1 + 2. * size * dx)]
    };
    let mut tags = Vec::new();
    // Ordenar las conexiones de cada lado reparte los puntos de anclaje.
    let port = |at: usize, leaving: bool, edge: usize| {
        let card = cards[at];
        if card.entry { return card.y + card.height / 2. - 1.; }
        let ends = |edge: &Edge| if leaving { (edge.left, edge.right) } else { (edge.right, edge.left) };
        let mut group: Vec<usize> = (0..edges.len()).filter(|other| edges[*other].side && ends(&edges[*other]).0 == at).collect();
        group.sort_by(|a, b| cards[ends(&edges[*a]).1].y.total_cmp(&cards[ends(&edges[*b]).1].y).then(edges[*a].back.cmp(&edges[*b].back)));
        card.y + spread(group.iter().position(|other| *other == edge).unwrap_or(0), group.len()) * card.height * 0.54
    };
    let outer = |node: usize, back: bool| { let column = &levels[rank[node]]; column[if back { column.len() - 1 } else { 0 }] == node };

    let routes = edges.iter().enumerate().map(|(at, edge)| {
        let (a, b, link, back) = (cards[edge.left], cards[edge.right], &links[at], edge.back);
        // A qué extremos les toca punta.
        let (tip_left, tip_right) = (back || link.both_ways, !back || link.both_ways);
        let gap = b.x - b.width / 2. - (a.x + a.width / 2.);
        let inset = (gap / 4.).min(6.);
        let pull = |tip: bool| if tip { inset } else { 0. };
        if edge.side {
            let (x1, x2) = (a.x + a.width / 2. + pull(tip_left), b.x - b.width / 2. - pull(tip_right));
            let (y1, y2) = (port(edge.left, true, at), port(edge.right, false, at));
            let bend = (x2 - x1) * 0.54;
            // La rama superior de un intercambio puede salir por arriba sin cruzarse con el retorno ni con otras fichas.
            let arch = !back && !link.both_ways && link.label.is_empty() && levels[rank[edge.left]].len() == 1 && levels[rank[edge.right]].len() == 2 && y2 < a.y - a.height / 2.
                && edges.iter().any(|other| other.back && other.side && other.left == edge.left && other.right == edge.right);
            let path = if arch { vec![Stroke::Move((a.x, a.y - a.height / 2.)), Stroke::Cubic((a.x, y2), (x1, y2), (x2, y2))] }
                else { vec![Stroke::Move((x1, y1)), Stroke::Cubic((x1 + bend, y1), (x2 - bend, y2), (x2, y2))] };
            let arrows = [tip_left.then(|| head(x1, y1, -1., 0.)), tip_right.then(|| head(x2, y2, 1., 0.))].into_iter().flatten().collect();
            let shared = edges[..at].iter().zip(links).any(|(other, said)| other.side && other.left == edge.left && other.back == back && said.label == link.label);
            let straight = (y2 - y1).abs() < 24.;
            let note = if shared { None } else { tag(&mut tags, (x1 + x2) / 2., (y1 + y2) / 2. - if straight { 15. } else { 0. }, gap - if straight { 5. } else { 20. }, &link.label) };
            return Route { path, arrows, back, tag: note };
        }
        // Las vueltas y los saltos usan el exterior del mapa. Si hay otra ficha encima o debajo, se llega al carril por el
        // hueco entre columnas.
        let sign = if back { 1. } else { -1. };
        let y = (if back { bottom } else { top }) + sign * (24. + edge.track as f32 * 25.);
        let note = tag(&mut tags, (a.x + b.x) / 2., y, b.x - a.x - 14., &link.label);
        if outer(edge.left, back) && outer(edge.right, back) {
            let y1 = a.y + sign * (a.height / 2. + pull(tip_left));
            let y2 = b.y + sign * (b.height / 2. + pull(tip_right));
            // Terminar la curva antes de entrar en las columnas intermedias.
            let r = ((b.x - a.x) * 0.42).min(a.width / 2. + spaces[rank[edge.left]] * scale).min(b.width / 2. + spaces[rank[edge.right] - 1] * scale);
            let path = vec![Stroke::Move((a.x, y1)), Stroke::Cubic((a.x, y), (a.x + r * 0.5, y), (a.x + r, y)), Stroke::Line((b.x - r, y)), Stroke::Cubic((b.x - r * 0.5, y), (b.x, y), (b.x, y2))];
            let arrows = [tip_left.then(|| head(a.x, y1, 0., -sign)), tip_right.then(|| head(b.x, y2, 0., -sign))].into_iter().flatten().collect();
            return Route { path, arrows, back, tag: note };
        }
        // Cada extremo, dibujado desde la ficha hasta el carril.
        let end = |node: usize, dir: f32, tip: bool| {
            let (card, outside, shift) = (cards[node], outer(node, back), pull(tip));
            let from = if outside { (card.x, card.y + sign * (card.height / 2. + shift)) } else { (card.x + dir * (card.width / 2. + shift), card.y + sign * card.height * 0.33) };
            let (dx, dy) = if outside { (0., sign) } else { (dir, 0.) };
            let arrow = tip.then(|| head(from.0, from.1, -dx, -dy));
            let radius = (spaces[if dir < 0. { rank[node] - 1 } else { rank[node] }] * scale * 0.43).min(26.);
            let x = if outside { from.0 } else { card.x + dir * (card.width / 2. + radius) };
            let turn = if outside { 0. } else { (from.0 - x).abs().min(14.) };
            let r = ((y - from.1).abs() - turn).min(gap / 3.).min(card.width * 0.8);
            ([from, (x, from.1), (x, from.1 + sign * turn), (x, y - sign * r), (x, y), (x + dir * r, y)], arrow)
        };
        let ([p0, c0, p1, p2, c1, p3], first) = end(edge.left, 1., tip_left);
        let ([q0, d0, q1, q2, d1, q3], last) = end(edge.right, -1., tip_right);
        let path = vec![Stroke::Move(p0), Stroke::Quad(c0, p1), Stroke::Line(p2), Stroke::Quad(c1, p3), Stroke::Line(q3), Stroke::Quad(d1, q2), Stroke::Line(q1), Stroke::Quad(d0, q0)];
        Route { path, arrows: first.into_iter().chain(last).collect(), back, tag: note }
    }).collect();
    PlanLayout { cards, routes, width, height }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::plan_diagram::{mermaid_plan, parse_visual_plan};
    use serde_json::{json, Value};

    fn plan(labels: &[&str], links: Value) -> VisualPlan {
        let mut plan = json!({ "steps": labels.iter().map(|label| json!({ "label": label })).collect::<Vec<_>>() });
        if !links.is_null() { plan["links"] = links; }
        parse_visual_plan(&plan.to_string()).unwrap()
    }
    fn browser() -> VisualPlan {
        plan(&["Codex", "Claude", "Antigravity", "Trex CLI", "Controlador Rust", "Chromium", "Panel integrado", "Resultados", "Skills"],
            json!([[1, 5], [2, 5], [3, 5], [4, 5], [5, 6], [6, 7], [6, 8], [7, 6], [8, 5], [8, 9]]))
    }
    fn sound(layout: &PlanLayout) -> bool {
        let point = |(x, y): Point| x.is_finite() && y.is_finite();
        layout.routes.iter().all(|route| route.arrows.iter().flatten().all(|at| point(*at)) && route.path.iter().all(|stroke| match *stroke {
            Stroke::Move(a) | Stroke::Line(a) => point(a), Stroke::Quad(a, b) => point(a) && point(b), Stroke::Cubic(a, b, c) => point(a) && point(b) && point(c) }))
    }

    #[test]
    fn entries_returns_and_branches_keep_their_place() {
        for width in [320., 480., 815., 1140.] {
            let layout = plan_map(&browser(), width);
            assert_eq!((layout.width, layout.routes.len()), (width, 10));
            assert_eq!(layout.routes.iter().enumerate().filter(|(_, route)| route.back).map(|(at, _)| at).collect::<Vec<_>>(), [7, 8]);
            assert_eq!(layout.cards[7].y, layout.cards[8].y);
        }
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_canvas() {
        let steps = ["Fuentes", "Aprobar", "Publicar en la web", "Final"];
        for plan in [browser(), plan(&steps[..3], Value::Null), plan(&steps, json!([[1, 2], [1, 3], [2, 4], [3, 4]]))] {
            for width in [240., 280., 340., 470., 475., 510., 631., 632., 700., 790., 896., 1140.] {
                let layout = plan_map(&plan, width);
                assert!(sound(&layout));
                for (at, card) in layout.cards.iter().enumerate() {
                    assert!(card.x >= card.width / 2. - 0.01 && card.x + card.width / 2. <= layout.width + 0.01 && card.y >= card.height / 2. && card.y + card.height / 2. <= layout.height);
                    for other in &layout.cards[at + 1..] { assert!((card.x - other.x).abs() + 0.01 >= (card.width + other.width) / 2. || (card.y - other.y).abs() + 0.01 >= (card.height + other.height) / 2.); }
                }
                for tag in layout.routes.iter().filter_map(|route| route.tag.as_ref()) { assert!(tag.x - tag.width / 2. >= 0. && tag.x + tag.width / 2. <= layout.width); }
            }
        }
    }

    #[test]
    fn jumps_go_around_the_cards_and_long_chains_stay_horizontal() {
        let steps = ["Fuentes", "Aprobar", "Publicar"];
        let skip = plan_map(&plan(&steps, json!([[1, 2], [1, 3, "Atajo"], [2, 3], [3, 1, "Volver"]])), 840.);
        let (middle, tag) = (skip.cards[1], |at: usize| skip.routes[at].tag.as_ref().unwrap().y);
        assert!(tag(1) < middle.y - middle.height / 2. && tag(3) > middle.y + middle.height / 2.);
        let long = plan_map(&plan(&["Fuentes"; 16], Value::Null), 840.);
        assert!(long.width > 840. && long.cards.windows(2).all(|pair| pair[0].x < pair[1].x));
        let mut links: Vec<Value> = (1..16).map(|at| json!([at, at + 1])).collect();
        for at in 1..=8 { links.push(json!([at, at + 6])); links.push(json!([at + 7, at, "Revisar"])); }
        links.push(json!([16, 1]));
        let full = plan_map(&plan(&["Fuentes"; 16], json!(links)), 815.);
        assert_eq!((full.routes.len(), full.routes.iter().filter(|route| route.back).count(), sound(&full)), (32, 9, true));
    }

    #[test]
    fn both_ways_get_two_heads() {
        let plan = mermaid_plan("flowchart TD\nTú<-->B -- fin --> C").unwrap();
        for width in [300., 815.] {
            let layout = plan_map(&plan, width);
            assert_eq!(layout.routes.iter().map(|route| route.arrows.len()).collect::<Vec<_>>(), [2, 1]);
            assert_eq!(layout.routes[1].tag.as_ref().unwrap().label, "fin");
        }
    }
}
