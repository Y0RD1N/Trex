//! Las respuestas del asistente con su formato, sus enlaces y sus mapas.
use std::ops::Range;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TextMergeWithOffset};
use yew::prelude::*;

use crate::plan::PlanBlock;

/// Una cita dentro de otra, y otra… A partir de aquí se sigue leyendo, pero sin más niveles: dibujarlos agotaría la pila.
const DEEPEST: usize = 24;

#[derive(Properties, PartialEq)]
pub struct Props { pub text: AttrValue }

#[component]
pub fn Markdown(Props { text }: &Props) -> Html {
    let text = read(text);
    html! { <div class="r-md">{ text }</div> }
}

/// Una dirección a la que se puede ir desde aquí. Las demás (rutas del equipo, `javascript:`) no llevan a ningún sitio.
pub fn safe_url(url: &str) -> Option<&str> {
    let lower = url.trim_start().get(..8).unwrap_or(url.trim_start()).to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|start| lower.starts_with(start)).then_some(url)
}

fn link(url: &str, inside: Html) -> Html { html! { <a href={safe_url(url).map(str::to_string)} target="_blank" rel="noopener noreferrer">{ inside }</a> } }

/// Algo que se ha abierto y aún no se ha cerrado, con lo que lleva dentro.
struct Open<'a> { tag: Tag<'a>, place: Range<usize>, inside: Vec<Html>, code: String, task: bool }

fn read(source: &str) -> Html {
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let (mut body, mut notes, mut open): (Vec<Html>, Vec<Html>, Vec<Open>) = Default::default();
    for (event, place) in TextMergeWithOffset::new(Parser::new_ext(source, options).into_offset_iter()) {
        let piece = match event {
            Event::Start(tag) => { open.push(Open { tag, place, inside: Vec::new(), code: String::new(), task: false }); continue; }
            Event::End(_) => {
                let Some(done) = open.pop() else { continue };
                if let Tag::FootnoteDefinition(_) = done.tag { notes.push(html! { <li>{ done.inside }</li> }); continue; }
                if open.len() >= DEEPEST { open.last_mut().map_or(&mut body, |parent| &mut parent.inside).extend(done.inside); continue; }
                close(source, done, &open)
            }
            Event::Text(text) => {
                if let Some(Open { tag: Tag::CodeBlock(_), code, .. }) = open.last_mut() { code.push_str(&text); continue; }
                if open.iter().any(|open| matches!(open.tag, Tag::Link { .. })) { text.to_string().into() } else { with_links(&text) }
            }
            Event::Code(code) => html! { <code>{ code.to_string() }</code> },
            // Lo que parece HTML se enseña como se escribió.
            Event::Html(text) | Event::InlineHtml(text) => text.to_string().into(),
            Event::SoftBreak => "\n".into(),
            Event::HardBreak => html! { <br /> },
            Event::Rule => html! { <hr /> },
            // Sin enlace a la nota: cambiar la dirección de la página cerraría el chat.
            Event::FootnoteReference(name) => html! { <sup>{ name.to_string() }</sup> },
            Event::TaskListMarker(checked) => {
                if let Some(item) = open.iter_mut().rev().find(|open| matches!(open.tag, Tag::Item)) { item.task = true; }
                html! { <><input type="checkbox" disabled=true {checked} />{ " " }</> }
            }
            Event::InlineMath(text) | Event::DisplayMath(text) => text.to_string().into(),
        };
        open.last_mut().map_or(&mut body, |parent| &mut parent.inside).push(piece);
    }
    html! { <>{ body }if !notes.is_empty() { <ol class="r-notes">{ notes }</ol> }</> }
}

/// Lo que se acaba de cerrar, ya dibujado. `around`: dónde está metido.
fn close(source: &str, done: Open, around: &[Open]) -> Html {
    let Open { tag, place, inside, code, task } = done;
    match tag {
        Tag::Paragraph => html! { <p>{ inside }</p> },
        Tag::Heading { level, .. } => match level {
            HeadingLevel::H1 => html! { <h1>{ inside }</h1> }, HeadingLevel::H2 => html! { <h2>{ inside }</h2> }, HeadingLevel::H3 => html! { <h3>{ inside }</h3> },
            HeadingLevel::H4 => html! { <h4>{ inside }</h4> }, HeadingLevel::H5 => html! { <h5>{ inside }</h5> }, HeadingLevel::H6 => html! { <h6>{ inside }</h6> },
        },
        Tag::Strong => html! { <strong>{ inside }</strong> },
        Tag::Emphasis => html! { <em>{ inside }</em> },
        Tag::Strikethrough => html! { <del>{ inside }</del> },
        Tag::BlockQuote(_) => html! { <blockquote>{ inside }</blockquote> },
        Tag::Link { dest_url, .. } => link(&dest_url, inside.into_iter().collect()),
        // Las imágenes de una respuesta están en el equipo.
        Tag::Image { .. } => Html::default(),
        Tag::CodeBlock(kind) => {
            let code = code.strip_suffix('\n').unwrap_or(&code).to_string();
            let block = html! { <pre><code>{ &code }if !code.is_empty() { { "\n" } }</code></pre> };
            let kind = match &kind { CodeBlockKind::Fenced(about) => about.split_whitespace().next().unwrap_or_default().to_ascii_lowercase(), CodeBlockKind::Indented => String::new() };
            if !matches!(kind.as_str(), "mermaid" | "trex-map") || !source.get(place).is_some_and(|source| is_closed(source, &code)) { return block; }
            html! { <PlanBlock source={code} mermaid={kind == "mermaid"}>{ block }</PlanBlock> }
        }
        Tag::List(Some(start)) => html! { <ol start={(start != 1).then(|| start.to_string())}>{ inside }</ol> },
        Tag::List(None) => html! { <ul>{ inside }</ul> },
        Tag::Item => html! { <li class={task.then_some("is-task")}>{ inside }</li> },
        Tag::Table(_) => {
            let mut rows = inside.into_iter();
            let head = rows.next();
            html! { <table>{ head }if rows.len() > 0 { <tbody>{ for rows }</tbody> }</table> }
        }
        Tag::TableHead => html! { <thead><tr>{ inside }</tr></thead> },
        Tag::TableRow => html! { <tr>{ inside }</tr> },
        Tag::TableCell => {
            let (head, column) = around.last().map_or((false, 0), |row| (matches!(row.tag, Tag::TableHead), row.inside.len()));
            let align = around.iter().rev().find_map(|open| if let Tag::Table(align) = &open.tag { align.get(column) } else { None });
            let style = match align { Some(Alignment::Left) => Some("text-align:left"), Some(Alignment::Center) => Some("text-align:center"), Some(Alignment::Right) => Some("text-align:right"), _ => None };
            if head { html! { <th {style}>{ inside }</th> } } else { html! { <td {style}>{ inside }</td> } }
        }
        _ => inside.into_iter().collect(),
    }
}

/// Un texto con las direcciones que lleva escritas sin más, ya convertidas en enlaces.
fn with_links(text: &str) -> Html {
    let (mut pieces, mut from) = (Vec::<Html>::new(), 0);
    for place in addresses(text) {
        let url = &text[place.clone()];
        pieces.push(text[from..place.start].to_string().into());
        pieces.push(link(&if url.as_bytes()[0].eq_ignore_ascii_case(&b'w') { format!("http://{url}") } else { url.to_string() }, url.to_string().into()));
        from = place.end;
    }
    if from == 0 { return text.to_string().into(); }
    pieces.push(text[from..].to_string().into());
    pieces.into_iter().collect()
}

/// Dónde hay direcciones, con las reglas de GitHub: la puntuación del final y el paréntesis que las encierra no son parte de ellas.
fn addresses(text: &str) -> Vec<Range<usize>> {
    let (mut found, mut from, mut before) = (Vec::new(), 0, ' ');
    for (at, letter) in text.char_indices() {
        let free = before.is_whitespace() || matches!(before, '*' | '_' | '~' | '(');
        before = letter;
        if at < from || !free { continue; }
        let Some(start) = ["https://", "http://", "www."].iter().find(|start| text.as_bytes()[at..].get(..start.len()).is_some_and(|begin| begin.eq_ignore_ascii_case(start.as_bytes()))) else { continue };
        let rest = &text[at..];
        let mut url = &rest[..rest.find(|letter: char| letter.is_whitespace() || letter == '<').unwrap_or(rest.len())];
        loop {
            let shorter = url.trim_end_matches(['?', '!', '.', ',', ':', ';', '*', '_', '~', '\'', '"']);
            let shorter = if shorter.ends_with(')') && shorter.matches(')').count() > shorter.matches('(').count() { &shorter[..shorter.len() - 1] } else { shorter };
            if shorter.len() == url.len() { break; }
            url = shorter;
        }
        if !url.get(start.len()..).is_some_and(|host| host.starts_with(char::is_alphanumeric)) { continue; }
        from = at + url.len();
        found.push(at..from);
    }
    found
}

/// Si un bloque de código ya llegó entero: mientras el asistente escribe, el lector lo da por bueno aunque le falte el cierre.
fn is_closed(source: &str, code: &str) -> bool {
    let lines: Vec<&str> = source.lines().collect();
    let Some(first) = lines.first().map(|line| line.trim_start()).filter(|_| lines.len() > 2) else { return false };
    let Some(mark) = first.chars().next().filter(|mark| matches!(mark, '`' | '~')) else { return false };
    let wide = first.chars().take_while(|letter| *letter == mark).count();
    // Dentro de una cita, cada línea lleva delante la marca de la cita.
    let last = lines[lines.len() - 1].trim_start_matches([' ', '\t', '>']).trim_end();
    if wide < 3 || last.chars().count() < wide || last.chars().any(|letter| letter != mark) { return false; }
    // Un cierre que el lector dejó dentro del código era parte de él.
    code.trim_end().lines().next_back().is_none_or(|line| line.trim() != last)
}

#[cfg(test)]
mod tests {
    use yew::virtual_dom::VNode;

    use super::*;

    /// Lo dibujado, como texto: `p(hola strong(mundo))`.
    fn shape(node: &VNode) -> String {
        match node {
            VNode::VText(text) => text.text.to_string(),
            VNode::VList(list) => list.iter().map(shape).collect(),
            VNode::VTag(tag) => {
                let about = tag.attributes.iter().filter(|(name, _)| matches!(*name, "href" | "style" | "start" | "class")).map(|(_, value)| format!("[{value}]")).collect::<String>();
                format!("{}{about}({})", tag.tag(), tag.children().map(shape).unwrap_or_default())
            }
            VNode::VComp(_) => "MAPA".into(),
            _ => "?".into(),
        }
    }

    fn drawn(text: &str) -> String { shape(&read(text)) }

    #[test]
    fn the_usual_formats_are_drawn() {
        for (text, expected) in [
            ("# Uno\n\nHola **a** *b* ~~c~~ `d`", "h1(Uno)p(Hola strong(a) em(b) del(c) code(d))"),
            ("- a\n- b\n  - c", "ul(li(a)li(bul(li(c))))"),
            ("3. a\n\n4. b", "ol[3](li(p(a))li(p(b)))"),
            ("- [x] hecho\n- [ ] no", "ul(li[is-task](input() hecho)li[is-task](input() no))"),
            ("> a\n> b", "blockquote(p(a\nb))"),
            ("|a|b|\n|:-|-:|\n|1|2|", "table(thead(tr(th[text-align:left](a)th[text-align:right](b)))tbody(tr(td[text-align:left](1)td[text-align:right](2))))"),
            ("|a|\n|-|", "table(thead(tr(th(a))))"),
            ("```rust\nlet a;\n```", "pre(code(let a;\n))"),
            ("a <b>b</b>\n\n<div>\nc\n</div>", "p(a <b>b</b>)<div>\nc\n</div>"),
            ("a  \nb\n\n---", "p(abr()b)hr()"),
            ("Uno[^n].\n\n[^n]: La nota.", "p(Unosup(n).)ol[r-notes](li(p(La nota.)))"),
            ("[a](https://a.b) [m](javascript:x) [r][1]\n\n[1]: http://c.d", "p(a[https://a.b](a) a(m) a[http://c.d](r))"),
            ("![foto](C:/a.png)fin", "p(fin)"),
            ("Mira https://a.b/c_d, y [https://x.y](https://z.w)", "p(Mira a[https://a.b/c_d](https://a.b/c_d), y a[https://z.w](https://x.y))"),
            ("```\n```", "pre(code())"),
            ("```trex-map\n{}\n```", "MAPA"),
            ("```trex-map\n{}", "pre(code({}\n))"),
        ] { assert_eq!(drawn(text), expected, "{text}"); }
    }

    #[test]
    fn nothing_breaks_it() {
        // Con estos falla el lector de la ventana.
        for text in ["1. ```diff\n- a\n+ b\n```", "1. ~~~\n- [^1]:", "- | a |\n  | --- |\n- <", "1. <?\n- "] { assert!(!drawn(text).is_empty(), "{text}"); }
        for deep in [">".repeat(6000), "- ".repeat(3000), "*a ".repeat(2000), "[".repeat(6000), format!("{}a{}", "*".repeat(3000), "*".repeat(3000))] {
            fn depth(node: &VNode) -> usize { match node { VNode::VTag(tag) => 1 + tag.children().map_or(0, depth), VNode::VList(list) => list.iter().map(depth).max().unwrap_or(0), _ => 0 } }
            assert!(depth(&read(&deep)) <= DEEPEST + 1);
        }
    }

    #[test]
    fn bare_addresses_are_found() {
        let found = |text: &str| addresses(text).into_iter().map(|place| text[place].to_string()).collect::<Vec<_>>();
        assert_eq!(found("http://localhost:1420/a?b=c&d. (ver https://a.b/x_(y)) www.trex.dev!"), ["http://localhost:1420/a?b=c&d", "https://a.b/x_(y)", "www.trex.dev"]);
        assert_eq!(found("HTTPS://Á.es/ñ, xhttps://no.es https:// http://. www. «https://a.b»"), ["HTTPS://Á.es/ñ"]);
    }

    #[test]
    fn only_web_addresses_are_followed() {
        for url in ["https://trex.dev", "HTTP://a.b", "mailto:a@b.c"] { assert!(safe_url(url).is_some(), "{url}"); }
        for url in ["javascript:alert(1)", "C:/obras/a.txt", "file:///etc/passwd", "data:text/html,x", "#parte", "", "ñandúes"] { assert!(safe_url(url).is_none(), "{url}"); }
    }

    #[test]
    fn a_map_waits_until_it_has_arrived_whole() {
        let closed = |text: &str| drawn(text).contains("MAPA");
        assert!(closed("```trex-map\n{}\n```"));
        assert!(closed("~~~~mermaid\ngraph TD\n~~~~\nfin"));
        assert!(closed("> ```trex-map\n> {}\n> ```"));
        assert!(closed("- uno\n\n  ```trex-map\n  {}\n  ```"));
        for open in ["```trex-map\n{}", "```trex-map\n{}\n``", "```trex-map\n```", "````trex-map\n{}\n```"] { assert!(!closed(open), "{open}"); }
    }
}
