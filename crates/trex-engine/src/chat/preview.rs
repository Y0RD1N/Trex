//! Cómo se ve dentro de Trex un archivo que comparte el asistente: Markdown leído, código con colores, tablas, HTML y SVG
//! aislados y PDF. El resto (Word, Excel, comprimidos…) se abre con la aplicación del sistema, y las imágenes, en su visor.
use std::sync::LazyLock;

use regex::Regex;

use crate::chat::references::base_name;
use crate::text::{script_regex, trim};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind { Markdown, Code, Text, Table, Html, Svg, Pdf }

impl PreviewKind {
    /// Si tiene dos vistas: la interpretada y el texto.
    pub fn has_source(self) -> bool { matches!(self, Self::Markdown | Self::Table | Self::Html | Self::Svg) }
}

/// Texto que se lee para la vista previa: lo que pasa de aquí se avisa como recortado.
pub const TEXT_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;
/// Un PDF se pasa entero al visor; más grande, se abre fuera.
pub const PDF_PREVIEW_BYTES: u64 = 64 * 1024 * 1024;
/// Por encima, el código se muestra sin colores.
pub const HIGHLIGHT_CHARS: usize = 300_000;
/// Por encima, un Markdown empieza en su texto: interpretarlo entero tarda.
pub const MARKDOWN_RENDER_CHARS: usize = 1_000_000;
/// Filas de una tabla que se pintan.
pub const TABLE_ROWS: usize = 2000;

fn extension(path: &str) -> String {
    let name = base_name(path).to_lowercase();
    match name.rsplit_once('.') {
        Some((_, end)) if !end.is_empty() && end.bytes().all(|letter| letter.is_ascii_alphanumeric()) => end.into(),
        _ if name == "dockerfile" || name == "makefile" => name,
        _ => String::new(),
    }
}

/// El lenguaje de un archivo de código, con el nombre que espera quien lo colorea. Los que se reconocen pero no tienen
/// colores van como texto.
pub fn preview_language(path: &str) -> Option<&'static str> {
    Some(match extension(path).as_str() {
        "ts" | "mts" | "cts" => "typescript", "tsx" => "tsx", "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "json" | "jsonc" => "json", "py" => "python", "rs" => "rust", "go" => "go", "java" => "java", "kt" => "kotlin",
        "rb" => "ruby", "php" => "php", "c" | "h" => "c", "cpp" | "hpp" | "cc" => "cpp", "cs" => "csharp",
        "css" | "scss" => "css", "html" | "htm" | "xml" | "svg" => "html", "yaml" | "yml" => "yaml", "toml" | "ini" => "toml",
        "sh" | "bash" | "zsh" => "bash", "sql" => "sql", "lua" => "lua", "md" | "markdown" => "markdown",
        "diff" | "patch" => "diff", "graphql" | "gql" => "graphql", "makefile" => "make", "ps1" | "dockerfile" => "text",
        _ => return None,
    })
}

/// Cómo se ve un archivo dentro de la aplicación, o nada si se abre con el sistema.
pub fn preview_kind(path: &str, pdf: bool) -> Option<PreviewKind> {
    match extension(path).as_str() {
        "md" | "markdown" => Some(PreviewKind::Markdown),
        "csv" | "tsv" => Some(PreviewKind::Table),
        "html" | "htm" => Some(PreviewKind::Html),
        "svg" => Some(PreviewKind::Svg),
        "pdf" => pdf.then_some(PreviewKind::Pdf),
        "txt" | "log" | "rst" | "text" | "env" | "gitignore" | "conf" | "cfg" | "properties" => Some(PreviewKind::Text),
        _ => preview_language(path).map(|_| PreviewKind::Code),
    }
}

/// El texto de los bytes leídos, o nada si es binario: tiene un NUL al principio y no es UTF-16. Un carácter cortado al
/// final por el límite se descarta.
pub fn decode_preview(bytes: &[u8]) -> Option<String> {
    let wide = |bytes: &[u8], read: fn([u8; 2]) -> u16| String::from_utf16_lossy(&bytes.chunks_exact(2).map(|pair| read([pair[0], pair[1]])).collect::<Vec<_>>());
    match bytes {
        [0xff, 0xfe, rest @ ..] => return Some(wide(rest, u16::from_le_bytes)),
        [0xfe, 0xff, rest @ ..] => return Some(wide(rest, u16::from_be_bytes)),
        _ => {}
    }
    if bytes.iter().take(8000).any(|byte| *byte == 0) { return None; }
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes));
    Some(text.strip_suffix('\u{fffd}').unwrap_or(&text).to_string())
}

// --- Tablas ------------------------------------------------------------------------

/// Las filas de un CSV o TSV: comillas dobles, `""` dentro de un campo y saltos de línea entre comillas. Solo guarda
/// `limit` filas, pero las cuenta todas.
pub fn parse_delimited(text: &str, delimiter: char, limit: usize) -> (Vec<Vec<String>>, usize) {
    let (mut rows, mut total) = (Vec::new(), 0);
    let (mut row, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let mut end = |row: &mut Vec<String>, field: &mut String| {
        row.push(std::mem::take(field));
        let row = std::mem::take(row);
        if row.len() == 1 && row[0].is_empty() { return; }
        total += 1;
        if rows.len() < limit { rows.push(row); }
    };
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if quoted => if letters.next_if_eq(&'"').is_some() { field.push('"'); } else { quoted = false; },
            _ if quoted => field.push(letter),
            '"' if field.is_empty() => quoted = true,
            '\r' | '\n' => { if letter == '\r' { letters.next_if_eq(&'\n'); } end(&mut row, &mut field); }
            _ if letter == delimiter => row.push(std::mem::take(&mut field)),
            _ => field.push(letter),
        }
    }
    if !field.is_empty() || !row.is_empty() { end(&mut row, &mut field); }
    (rows, total)
}

/// Las columnas con cifras (importes, porcentajes, cantidades) en todas sus celdas con valor.
pub fn numeric_columns(rows: &[Vec<String>], columns: usize) -> Vec<bool> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^[-+]?(?:[0-9\s.,]*[0-9])(?:\s?[%€$£])?$|^[€$£]\s?[-+]?[0-9\s.,]*[0-9]$"));
    (0..columns).map(|column| {
        let mut values = rows.iter().filter_map(|row| row.get(column)).map(|value| trim(value)).filter(|value| !value.is_empty()).peekable();
        values.peek().is_some() && values.all(|value| NUMBER.is_match(value))
    }).collect()
}

/// El separador de una tabla: tabulador en `.tsv`; en `.csv`, coma o punto y coma (Excel en español) según la cabecera.
pub fn table_delimiter(path: &str, text: &str) -> char {
    if extension(path) == "tsv" { return '\t'; }
    let header = text.lines().next().unwrap_or_default();
    if header.matches(';').count() > header.matches(',').count() { ';' } else { ',' }
}

// --- HTML --------------------------------------------------------------------------

/// El documento aislado: no pide nada a internet y solo carga imágenes y fuentes incrustadas. Quien lo enseña lo hace
/// además sin scripts.
pub fn isolated_html(html: &str) -> String {
    static DOCTYPE: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?i)^\s*<!doctype html\s*>"));
    // La norma va antes que cualquier marca recibida, también antes de comentarios y cabeceras mal cerradas.
    let policy = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data: blob:; style-src 'unsafe-inline'; font-src data:; base-uri 'none'; form-action 'none'\">";
    format!("<!doctype html>{policy}{}", DOCTYPE.replace(html, ""))
}

/// Si la página se queda en blanco sin sus scripts: trae alguno y, quitándolo, no hay nada que ver. Es una ayuda para
/// avisar, no la barrera de seguridad del visor.
pub fn needs_script(html: &str) -> bool {
    static PIECE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)<!--.*?(?:-->|$)|<(/?)([A-Za-z][A-Za-z0-9-]*)((?:"[^"]*"|'[^']*'|[^"'>])*)>|[^<]+|<"#).unwrap());
    static HIDDEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?:^|\s)hidden(?:$|[\s=/])"#).unwrap());
    static HIDDEN_FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)type\s*=\s*["']?hidden"#).unwrap());
    const EMPTY: [&str; 13] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];
    const SEEN: [&str; 12] = ["svg", "img", "picture", "video", "audio", "button", "input", "select", "textarea", "progress", "meter", "hr"];
    let mut scripts = false;
    // La etiqueta que no se ve y cuántas iguales hay abiertas dentro: hasta que se cierre, nada cuenta.
    let mut skipping: Option<(String, usize)> = None;
    let mut rest = html;
    while let Some(piece) = PIECE.captures(rest) {
        rest = &rest[piece.get(0).map_or(rest.len(), |all| all.end())..];
        let Some(name) = piece.get(2).map(|name| name.as_str().to_lowercase()) else {
            if skipping.is_none() && !piece[0].starts_with("<!--") && !trim(&piece[0]).is_empty() { return false; }
            continue;
        };
        let closing = !piece[1].is_empty();
        if let Some((hidden, depth)) = &mut skipping {
            if *hidden == name { if closing { *depth -= 1; } else { *depth += 1; } }
            if *depth == 0 { skipping = None; }
            continue;
        }
        if closing { continue; }
        if ["script", "style", "title"].contains(&name.as_str()) {
            scripts |= name == "script";
            // Su contenido no son marcas: se salta entero hasta el cierre.
            let end = format!("</{name}");
            let at = rest.char_indices().map(|(at, _)| at).find(|at| rest.get(*at..at + end.len()).is_some_and(|text| text.eq_ignore_ascii_case(&end)));
            rest = at.map_or("", |at| &rest[at..]);
            continue;
        }
        if name == "template" || HIDDEN.is_match(&piece[3]) { if !EMPTY.contains(&name.as_str()) { skipping = Some((name, 1)); } continue; }
        if SEEN.contains(&name.as_str()) && !(name == "input" && HIDDEN_FIELD.is_match(&piece[3])) { return false; }
    }
    scripts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_code_tables_and_pdfs_are_read_inside_and_the_rest_outside() {
        use PreviewKind::*;
        for (path, kind) in [("informe.md", Markdown), ("README.markdown", Markdown), ("datos.csv", Table), ("datos.TSV", Table), ("pagina.html", Html), ("logo.svg", Svg), ("CV.pdf", Pdf),
            ("app.tsx", Code), ("main.rs", Code), ("C:\\proyecto\\Dockerfile", Code), ("/srv/Makefile", Code), ("datos.json", Code), ("notas.txt", Text), (".env", Text), (".gitignore", Text)] {
            assert_eq!(preview_kind(path, true), Some(kind), "{path}");
        }
        for path in ["informe.docx", "datos.xlsx", "x.zip", "foto.png", "video.mp4", "sin-extension", "C:\\Users\\Ana\\Documents\\"] { assert_eq!(preview_kind(path, true), None, "{path}"); }
        assert_eq!(preview_kind("CV.pdf", false), None);
        assert_eq!((preview_language("C:\\a\\b.tsx"), preview_language("notas.txt")), (Some("tsx"), None));
    }

    #[test]
    fn a_cut_letter_is_dropped_and_binary_data_refused() {
        let bytes = "\u{feff}Acción ✓".as_bytes();
        assert_eq!(decode_preview(bytes).as_deref(), Some("Acción ✓"));
        assert_eq!(decode_preview(&bytes[..bytes.len() - 1]).as_deref(), Some("Acción "));
        assert_eq!(decode_preview(&[0x25, 0x50, 0, 1]), None);
        assert_eq!(decode_preview(&[0xff, 0xfe, 0x48, 0, 0x6f, 0]).as_deref(), Some("Ho"));
    }

    #[test]
    fn a_table_keeps_quoted_fields_and_counts_every_row() {
        let (rows, total) = parse_delimited("nombre,nota\r\n\"Pérez, Ana\",9\n\"Dice \"\"hola\"\"\",7\n\"dos\nlíneas\",5\n\n", ',', TABLE_ROWS);
        assert_eq!(rows, [["nombre", "nota"], ["Pérez, Ana", "9"], ["Dice \"hola\"", "7"], ["dos\nlíneas", "5"]]);
        assert_eq!(total, 4);
        let (rows, total) = parse_delimited("a\n1\n2\n3\n4", ',', 3);
        assert_eq!((rows.len(), total), (3, 5));
        assert_eq!(["a;b;c\n1,5;2;3", "a,b\n1;2"].map(|text| table_delimiter("a.csv", text)), [';', ',']);
        assert_eq!(table_delimiter("a.tsv", "a,b"), '\t');
        let body = [["2026-02-02", "Cliente 1, S.L.", "3", "137,50", "12 %", ""], ["2026-03-03", "Cliente 2", "", "1.275,00 €", "-4%", ""]].map(|row| row.map(String::from).to_vec());
        assert_eq!(numeric_columns(&body, 6), [false, false, true, true, true, false]);
    }

    #[test]
    fn a_page_cannot_reach_the_network_and_says_when_it_needs_scripts() {
        let html = "<link rel=\"stylesheet\" href=\"https://example.com/style.css\"><!-- <head> --><body>hola</body>";
        let isolated = isolated_html(&format!("<!doctype html>{html}"));
        assert!(isolated.starts_with("<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'") && isolated.ends_with(html));
        let shell = "<title>Demo</title><style>body{color:red}</style><div id=\"root\"></div><script>document.body.textContent=\"<p>x</p>\"</script>";
        for (page, needs) in [
            (shell.to_string(), true),
            ("<canvas></canvas><script type=\"module\" src=\"app.js\"></script>".into(), true),
            (format!("{shell}<template><p>Template</p></template><p hidden>Hidden</p>"), true),
            (format!("{shell}<noscript><details open><summary>Plan</summary>Steps</details></noscript>"), false),
            (format!("{shell}<svg><circle r=\"20\"/></svg>"), false),
            (format!("{shell}<main>Plan</main>"), false),
            ("<details><summary>Plan</summary>Etapas</details>".into(), false),
        ] { assert_eq!(needs_script(&page), needs, "{page}"); }
    }
}
