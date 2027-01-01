//! El texto de las respuestas. La biblioteca lee el Markdown y lo pinta; aquí se le da el aspecto de Trex y se dibujan a mano los
//! bloques de código, los apartados, los avisos y los archivos que comparte el asistente (`Markdown.tsx` y `SharedFiles.tsx`).
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};

use gpui_kit::component::text::{MarkdownExtensions, MarkdownNode, TextView, TextViewStyle};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use markdown::mdast::Node;
use regex::Regex;
use trex_engine::chat::state::ChatItem;
use trex_engine::launch::images::library_photo_id;
use trex_engine::chat::references::{base_name, file_kind, file_kind_label, folder_label, format_bytes, FileKind};

use super::diagram;
use super::media::{read, Media};
use super::studio::{file_acts, Studio};
use super::viewer::{self, Seen};
use crate::far;
use crate::files;
use crate::look::{icon, Look, MONO};
use crate::reader;
use crate::ui::{copy_button, icon_button, press, u, Pressable, BASE};

/// Un archivo que el asistente dejó en una línea para él solo.
#[derive(Debug, Clone, PartialEq)]
pub struct Attached { pub path: String, pub label: String }

pub struct Code { pub language: String, pub text: SharedString }

/// Cómo se lee el texto de un chat. Se crea una vez por chat: lo que ya se leyó no se vuelve a leer.
#[derive(Clone)]
pub struct Prose { extensions: MarkdownExtensions, cwd: SharedString, live: Option<Arc<Prose>> }

impl Prose {
    pub fn new(cwd: &str) -> Self { Self::drawing(cwd, None) }

    /// El de un chat con imágenes: las de su biblioteca llevan sus acciones.
    pub fn drawing(cwd: &str, studio: Option<WeakEntity<Studio>>) -> Self { Self { live: Some(Arc::new(Self::reading(cwd, true, studio.clone()))), ..Self::reading(cwd, false, studio) } }

    /// El mismo, para una respuesta que aún llega.
    pub fn live(&self, live: bool) -> &Self { self.live.as_deref().filter(|_| live).unwrap_or(self) }

    fn reading(cwd: &str, live: bool, studio: Option<WeakEntity<Studio>>) -> Self {
        let (folder, shown) = (cwd.to_string(), cwd.to_string());
        let extensions = MarkdownExtensions::default().raw_html(false)
            .block_parser(move |node, cx| match node {
                Node::Code(code) => {
                    let block = Code { language: code.lang.clone().unwrap_or_default().to_lowercase(), text: code.value.clone().into() };
                    Some(match diagram::read(block, cx.node_source(node).unwrap_or_default()) { Ok(drawing) => MarkdownNode::new("diagrama", drawing), Err(block) => MarkdownNode::new("codigo", block) }.text(code.value.clone()))
                }
                Node::Heading(heading) if heading.depth == 2 => { let title = plain(&heading.children)?; Some(MarkdownNode::new("apartado", ()).text(title)) }
                _ => None,
            })
            .block_parser(move |node, cx| {
                if !matches!(node, Node::Paragraph(_) | Node::List(_)) { return None; }
                let files = attachments(cx.node_source(node)?, &folder)?;
                let text = files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>().join("\n");
                Some(MarkdownNode::new("archivos", files).text(text))
            })
            .block_renderer("codigo", |node, window, cx| node.data::<Code>().map_or_else(|| div().into_any_element(), |code| code_view(code, node.source_range().map_or(0, |range| range.start), window, cx)))
            .block_renderer("diagrama", move |node, window, cx| diagram::diagram(node, live, window, cx))
            .block_renderer("apartado", |node, _, cx| section(node.as_text().to_string().into(), Look::of(cx)))
            .block_renderer("archivos", move |node, window, cx| file_cards(node.data::<Vec<Attached>>().map_or(&[], Vec::as_slice), &shown, studio.as_ref().and_then(WeakEntity::upgrade).as_ref(), window, cx));
        let extensions = [("note", "Nota", "info"), ("tip", "Consejo", "spark"), ("important", "Importante", "info"), ("warning", "Advertencia", "alert"), ("caution", "Precaución", "alert")]
            .into_iter().fold(extensions, |extensions, (name, title, mark)| extensions.block_surface(name, move |_, cx| callout(name, title, mark, Look::of(cx))));
        Self { extensions, cwd: cwd.to_string().into(), live: None }
    }

    /// Un texto con formato. `size` es la letra del chat, que se elige en Ajustes.
    pub fn view(&self, id: impl Into<ElementId>, text: impl Into<SharedString>, size: f32, look: Look) -> Div {
        let cwd = self.cwd.clone();
        let mut style = TextViewStyle::default().paragraph_gap(u(size * 0.85))
            .heading_font_size(|level, base| base * match level { 1 => 1.45, 2 => 1., 3 => 1.07, _ => 0.98 })
            .table(scrolled(StyleRefinement::default().rounded(u(12.)).border_1().border_color(look.border)))
            .table_head(StyleRefinement::default().bg(look.text.opacity(0.03)).font_weight(FontWeight::SEMIBOLD))
            .table_cell(StyleRefinement::default().px(u(12.)).py(u(8.)).text_size(u(size * 0.92)));
        style.heading_base_font_size = px(size);
        div().w_full().text_size(u(size)).line_height(relative(1.7)).text_color(look.text.blend(look.muted.opacity(0.12)))
            .child(TextView::markdown(id, text).selectable(true).style(style).markdown_extensions(self.extensions.clone())
                .inline_code_style(StyleRefinement::default().font_family(MONO).text_size(relative_size(size, 0.85)).px(px(5.)).py(px(1.)).rounded(px(4.)).border_1().border_color(look.border).bg(look.inset).text_color(look.text))
                .list_style(StyleRefinement::default().text_color(look.dim))
                .blockquote_style(StyleRefinement::default().px(u(14.)).py(u(8.)).border_color(look.strong).rounded_r(u(10.)).bg(look.text.opacity(0.03)).text_color(look.muted))
                .link_tooltip(|url, window, cx| Tooltip::new(url.clone()).build(window, cx))
                .on_link_click(move |url, _, window, cx| follow_link(url, &cwd, window, cx)))
    }
}

fn relative_size(size: f32, part: f32) -> Rems { u(size * part) }

/// Se desplaza hacia los lados si no cabe.
fn scrolled(mut style: StyleRefinement) -> StyleRefinement { style.overflow.x = Some(Overflow::Scroll); style }

/// Abre un enlace: las webs, en el navegador; los archivos, en su visor o con su programa.
fn follow_link(url: &str, cwd: &str, window: &mut Window, cx: &mut App) {
    let web = ["http://", "https://", "mailto:"].iter().any(|start| url.to_ascii_lowercase().starts_with(start));
    if web { cx.open_url(url); return; }
    let Some(path) = far::linked(url, cwd) else { return };
    if file_kind(&path) != FileKind::Image { reader::show(&path, base_name(&path), cwd, cx); return; }
    let (image, cwd) = (read(&path, cx), cwd.to_string());
    window.spawn(cx, async move |cx| {
        let image = image.await;
        let _ = cx.update(|window, cx| match image {
            Ok(image) => viewer::show(vec![Seen { name: base_name(&path).to_string().into(), image, path: Some(path) }], 0, window, cx),
            Err(_) => reader::show(&path, base_name(&path), &cwd, cx),
        });
    }).detach();
}

/// El texto de un título sin formato, o nada si lleva algo más.
fn plain(children: &[Node]) -> Option<String> {
    children.iter().map(|child| match child { Node::Text(text) => Some(text.value.as_str()), Node::InlineCode(code) => Some(code.value.as_str()), _ => None }).collect::<Option<String>>()
}

/// Los archivos de un párrafo o de una lista cuyas líneas son todas enlaces a rutas locales. Se leen del texto original:
/// Markdown no entiende una ruta de Windows con espacios. Las imágenes sueltas se ven igual.
fn attachments(source: &str, cwd: &str) -> Option<Vec<Attached>> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^(?:[-*+]\s+|\d+[.)]\s+)?!?\[([^\]\n]+)\]\(\s*<?([^\n]*?)>?(?:\s+"[^"]*")?\s*\)[\s,;·•–—-]*$"#).expect("expresión fija"));
    let mut found: Vec<Attached> = Vec::new();
    for line in source.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let parts = LINE.captures(line)?;
        if parts[2].contains("](") { return None; }
        // `tidy` dobla las barras de una ruta de Windows para que Markdown no se las coma; aquí se lee del texto original.
        let written = &parts[2];
        let path = far::linked(&if written.contains(r":\\") || written.starts_with(r"\\\\") { written.replace(r"\\", r"\") } else { written.to_string() }, cwd)?;
        let label = parts[1].trim().trim_matches(['*', '_', '`']).to_string();
        let label = if label.is_empty() || label == far::bare(&path) || label.contains('/') { base_name(&path).to_string() } else { label };
        if !found.iter().any(|file| file.path == path) { found.push(Attached { path, label }); }
    }
    (!found.is_empty()).then_some(found)
}

/// Un apartado es un rótulo con regla («Cambios ────────»).
fn section(title: SharedString, look: Look) -> Div {
    div().w_full().pt(u(8.)).flex().items_center().gap(u(12.)).font_family(MONO).text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.3)).text_color(look.text)
        .child(div().min_w_0().child(title)).child(div().flex_1().h(px(1.)).bg(look.border))
}

fn callout(name: &str, title: &'static str, mark: &str, look: Look) -> Div {
    let color = match name { "tip" => look.ok_tint.solid, "important" => look.info_tint.solid, "warning" => look.warn_tint.solid, "caution" => look.danger_tint.solid, _ => look.muted };
    div().px(u(14.)).py(u(10.)).rounded(u(10.)).border_1().border_l_3().border_color(color.opacity(0.4)).bg(color.opacity(0.07))
        .child(div().flex().items_center().gap(u(6.)).mb(u(4.)).text_color(color).font_weight(FontWeight::SEMIBOLD).text_size(u(BASE * 0.93)).child(icon(mark, 15.).text_color(color)).child(title))
}

/// El nombre de un lenguaje y su color, los de GitHub.
fn language(name: &str) -> (SharedString, Option<u32>) {
    let (shown, color) = match name {
        "trex-map" => ("Plan de Trex", 0x64dac7), "ts" | "typescript" => ("TypeScript", 0x3178c6), "tsx" => ("TSX", 0x3178c6), "js" | "javascript" | "mjs" => ("JavaScript", 0xf1e05a), "jsx" => ("JSX", 0xf1e05a),
        "json" | "jsonc" => ("JSON", 0xcbcb41), "sh" | "shell" => ("Shell", 0x89e051), "bash" => ("Bash", 0x89e051), "zsh" => ("Zsh", 0x89e051), "console" => ("Terminal", 0x89e051),
        "ps1" | "powershell" => ("PowerShell", 0x5391fe), "py" | "python" => ("Python", 0x3572a5), "rs" | "rust" => ("Rust", 0xdea584), "go" => ("Go", 0x00add8), "java" => ("Java", 0xb07219),
        "kt" | "kotlin" => ("Kotlin", 0xa97bff), "swift" => ("Swift", 0xf05138), "rb" | "ruby" => ("Ruby", 0xcc342d), "php" => ("PHP", 0x4f5d95), "c" => ("C", 0xa8b9cc), "cpp" => ("C++", 0xf34b7d),
        "cs" | "csharp" => ("C#", 0x178600), "css" => ("CSS", 0x663399), "scss" => ("SCSS", 0xc6538c), "html" => ("HTML", 0xe34c26), "xml" => ("XML", 0x0060ac), "svg" => ("SVG", 0xff9a00),
        "sql" => ("SQL", 0xe38c00), "yaml" | "yml" => ("YAML", 0xcb171e), "toml" => ("TOML", 0x9c4221), "ini" => ("INI", 0xd1dbe0), "md" | "markdown" => ("Markdown", 0x519aba), "diff" => ("Diff", 0x88dddd),
        "dockerfile" | "docker" => ("Dockerfile", 0x2496ed), "graphql" => ("GraphQL", 0xe10098), "lua" => ("Lua", 0x6b8cff),
        "text" | "txt" | "plaintext" => return ("Texto".into(), None),
        "" => return ("Código".into(), None),
        other => return (other.to_string().into(), None),
    };
    (shown.into(), Some(color))
}

/// Un bloque de código: su lenguaje, el botón de copiar y el código con colores, que se desplaza hacia los lados. `at` es su sitio en el texto.
pub fn code_view(code: &Code, at: usize, window: &mut Window, cx: &mut App) -> AnyElement {
    let look = Look::of(cx);
    let (name, color) = language(&code.language);
    // Dentro va otra vista con su propio bloque: es la que colorea. La valla es más larga que cualquiera de las del código.
    let fence = "`".repeat(code.text.split(|letter| letter != '`').map(str::len).max().unwrap_or(0).max(2) + 1);
    let mut inner = StyleRefinement::default().m_0().px(u(16.)).py(u(12.)).bg(transparent_black()).border_0().rounded_none().font_family(MONO).text_size(u(12.)).line_height(relative(1.65)).whitespace_nowrap();
    inner.overflow.x = Some(Overflow::Scroll);
    div().w_full().rounded(u(18.)).border_1().border_color(look.edge).bg(look.sidebar).overflow_hidden()
        .child(div().h(u(34.)).pl(u(12.)).pr(u(6.)).rounded_t(u(17.)).flex().items_center().justify_between().border_b_1().border_color(look.edge).bg(look.text.opacity(0.025)).text_size(u(11.)).text_color(look.muted)
            .child(div().flex().items_center().gap(u(6.)).font_weight(FontWeight::MEDIUM).child(div().size(u(7.)).rounded_full().bg(color.map_or(look.dim, |color| rgb(color).into()))).child(name))
            .child(copy_button(("copiar-codigo", at), code.text.clone(), "Copiar código", 24., look, window, cx)))
        .child(TextView::markdown(("codigo", at), format!("{fence}{}\n{}\n{fence}", code.language, code.text)).selectable(true).code_block_actions(|_, _, _| div()).style(TextViewStyle::default().paragraph_gap(rems(0.)).code_block(inner)))
        .into_any_element()
}

/// El color de cada tipo de archivo, el de las aplicaciones de oficina.
fn hue(kind: FileKind) -> Option<u32> {
    Some(match kind {
        FileKind::Pdf => 0xe5484d, FileKind::Document => 0x3e7bfa, FileKind::Sheet => 0x30a46c, FileKind::Slides => 0xf76b15, FileKind::Code => 0x8e4ec6, FileKind::Image | FileKind::Video => 0x0d9b8a,
        FileKind::Audio => 0xd6409f, FileKind::Archive => 0xc28a12, FileKind::Text => 0x6f8db8, FileKind::Other => return None,
    })
}

/// La insignia de un archivo: su extensión sobre el color de su tipo.
pub fn file_badge(path: &str, folder: bool, look: Look) -> Div {
    let ending = base_name(path).rsplit_once('.').map(|(_, ending)| ending.to_uppercase()).filter(|ending| (1..=4).contains(&ending.len()) && ending.chars().all(|letter| letter.is_ascii_alphanumeric()));
    let color = hue(file_kind(path)).filter(|_| !folder).map(|color| -> Hsla { rgb(color).into() });
    let (back, ink) = color.map_or((look.inset, look.muted), |color| (look.inset.blend(color.opacity(0.15)), look.text.blend(color.opacity(0.78))));
    div().flex_none().size(u(36.)).flex().items_center().justify_center().rounded(u(12.)).bg(back).text_color(ink).font_family(MONO).font_weight(FontWeight::BOLD).text_size(u(11.))
        .child(match ending { _ if folder => icon("folder", 17.).text_color(ink).into_any_element(), Some(ending) => ending.into_any_element(), None => icon("file", 17.).text_color(ink).into_any_element() })
}

/// Las imágenes de la biblioteca que se ven en las respuestas. Un enlace dentro de una frase no la enseña.
pub fn pictured(items: &[ChatItem], cwd: &str) -> HashSet<String> {
    items.iter().filter_map(|item| if let ChatItem::Text(text) = item { Some(text.text.as_str()) } else { None }).filter(|text| text.to_ascii_lowercase().contains(".png")).flat_map(|text| {
        let (mut blocks, mut fence) = (vec![String::new()], false);
        for line in text.lines() {
            if ["```", "~~~"].iter().any(|mark| line.trim_start().starts_with(mark)) { fence = !fence; blocks.push(String::new()); continue; }
            if fence { continue; }
            if line.trim().is_empty() { blocks.push(String::new()); } else if let Some(block) = blocks.last_mut() { block.push_str(line); block.push('\n'); }
        }
        blocks
    }).filter_map(|block| attachments(&block, cwd)).flatten().filter_map(|file| library_photo_id(far::bare(&file.path))).collect()
}

fn file_cards(files: &[Attached], cwd: &str, studio: Option<&Entity<Studio>>, _: &mut Window, cx: &mut App) -> AnyElement {
    let look = Look::of(cx);
    // Desde cualquiera de ellas se pasa a las demás.
    let album: Vec<(SharedString, Seen)> = files.iter().filter(|file| file_kind(&file.path) == FileKind::Image).filter_map(|file| {
        let image = Media::of(cx).update(cx, |media, cx| media.info(&file.path, cx).filter(|info| info.exists && !info.is_dir).and_then(|_| media.picture(&file.path, cx).ready()))?;
        Some((file.path.clone().into(), Seen { name: file.label.clone().into(), image, path: Some(file.path.clone()) }))
    }).collect();
    div().w_full().flex().flex_wrap().gap(u(8.)).children(files.iter().map(|file| file_card(file, cwd, &album, studio, look, cx))).into_any_element()
}

/// Un archivo que se puede abrir: su tipo, su tamaño y dónde está. Una imagen además se ve.
fn file_card(file: &Attached, cwd: &str, album: &[(SharedString, Seen)], studio: Option<&Entity<Studio>>, look: Look, cx: &mut App) -> Div {
    let media = Media::of(cx);
    let (info, home) = media.update(cx, |media, cx| (media.info(&file.path, cx), media.home.clone()));
    let (kind, folder) = (file_kind(&file.path), info.as_ref().is_some_and(|info| info.is_dir));
    let there = info.as_ref().is_some_and(|info| info.exists);
    let picture = (kind == FileKind::Image && there && !folder).then(|| media.update(cx, |media, cx| media.picture(&file.path, cx)));
    let missing = info.as_ref().is_some_and(|info| !info.exists);
    let size = info.filter(|info| info.exists && !info.is_dir).map(|info| format_bytes(info.size));
    let detail = if missing { "No se encuentra el archivo".to_string() } else {
        [Some(if folder { "Carpeta".into() } else { file_kind_label(&file.path).to_string() }), size, Some(folder_label(far::bare(&file.path), far::bare(cwd), &home))].into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
    };
    let act = |name: &'static str, label: String| -> Pressable { icon_button(SharedString::from(format!("{name}-{}", file.path)), name, label, 28., look) };
    let (open, show, view, keep) = (file.path.clone(), file.path.clone(), file.path.clone(), file.path.clone());
    let (title, from) = (file.label.clone(), cwd.to_string());
    let seen = album.iter().position(|(path, _)| path == &file.path).map(|at| (album.iter().map(|(_, seen)| seen.clone()).collect::<Vec<_>>(), at));
    let acts = studio.filter(|_| picture.is_some()).map(|studio| file_acts(studio, &file.path, &file.label, look, cx)).unwrap_or_default();
    let crowded = !acts.is_empty();
    let face = seen.clone();
    div().w_full().max_w(u(if picture.is_some() { 420. } else { 370. })).flex().flex_col().rounded(u(16.)).border_1().border_color(look.subtle).bg(look.surface).overflow_hidden()
        .when_some(picture, |card, picture| card.child(div().h(u(210.)).w_full().rounded_t(u(15.)).flex().items_center().justify_center().border_b_1().border_color(look.border).bg(look.inset).text_size(u(12.)).text_color(look.dim).when_some(face, |view, (faces, at)| view.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, window, cx| viewer::show(faces.clone(), at, window, cx)))
            .child(match picture.ready() { Some(image) => img(image).size_full().rounded_t(u(15.)).object_fit(ObjectFit::Contain).into_any_element(), None => div().child(if matches!(picture, super::media::Picture::Failed) { "Sin vista previa" } else { "" }).into_any_element() })))
        // Si las acciones de una imagen no caben junto al nombre, pasan debajo.
        .child(div().flex().items_center().gap(u(4.)).p(u(4.)).pr(u(6.)).when(crowded, |row| row.flex_wrap())
            .child(press(SharedString::from(format!("ver-{}", file.path)), format!("Abrir {}", file.label), look).flex_1().min_w_0().when(crowded, |main| main.flex_basis(u(150.))).gap(u(10.)).p(u(6.)).rounded(u(10.)).when(!there, |main| main.cursor_default())
                .when(kind != FileKind::Image || folder, |main| main.child(file_badge(&file.path, folder, look)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).line_height(relative(1.35))
                    .child(div().truncate().text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(if missing { look.muted } else { look.text }).child(file.label.clone()))
                    .child(div().truncate().text_size(u(11.)).text_color(if missing { look.danger } else { look.dim }).child(detail)))
                .when(there, |main| main.on_click(move |_, window, cx| match &seen { Some((faces, at)) => viewer::show(faces.clone(), *at, window, cx), None => reader::show(&view, &title, &from, cx) })))
            .children(acts)
            .when(there, |row| row
                .child(act("external", format!("Abrir {} con su programa", file.label)).on_click(move |_, _, cx| files::open(&open, cx)))
                .when(far::server_of(&show).is_none(), |row| row.child(act("folder", format!("Mostrar {} en su carpeta", file.label)).on_click(move |_, _, cx| files::reveal(&show, cx))))
                .when(!folder, |row| row.child(act("download", format!("Guardar una copia de {}", file.label)).on_click(move |_, _, cx| files::save(&keep, cx))))))
}

/// Prepara lo que escribió el asistente: quita las etiquetas de un plan y rehace los enlaces a rutas de Windows, que Markdown
/// no entiende si llevan espacios y estropea si no (`\\.` es un punto escapado). El código se deja como está.
pub fn tidy(text: &str) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(!?\[[^\]\n]+\])\(\s*<?((?:[a-z]:[\\/]|\\\\)[^\n]*?\.[a-z0-9]{1,8}(?::\d+(?::\d+)?)?)>?\s*\)").expect("expresión fija"));
    let text = text.replace("<trex_plan>", "").replace("</trex_plan>", "");
    if !text.contains("](") { return text; }
    let mut fence: Option<&str> = None;
    text.split_inclusive('\n').map(|line| {
        let start = line.trim_start();
        if let Some(mark) = ["```", "~~~"].into_iter().find(|mark| start.starts_with(mark)) { fence = match fence { None => Some(mark), Some(open) if open == mark => None, open => open }; return line.into(); }
        if fence.is_some() { return line.to_string(); }
        LINK.replace_all(line, |found: &regex::Captures| format!("{}(<{}>)", &found[1], found[2].replace('\\', "\\\\"))).into_owned()
    }).collect()
}

/// Un texto que se enseña tal como se escribió, sin que Markdown lo interprete. Cada cita (`[Imagen 1]`) es un enlace.
pub fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 { out.push_str("\\\n"); }
        // Una línea vacía cortaría el párrafo, y los espacios del principio se perderían.
        if line.trim().is_empty() { out.push('\u{a0}'); continue; }
        let mut start = true;
        for letter in line.chars() {
            match letter {
                ' ' | '\t' if start => out.push_str(if letter == ' ' { "\u{a0}" } else { "\u{a0}\u{a0}" }),
                _ => { start = false; if letter.is_ascii_punctuation() { out.push('\\'); } out.push(letter); }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn paths(source: &str) -> Option<Vec<(String, String)>> { attachments(source, "C:/app").map(|files| files.into_iter().map(|file| (file.path, file.label)).collect()) }

    #[test]
    fn a_line_with_only_a_file_is_a_card() {
        let one = |path: &str, label: &str| Some(vec![(path.to_string(), label.to_string())]);
        assert_eq!(paths("[Informe](<C:/Mis cosas/informe.pdf>)"), one("C:/Mis cosas/informe.pdf", "Informe"));
        assert_eq!(paths(r"[informe.pdf](C:\Mis cosas\informe.pdf)"), one(r"C:\Mis cosas\informe.pdf", "informe.pdf"));
        assert_eq!(paths("![](x)"), None);
        assert_eq!(paths("![Captura](src/a.png)"), one("C:/app/src/a.png", "Captura"));
        assert_eq!(paths("- [a](/x/a.md)\n- [b](/x/b.md)").map(|files| files.len()), Some(2));
        for text in ["Mira [esto](/x/a.md)", "[web](https://example.com)", "[a](/x/a.md) y [b](/x/b.md)", "Nada"] { assert_eq!(paths(text), None, "{text}"); }
    }

    #[test]
    fn a_library_image_is_seen_only_on_its_own_line() {
        let (one, two) = ("a".repeat(64), "b".repeat(64));
        let said = |text: String| vec![ChatItem::Text(trex_engine::chat::state::TextItem { id: "t".into(), message_id: String::new(), text, done: true })];
        assert_eq!(pictured(&said(format!("Hecho:\n\n[faro.png](C:\\b\\{one}.png)\n\nY en [esta](C:/b/{two}.png) cambié el cielo.")), "C:/app"), HashSet::from([one.clone()]));
        assert_eq!(pictured(&said(format!("- [uno](<C:/b/{one}.png>)\n- [dos](<C:/b/{two}.PNG>)")), "C:/app").len(), 2);
        assert!(pictured(&said(format!("```\n[uno](C:/b/{one}.png)\n```\n[otra](C:/b/foto.png)")), "C:/app").is_empty());
    }

    #[test]
    fn what_a_person_writes_is_shown_as_written() {
        assert_eq!(literal("# no *es* un título"), "\\# no \\*es\\* un título");
        assert_eq!(literal("uno\n\n  dos"), "uno\\\n\u{a0}\\\n\u{a0}\u{a0}dos");
        let text = "1. `a` <b> & [c](d) | ~e~\n> f";
        let node = markdown::to_mdast(&literal(text), &markdown::ParseOptions::gfm()).unwrap();
        fn read(node: &Node) -> String { match node { Node::Text(text) => text.value.clone(), Node::Break(_) => "\n".into(), Node::Root(_) | Node::Paragraph(_) => node.children().unwrap().iter().map(read).collect(), other => panic!("{other:?}") } }
        assert_eq!(read(&node), text);
    }

    #[test]
    fn a_windows_path_with_spaces_is_still_a_link() {
        assert_eq!(tidy(r"Mira [la guía](C:\Mis cosas\.docs\a (1).md), y ya"), r"Mira [la guía](<C:\\Mis cosas\\.docs\\a (1).md>), y ya");
        assert_eq!(tidy("```\n[a](C:\\b.md)\n```\n<trex_plan>Uno</trex_plan>"), "```\n[a](C:\\b.md)\n```\nUno");
        assert_eq!(tidy("[web](https://example.com/a.md)"), "[web](https://example.com/a.md)");
    }
}
