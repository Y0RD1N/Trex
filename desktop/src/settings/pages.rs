//! Las páginas de Ajustes, cómo se agrupan y cómo se encuentran. De `src/settingsNavigation.ts`.
use gpui_kit::SharedString;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Appearance, Window, Sessions, Notifications, Terminal, Cursor, Palette, Shortcuts, Profiles, Messages, Summary, Memory, Skills, Projects, Voice, Audio, Orb,
    Integrations, Browser, Apps, Servers, Remote, About,
}

impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Self::Appearance => "Apariencia", Self::Window => "Ventana", Self::Sessions => "Inicio y cierre", Self::Notifications => "Avisos",
            Self::Terminal => "Texto y shell", Self::Cursor => "Cursor", Self::Palette => "Colores", Self::Shortcuts => "Atajos",
            Self::Profiles => "Perfiles", Self::Messages => "Mensajes en cola", Self::Summary => "Resumen automático", Self::Memory => "Memoria", Self::Skills => "Skills",
            Self::Projects => "Proyectos", Self::Voice => "Conversación", Self::Audio => "Micrófono y dictado", Self::Orb => "Esfera",
            Self::Integrations => "Control del equipo", Self::Browser => "Navegador", Self::Apps => "Aplicaciones", Self::Servers => "Servidores", Self::Remote => "Acceso remoto", Self::About => "Acerca de trex",
        }
    }

    pub fn group(self) -> &'static Group { GROUPS.iter().find(|group| group.pages.contains(&self)).unwrap_or(&ABOUT) }
}

pub struct Group { pub label: &'static str, pub category: &'static str, pub mark: &'static str, pub pages: &'static [Page] }

pub const GROUPS: &[Group] = &[
    Group { label: "General", category: "Preferencias", mark: "settings", pages: &[Page::Appearance, Page::Window, Page::Sessions, Page::Notifications] },
    Group { label: "Terminal", category: "Preferencias", mark: "terminal", pages: &[Page::Terminal, Page::Cursor, Page::Palette] },
    Group { label: "Atajos", category: "Preferencias", mark: "keyboard", pages: &[Page::Shortcuts] },
    Group { label: "Asistentes", category: "Trabajo", mark: "profiles", pages: &[Page::Profiles, Page::Messages, Page::Summary, Page::Memory, Page::Skills] },
    Group { label: "Proyectos", category: "Trabajo", mark: "folder", pages: &[Page::Projects] },
    Group { label: "Voz", category: "Trabajo", mark: "mic", pages: &[Page::Voice, Page::Audio, Page::Orb] },
    Group { label: "Control del equipo", category: "Conexiones", mark: "system", pages: &[Page::Integrations] },
    Group { label: "Navegador", category: "Conexiones", mark: "globe", pages: &[Page::Browser] },
    Group { label: "Aplicaciones", category: "Conexiones", mark: "grid", pages: &[Page::Apps] },
    Group { label: "Servidores", category: "Conexiones", mark: "desktop", pages: &[Page::Servers] },
    Group { label: "Acceso remoto", category: "Conexiones", mark: "phone", pages: &[Page::Remote] },
];

pub const ABOUT: Group = Group { label: "Acerca de trex", category: "", mark: "info", pages: &[Page::About] };

/// Un ajuste que se puede buscar: su página, su nombre, su marca en la página (la de [`super::parts::spot`]) y otras palabras.
type Entry = (Page, &'static str, &'static str, &'static str);

const ENTRIES: &[Entry] = &[
    (Page::Appearance, "Tema", "theme", "claro oscuro sistema"),
    (Page::Appearance, "Color de acento", "accent", "hex rgb hsl"),
    (Page::Appearance, "Tono", "tone", ""),
    (Page::Appearance, "Bienvenida del chat", "greeting", ""),
    (Page::Appearance, "Zoom de la interfaz", "zoom", ""),
    (Page::Appearance, "Formato de hora", "clock", ""),
    (Page::Appearance, "Ocultar barras de desplazamiento automáticamente", "scrollbars", "scroll scrollbar scrollbars desplazamiento ocultar mostrar siempre visibles"),
    (Page::Window, "Marco", "frame", "margen borde redondeado"),
    (Page::Window, "Transparencias", "glass", "cristal opacidad fondo mica acrílico"),
    (Page::Window, "Reducir animaciones", "motion", "movimiento"),
    (Page::Sessions, "Abrir con un asistente", "start", ""),
    (Page::Sessions, "Restaurar la sesión anterior", "start", "reabrir"),
    (Page::Sessions, "Confirmar el cierre", "exit", ""),
    (Page::Sessions, "Mantener en la bandeja", "exit", ""),
    (Page::Sessions, "Los chats siguen al cerrar trex", "exit", "servidor segundo plano fondo continuar"),
    (Page::Notifications, "Notificaciones del escritorio", "", "aviso prueba primer plano"),
    (Page::Terminal, "Tamaño del texto", "size", ""),
    (Page::Terminal, "Shell", "shell", "powershell"),
    (Page::Terminal, "Copiar al seleccionar", "clipboard", ""),
    (Page::Terminal, "Revisar capturas al pegar", "clipboard", ""),
    (Page::Terminal, "Fuente", "font", ""),
    (Page::Terminal, "Historial", "history", "líneas"),
    (Page::Cursor, "Forma y grosor", "", "bloque subrayado barra"),
    (Page::Cursor, "Parpadeo", "blink", ""),
    (Page::Palette, "Paleta del terminal", "", "grafito océano bosque ciruela"),
    (Page::Shortcuts, "Pegar texto e imágenes", "paste", ""),
    (Page::Profiles, "Asistentes y conexiones", "", "claude code codex antigravity trex cli api proveedor predeterminado argumentos"),
    (Page::Summary, "Umbral de tokens", "", "compactación contexto claude codex trex cli"),
    (Page::Messages, "Entrega automática", "", "mensajes en cola durante la tarea después enviar ahora"),
    (Page::Memory, "Memoria global y por proyecto", "", "recuerdos"),
    (Page::Skills, "Skills compartidas", "", "reglas procedimientos aprendizaje automático mejoras agentes"),
    (Page::Projects, "Espacio General", "general", "chats fuera de proyectos sin proyecto limpiar equipo barra lateral ocultar mostrar"),
    (Page::Projects, "Carpetas de proyectos", "folders", ""),
    (Page::Projects, "Lanzador", "launcher", "abrir con atajo volver chat"),
    (Page::Projects, "Espacios de trabajo Git", "worktrees", "worktree repositorio"),
    (Page::Voice, "Modo de llamada", "wake", "oye trex"),
    (Page::Voice, "Conversación en tiempo real", "call", "gemini live interrumpir"),
    (Page::Voice, "Voz de las respuestas", "reply", "elevenlabs local"),
    (Page::Voice, "Actividad de voz", "activity", ""),
    (Page::Audio, "Micrófono", "mic", "filtros"),
    (Page::Audio, "Dictado", "dictation", ""),
    (Page::Audio, "Modelos de voz", "models", "descarga"),
    (Page::Orb, "Posición y tamaño", "", "sonidos activación cierre"),
    (Page::Integrations, "Escritorio", "desktop", "integraciones pantalla monitor ratón desktop chats nuevos"),
    (Page::Integrations, "Modo rápido", "desktop-fast", ""),
    (Page::Integrations, "Percepción local", "desktop-local", "ollama"),
    (Page::Integrations, "Compartir en Gemini Live", "desktop-live", ""),
    (Page::Integrations, "Accesibilidad", "a11y", "integraciones permisos ventana motor uia chats nuevos"),
    (Page::Integrations, "Modo rápido", "a11y-fast", ""),
    (Page::Integrations, "Atajos de teclado", "a11y-keyboard", ""),
    (Page::Integrations, "Capturas de ventanas", "a11y-capture", ""),
    (Page::Integrations, "Privacidad", "privacy", "proveedor datos privados"),
    (Page::Browser, "Extensión del navegador", "", "chrome brave edge emparejar desvincular puerto pestaña perfil captura"),
    (Page::Apps, "Imágenes con Codex", "images", "integraciones generar editar galería prompt chatgpt"),
    (Page::Apps, "GitHub CLI", "github", "integraciones"),
    (Page::Apps, "Blender en vivo", "blender", "integraciones puente"),
    (Page::Apps, "HyperFrames", "hyperframes", "integraciones vídeo"),
    (Page::Apps, "Dependencias", "runtime", "node ffmpeg"),
    (Page::Servers, "Otros equipos", "servers", "ssh raspberry pi linux añadir servidor conectar equipo remoto instalar"),
    (Page::Remote, "Red y puerto", "", "vpn tailscale https"),
    (Page::Remote, "Emparejar un móvil", "", "dispositivos qr"),
    (Page::About, "Versión y plataforma", "version", ""),
    (Page::About, "Archivo de configuración", "config", ""),
    (Page::About, "Actualizaciones", "updates", "claude code codex cli"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Hit { pub page: Page, pub label: SharedString, pub path: SharedString, pub target: SharedString }

/// Sin mayúsculas ni tildes, para comparar.
fn plain(text: &str) -> String {
    text.to_lowercase().chars().map(|letter| match letter { 'á' => 'a', 'é' => 'e', 'í' => 'i', 'ó' => 'o', 'ú' | 'ü' => 'u', 'ñ' => 'n', other => other }).collect::<String>().trim().to_string()
}

/// Lo que coincide con todas las palabras; primero lo que se llama así. `more` son los ajustes que no están en la tabla, como los atajos.
pub fn find(text: &str, more: &[(Page, SharedString, SharedString)]) -> Vec<Hit> {
    let query = plain(text);
    if query.is_empty() { return Vec::new(); }
    let titles = GROUPS.iter().chain([&ABOUT]).flat_map(|group| group.pages).map(|page| (*page, page.name().into(), SharedString::default(), ""));
    let entries = ENTRIES.iter().map(|(page, label, target, words)| (*page, SharedString::from(*label), SharedString::from(*target), *words));
    let more = more.iter().map(|(page, label, target)| (*page, label.clone(), target.clone(), ""));
    let mut found: Vec<(usize, Hit)> = titles.chain(entries).chain(more).filter_map(|(page, label, target, words)| {
        let group = page.group();
        let scope = if target.starts_with("desktop") { "Escritorio" } else if target.starts_with("a11y") { "Accesibilidad" } else { page.name() };
        let mut path: Vec<&str> = Vec::new();
        for part in [group.category, group.label, scope] { if !part.is_empty() && part != label.as_ref() && !path.contains(&part) { path.push(part); } }
        let (name, path) = (plain(&label), path.join(" · "));
        let all = plain(&format!("{} {label} {path} {words}", page.name()));
        if !query.split_whitespace().all(|word| all.contains(word)) { return None; }
        let score = if name == query { 0 } else if name.starts_with(&query) { 1 } else if name.contains(&query) { 2 } else { 3 };
        Some((score, Hit { page, label, path: path.into(), target }))
    }).collect();
    found.sort_by_key(|(score, _)| *score);
    found.into_iter().map(|(_, hit)| hit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_called_like_that_comes_first_without_minding_accents() {
        let hits = find("tamano", &[]);
        assert_eq!((hits[0].page, hits[0].label.as_ref(), hits[0].path.as_ref()), (Page::Terminal, "Tamaño del texto", "Preferencias · Terminal · Texto y shell"));
        assert_eq!(find("modo rapido", &[]).iter().map(|hit| hit.path.to_string()).collect::<Vec<_>>(), ["Conexiones · Control del equipo · Escritorio", "Conexiones · Control del equipo · Accesibilidad"]);
        assert!(find("   ", &[]).is_empty() && find("zapato", &[]).is_empty());
    }

    #[test]
    fn every_page_belongs_to_a_group_and_shortcuts_can_be_added() {
        assert!(GROUPS.iter().chain([&ABOUT]).all(|group| group.pages.iter().all(|page| page.group().label == group.label)));
        let hits = find("paleta de comandos", &[(Page::Shortcuts, "Paleta de comandos".into(), "commandPalette".into())]);
        assert_eq!((hits[0].page, hits[0].target.as_ref()), (Page::Shortcuts, "commandPalette"));
    }
}
