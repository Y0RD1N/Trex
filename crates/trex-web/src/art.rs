//! Los dibujos de la página. Los iconos y las ilustraciones son los mismos archivos que usa la ventana.
use std::fmt::Write;

use trex_engine::chat::strata::strata;
use yew::{AttrValue, Html};

macro_rules! icons {
    ($($name:ident $file:literal),* $(,)?) => { $(pub const $name: &str = include_str!(concat!("../../../desktop/assets/icons/", $file, ".svg"));)* };
}

icons! {
    ALERT "alert", ARROW_RIGHT "arrow-right", ARROW_UP "arrow-up", CHECK "check", CHEVRON "chevron", CLOSE "close", FILE "file", IMAGE "image", LINES "lines",
    MAP "map", PENCIL "pencil", PHONE "phone", PLUS "plus", QUESTION "question", STOP "stop",
    PLAN_BACK "plan-back", PLAN_BOTH "plan-both", PLAN_EXPAND "plan-expand", PLAN_FOCUS "plan-focus", PLAN_GO "plan-go", PLAN_MAP "plan-map", PLAN_PAPER "plan-paper",
}

const FOLDER: &str = include_str!("../../../desktop/assets/icons/folder.svg");
const BONE: &str = include_str!("../../../desktop/assets/icons/trex-bone.svg");
const SHADE: &str = include_str!("../../../desktop/assets/icons/trex-shade.svg");
const EYE: &str = include_str!("../../../desktop/assets/icons/trex-eye.svg");

/// La etiqueta `<svg>` de un archivo y lo que lleva dentro.
fn parts(svg: &str) -> (&str, &str) {
    let inside = svg.find('>').map_or(svg.len(), |end| end + 1);
    (&svg[..inside], &svg[inside..svg.rfind("</svg>").unwrap_or(svg.len())])
}

/// El valor de un atributo de esa etiqueta.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
    rest.split('"').next()
}

fn raw(svg: String) -> Html { Html::from_html_unchecked(AttrValue::from(svg)) }

fn drawn(svg: &str, size: u32, stroke: Option<f32>, extra: &str) -> String {
    let (tag, inside) = parts(svg);
    let mut out = format!("<svg width=\"{size}\" height=\"{size}\" aria-hidden=\"true\"{extra}");
    for name in ["viewBox", "fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin"] {
        let Some(value) = attribute(tag, name) else { continue };
        let _ = match stroke.filter(|_| name == "stroke-width") { Some(stroke) => write!(out, " {name}=\"{stroke}\""), None => write!(out, " {name}=\"{value}\"") };
    }
    // En los archivos el color es negro, que en la ventana se tiñe; aquí es el del texto que lo rodea.
    format!("{out}>{inside}</svg>").replace("#000", "currentColor")
}

pub fn icon(svg: &str, size: u32) -> Html { raw(drawn(svg, size, None, "")) }

/// Con el trazo de otro grosor.
pub fn bold(svg: &str, size: u32, stroke: f32) -> Html { raw(drawn(svg, size, Some(stroke), "")) }

/// Mirando a la izquierda.
pub fn flipped(svg: &str, size: u32, stroke: f32) -> Html { raw(drawn(svg, size, Some(stroke), " style=\"transform:rotate(180deg)\"")) }

pub fn dot(size: u32) -> Html {
    raw(format!("<svg width=\"{size}\" height=\"{size}\" viewBox=\"0 0 24 24\" aria-hidden=\"true\"><circle cx=\"12\" cy=\"12\" r=\"4.6\" fill=\"currentColor\"/></svg>"))
}

/// El cráneo de la marca, igual que en el equipo. `size` es el alto.
pub fn brand(size: u32) -> Html {
    let (tag, bone) = parts(BONE);
    let place = attribute(tag, "viewBox").unwrap_or("2 2 29 18");
    let side = |at: usize| place.split(' ').nth(at).and_then(|side| side.parse::<f32>().ok()).unwrap_or(1.);
    let width = (size as f32 * side(2) / side(3)).round();
    raw(format!("<svg class=\"r-brand\" width=\"{width}\" height=\"{size}\" viewBox=\"{place}\" aria-hidden=\"true\">{bone}<g opacity=\".55\">{}</g><g class=\"r-brand-eye\">{}</g></svg>",
        parts(SHADE).1, parts(EYE).1))
}

/// La carpeta de un proyecto sin logo, con sus estratos en la mitad de abajo: se lee como carpeta y no hay dos iguales.
pub fn folder(seed: &str, size: u32) -> Html {
    /// Hasta dónde llega el sedimento, en la caja de 24.
    const TOP: f32 = 11.6;
    const HEIGHT: f32 = 7.4;
    let outline = parts(FOLDER).1;
    let (mut layers, mut y) = (String::new(), TOP);
    for (height, color) in strata(seed) {
        let height = height as f32 * HEIGHT / 20.;
        // Un pelo de solape para que no queden rendijas entre estratos.
        let _ = write!(layers, "<rect y=\"{y:.2}\" width=\"24\" height=\"{:.2}\" fill=\"#{color:06x}\"/>", height + 0.02);
        y += height;
    }
    // El recorte es el mismo en todas: da igual cuál de ellas lo ponga.
    raw(format!("<svg class=\"project-core\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 24 24\" aria-hidden=\"true\"><clipPath id=\"sediment\">{outline}</clipPath><g clip-path=\"url(#sediment)\">\
        <rect width=\"24\" height=\"24\" fill=\"currentColor\" opacity=\".1\"/>{layers}</g><g fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linejoin=\"round\">{outline}</g></svg>"))
}

/// Un zarpazo: tres arañazos que se marcan uno tras otro y se desvanecen, como en el equipo. Cada uno es una diagonal sobre
/// una retícula de 11 × 11, en dos mitades que se marcan en pasos seguidos; las puntas, más suaves.
pub fn loader(size: u32) -> Html {
    let mut halves = String::new();
    for (sum, first, last) in [(7, 0, 7), (10, 0, 10), (13, 3, 10)] {
        let middle = first + (last - first + 1) / 2;
        for rows in [first..=middle, middle + 1..=last] {
            halves.push_str("<g>");
            for y in rows {
                let soft = if y == first || y == last { " opacity=\".55\"" } else { "" };
                let _ = write!(halves, "<rect x=\"{}\" y=\"{y}\" width=\"1\" height=\"1\"{soft}/>", sum - y);
            }
            halves.push_str("</g>");
        }
    }
    raw(format!("<svg class=\"r-loader\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 11 11\" shape-rendering=\"crispEdges\" aria-hidden=\"true\">{halves}</svg>"))
}

/// La ilustración de una etapa de un plan.
pub fn stage(icon: &str, entry: bool) -> Html {
    macro_rules! pictures { ($($name:literal),*) => { match icon { $($name => include_str!(concat!("../../../desktop/assets/plan/", $name, ".svg")),)* _ => include_str!("../../../desktop/assets/plan/build.svg") } }; }
    let picture = match icon {
        "code" if entry => include_str!("../../../desktop/assets/plan/code-entry.svg"),
        _ => pictures!("sources", "write", "review", "web", "mail", "code", "build", "test", "launch", "data", "idea", "decision", "claude", "antigravity", "terminal",
            "chip", "browser", "panel", "result"),
    };
    raw(picture.replacen("<svg", "<svg class=\"pd-art\" aria-hidden=\"true\"", 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_takes_the_color_and_the_size_asked() {
        let svg = drawn(ALERT, 15, Some(2.), "");
        assert!(svg.starts_with("<svg width=\"15\" height=\"15\" aria-hidden=\"true\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\""), "{svg}");
        assert!(svg.ends_with("</svg>") && !svg.contains("#000"));
        // El cuadrado de detener va relleno, sin trazo.
        assert!(!drawn(STOP, 13, None, "").contains("stroke"));
    }
}
