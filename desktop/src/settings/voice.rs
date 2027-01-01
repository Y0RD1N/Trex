//! Voz: la conversación, el micrófono con el dictado y la esfera. Se aplica al momento, no con «Guardar cambios», y nace apagada. De
//! `VoiceSettings.tsx` y `Voice.css`. El estado lo lleva `crate::voice`; aquí solo está lo que se ve.
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tokio::sync::oneshot;
use trex_engine::chat::format::{format_clock, format_number};
use trex_engine::voice::memory::{Options, IDLE_CHOICES};
use trex_voice::{CloudVoice, Microphone, VoiceSettings, VoiceStatus};

use super::draft::Draft;
use super::pages::Page;
use super::pairing::{head, remark, turn};
use super::parts::{self, action, badge, spot};
use crate::look::{Look, MONO};
use crate::theme::Rgb;
use crate::ui::{self, off, press, u, Choice, Kind, Pressable};
use crate::voice::words::{self, Level, Missing, Utterance};
use crate::voice::{self as sound, Usage};

/// Lo que dura la prueba de la esfera (escucha, piensa, habla y se despide), con margen.
const TRIAL: Duration = Duration::from_secs(10);

type Told<T> = oneshot::Receiver<Result<T, String>>;

/// La clave de un servicio. Se guarda cifrada y no se vuelve a enseñar: después solo se sabe que está.
struct Key { provider: &'static str, label: &'static str, field: Entity<InputState> }

impl Key {
    fn new(provider: &'static str, label: &'static str, window: &mut Window, cx: &mut Context<Voice>) -> Self { Self { provider, label, field: Self::blank(provider, label, window, cx) } }

    /// Un campo recién hecho: el anterior se va con la clave y con lo que se podía deshacer.
    fn blank(provider: &'static str, label: &'static str, window: &mut Window, cx: &mut Context<Voice>) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(label));
        cx.subscribe_in(&field, window, move |page, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => page.save_key(provider, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        field
    }
}

pub struct Voice {
    draft: Entity<Draft>,
    page: Page,
    voice: Option<Entity<sound::Voice>>,
    meter: Option<Entity<Meter>>,
    trouble: Option<SharedString>,
    busy: bool,
    microphones: Vec<Microphone>,
    /// Nada mientras no se han pedido.
    voices: Option<Vec<CloudVoice>>,
    gemini: Key,
    cloud: Key,
    trial: Option<Task<()>>,
}

impl Voice {
    pub fn new(draft: Entity<Draft>, page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let voice = sound::whole(cx);
        if let Some(voice) = &voice { cx.observe(voice, |_, _, cx| cx.notify()).detach(); }
        let meter = voice.as_ref().map(|voice| { let level = voice.read(cx).level.clone(); cx.new(|cx| Meter::new(level, cx)) });
        let (gemini, cloud) = (Key::new("gemini", "Clave de API de Gemini", window, cx), Key::new("elevenlabs", "Clave de API de ElevenLabs", window, cx));
        let mut page = Self { draft, page, voice, meter, trouble: None, busy: false, microphones: Vec::new(), voices: None, gemini, cloud, trial: None };
        if page.page == Page::Audio { page.find(cx); }
        page
    }

    /// Espera lo que se pidió. Si falla, se dice abajo.
    fn wait<T: 'static>(&mut self, told: Told<T>, then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.spawn(async move |page, cx| {
            let told = told.await.unwrap_or_else(|_| Err("La voz dejó de responder.".into()));
            let _ = page.update(cx, |page, cx| {
                page.busy = false;
                match told { Ok(value) => then(page, value, cx), Err(why) => page.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Cambia un ajuste. Mientras se aplica uno no se admite otro.
    fn apply(&mut self, change: impl FnOnce(&mut VoiceSettings), cx: &mut Context<Self>) {
        let Some(voice) = self.voice.clone().filter(|_| !self.busy) else { return };
        self.busy = true;
        let told = voice.update(cx, |voice, cx| voice.configure(change, cx));
        self.wait(told, |_, (), _| {}, cx);
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let Some(voice) = self.voice.clone() else { return };
        let told = voice.update(cx, |voice, cx| voice.microphones(cx));
        self.wait(told, |page, all, _| page.microphones = all, cx);
    }

    fn find_voices(&mut self, cx: &mut Context<Self>) {
        let Some(voice) = self.voice.clone() else { return };
        let told = voice.update(cx, |voice, cx| voice.cloud_voices(cx));
        self.wait(told, |page, all, _| page.voices = Some(all), cx);
    }

    fn download(&mut self, dictation: bool, cx: &mut Context<Self>) {
        let Some(voice) = self.voice.clone() else { return };
        let told = voice.update(cx, |voice, cx| voice.download(dictation, cx));
        self.wait(told, |_, (), _| {}, cx);
    }

    fn key(&mut self, provider: &str) -> &mut Key { if provider == "gemini" { &mut self.gemini } else { &mut self.cloud } }

    fn save_key(&mut self, provider: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.key(provider).field.read(cx).value();
        if typed.trim().is_empty() { return; }
        self.put_key(provider, Some(typed.to_string()), window, cx);
    }

    fn put_key(&mut self, provider: &'static str, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(voice) = self.voice.clone().filter(|_| !self.busy) else { return };
        self.busy = true;
        let told = voice.update(cx, |voice, cx| voice.key(provider, key, cx));
        let handle = window.window_handle();
        self.wait(told, move |page, (), cx| {
            let page_entity = cx.entity();
            if provider == "elevenlabs" { page.voices = None; }
            // El campo nuevo necesita la ventana.
            cx.defer(move |cx| { let _ = handle.update(cx, |_, window, cx| page_entity.update(cx, |page, cx| { let label = page.key(provider).label; page.key(provider).field = Key::blank(provider, label, window, cx); cx.notify(); })); });
        }, cx);
    }

    fn try_orb(&mut self, cx: &mut Context<Self>) {
        let Some(voice) = &self.voice else { return };
        self.trouble = voice.read(cx).try_orb().err().map(Into::into);
        // Mientras dura la prueba, el botón no la vuelve a lanzar.
        self.trial = self.trouble.is_none().then(|| cx.spawn(async move |page, cx| { cx.background_executor().timer(TRIAL).await; let _ = page.update(cx, |page, cx| { page.trial = None; cx.notify(); }); }));
        cx.notify();
    }

    fn options(&mut self, change: impl FnOnce(&mut Options), cx: &mut Context<Self>) { if let Some(voice) = &self.voice { voice.update(cx, |voice, cx| voice.set_options(change, cx)); } }

    // --- Las piezas ---------------------------------------------------------------------------------

    /// Un interruptor de la voz, con su explicación corta debajo si la lleva.
    #[allow(clippy::too_many_arguments)]
    fn flag(&self, id: &'static str, label: &'static str, name: impl IntoElement, on: bool, change: fn(&mut VoiceSettings, bool), look: Look, cx: &mut Context<Self>) -> Pressable {
        turn(id, label, name, on, self.busy, look).when(!self.busy, |all| all.on_click(cx.listener(move |page, _, _, cx| page.apply(|settings| change(settings, !on), cx))))
    }

    /// Lo mismo para lo que se recuerda de las llamadas, que no toca el motor.
    #[allow(clippy::too_many_arguments)]
    fn option(&self, id: &'static str, name: &'static str, about: &'static str, on: bool, change: fn(&mut Options, bool), look: Look, cx: &mut Context<Self>) -> Pressable {
        turn(id, name, told(name, about, look), on, false, look).on_click(cx.listener(move |page, _, _, cx| page.options(|options| change(options, !on), cx)))
    }

    /// Dos opciones, una debajo de la otra, con lo que cuesta cada una.
    fn pair(&self, label: &'static str, all: [(&'static str, &'static str, &'static str); 2], value: &str, put: fn(&mut VoiceSettings, String), look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        div().id(label).role(Role::RadioGroup).aria_label(label).min_w_0().flex().flex_col().gap(u(6.)).children(all.map(|(to, name, about)| {
            let on = to == value;
            let edge = if on { Rgb::from(look.border).mix(Rgb::from(look.accent), 0.55).into() } else { look.border };
            off(press(SharedString::from(format!("{label}-{to}")), name, look), self.busy).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })
                .w_full().items_start().gap(u(10.)).px(u(12.)).py(u(8.)).rounded(u(16.)).border_1().border_color(edge).when(on, |all| all.bg(look.accent.opacity(0.06))).when(!on, |all| all.hover(move |all| all.bg(look.hover)))
                .child(div().flex_none().mt(u(3.)).size(u(13.)).rounded_full().border_1().border_color(if on { look.accent } else { look.dim }).flex().items_center().justify_center().when(on, |ring| ring.child(div().size(u(7.)).rounded_full().bg(look.accent))))
                .child(told(name, about, look).gap(u(2.)))
                .when(!self.busy && !on, |all| all.on_click(cx.listener(move |page, _, _, cx| page.apply(|settings| put(settings, to.into()), cx))))
        }))
    }

    /// Un selector a todo lo ancho, con su nombre encima.
    #[allow(clippy::too_many_arguments)]
    fn list(&self, id: &'static str, label: &'static str, title: Option<&'static str>, choices: Vec<Choice>, value: &str, put: fn(&mut VoiceSettings, String), look: Look, cx: &mut Context<Self>) -> Div {
        let page = cx.entity();
        small(title, ui::select(id, label, choices, value, 0., look, move |value, _, cx| page.update(cx, |page, cx| page.apply(|settings| put(settings, value.to_string()), cx))), look)
    }

    fn key_line(&self, key: &Key, saved: bool, look: Look, window: &Window, cx: &mut Context<Self>) -> Div {
        let (provider, label) = (key.provider, key.label);
        let line = div().min_w_0().flex().flex_wrap().items_center().gap(u(8.));
        if saved {
            return line.child(badge(SharedString::from(format!("{provider}-clave")), "Clave guardada", true, look))
                .child(off(action(SharedString::from(format!("{provider}-quitar")), None, "Quitar clave", Kind::Ghost, look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(move |page, _, window, cx| page.put_key(provider, None, window, cx)))));
        }
        let idle = self.busy || key.field.read(cx).value().trim().is_empty();
        line.child(parts::input(&key.field, label, true, false, look, window, cx).flex_1().min_w(u(200.)))
            .child(off(action(SharedString::from(format!("{provider}-guardar")), None, "Guardar", Kind::Primary, look), idle).when(!idle, |button| button.on_click(cx.listener(move |page, _, window, cx| page.save_key(provider, window, cx)))))
    }

    // --- Conversación -------------------------------------------------------------------------------

    fn wake(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "Háblale a trex en voz alta empezando con «oye trex» o «hola trex». El audio se transcribe en este equipo; lo que no llama a trex se descarta al momento.";
        let state = badge("voz-estado", words::state(status), words::listening(status), look).into_any_element();
        parts::block(look).child(head(Some("mic"), "Modo de llamada", Some(ABOUT), Some(state), look, window, cx)).map(|all| if status.supported {
            all.child(self.flag("voz-activa", "Escuchar el micrófono", "Escuchar «oye trex»", status.enabled, |settings, on| settings.enabled = on, look, cx))
        } else { all.child(remark("Por ahora, solo en Windows.", look)) })
            .children(status.error.clone().filter(|_| status.enabled).map(|why| parts::trouble("voz-fallo", why, look)))
    }

    fn call(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ways = [("local", "Local", "gratis · tarda unos segundos"), ("live", "Tiempo real", "Gemini Live 1 · razonamiento alto")];
        let all = parts::block(look).child(head(None, "Conversación", None, None, look, window, cx)).child(self.pair("Modo de conversación", ways, &status.mode, |settings, mode| settings.mode = mode, look, cx));
        if status.mode != "live" { return all; }
        let voices = status.live_voices.iter().map(|voice| Choice::new(*voice, *voice)).collect();
        let all = all.child(self.key_line(&self.gemini, status.has_gemini_key, look, window, cx))
            .child(self.list("voz-gemini", "Voz de Gemini", Some("Voz de Gemini"), voices, &status.live_voice, |settings, voice| settings.live_voice = voice, look, cx))
            .child(self.flag("voz-interrumpir", "Puedo interrumpirle", told("Puedo interrumpirle", "con auriculares", look), status.barge_in, |settings, on| settings.barge_in = on, look, cx))
            .children(words::call_lacks(status).map(|what| remark(what, look)));
        self.live(all, look, cx).child(remark("El temporizador, la coordinación y el contexto se aplican en la próxima llamada. Google recibe el audio y los datos que consultes.", look))
    }

    /// Lo de las llamadas que guarda la ventana: cuándo se cuelgan solas, qué se recuerda y lo que gastó la última.
    fn live(&self, all: Div, look: Look, cx: &mut Context<Self>) -> Div {
        let Some(voice) = self.voice.as_ref().map(|voice| voice.read(cx)) else { return all };
        let (options, memories, last, usage) = (voice.options(), voice.memories(), voice.last_call().to_string(), voice.usage().map(spent));
        let waits = IDLE_CHOICES.iter().map(|minutes| Choice::new(minutes.to_string(), if *minutes == 0 { "Nunca".into() } else { format!("Tras {minutes} min") })).collect();
        let page = cx.entity();
        let hang = ui::select("voz-silencio", "Colgar por silencio", waits, &options.idle_minutes.to_string(), 0., look, move |value, _, cx| page.update(cx, |page, cx| page.options(|options| options.idle_minutes = value.parse().unwrap_or(0), cx)));
        all.child(small(Some("Colgar por silencio"), hang, look))
            .child(remark(if options.idle_minutes > 0 { "Verás un aviso 15 s antes. Hablar cancela el aviso. El tiempo se pausa al compartir pantalla." } else { "Cuelga con el micrófono o despídete. Una llamada abierta puede consumir cuota incluso en silencio." }, look))
            .when(!last.is_empty(), |all| all.child(remark(format!("Última llamada · {last}"), look)))
            .child(self.option("voz-coordinar", "Coordinar agentes por voz", "Encarga tareas a varios chats o equipos y recibe avisos de progreso. Siguen trabajando al colgar.", options.coordinate, |options, on| options.coordinate = on, look, cx))
            .when(options.coordinate, |all| all.child(below(self.option("voz-recordar", "Recordar entre llamadas", "Guarda hasta 40 fragmentos locales durante 14 días. Gemini puede consultar recuerdos y buscar fragmentos de chats anteriores. Apagarlo borra los recuerdos.", options.remember, |options, on| options.remember = on, look, cx), look))
                .when(options.remember && memories > 0, |all| all.child(div().flex().child(action("voz-olvidar", None, format!("Borrar recuerdos ({memories})"), Kind::Plain, look).on_click(cx.listener(|page, _, _, cx| if let Some(voice) = &page.voice { voice.update(cx, |voice, cx| voice.forget(cx)); }))))))
            .child(below(self.option("voz-reducir", "Reducir el contexto de llamadas largas", "Recorta el historial antiguo al llegar a 32.000 tokens y evita repetir capturas idénticas. Puede olvidar detalles anteriores.", options.compact, |options, on| options.compact = on, look, cx), look))
            .child(remark("La caché es automática. Google descuenta el 95 % de la tarifa de entrada solo en los tokens reutilizados.", look))
            .children(usage.map(|said| remark(said, look)))
    }

    fn reply(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ways = [("local", "Local", "gratis · sin conexión"), ("elevenlabs", "ElevenLabs", "de pago · solo se envía el texto")];
        let all = parts::block(look).child(head(None, "Voz de las respuestas", None, None, look, window, cx)).child(self.pair("Voz de las respuestas", ways, &status.speech, |settings, speech| settings.speech = speech, look, cx));
        if status.speech != "elevenlabs" { return all; }
        let known = self.voices.as_deref();
        let said = match known { None => String::new(), Some([]) => "Tu cuenta no tiene voces.".into(), Some(all) => format!("{} voces", all.len()) };
        let choices = words::cloud_voices(known.unwrap_or_default(), &status.cloud_voice);
        all.child(self.key_line(&self.cloud, status.has_cloud_key, look, window, cx))
            .when(status.has_cloud_key, |all| all
                .child(div().min_w_0().flex().flex_wrap().items_center().gap(u(12.)).child(div().flex_1().min_w_0().text_size(u(12.)).text_color(look.muted).child(said))
                    .child(action("voces-buscar", None, if known.is_none() { "Cargar voces" } else { "Recargar" }, Kind::Plain, look).on_click(cx.listener(|page, _, _, cx| page.find_voices(cx)))))
                .when(!choices.is_empty(), |all| all.child(self.list("voz-elevenlabs", "Voz de ElevenLabs", None, choices, &status.cloud_voice, |settings, voice| settings.cloud_voice = voice, look, cx))))
            .children(words::speech_lacks(status).map(|what| remark(what, look)))
    }

    fn activity(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let listening = words::listening(status);
        let heard = self.voice.as_ref().map(|voice| voice.read(cx).heard.clone()).unwrap_or_default();
        let empty = heard.is_empty();
        parts::block(look).child(under(head(None, "Actividad de voz", None, None, look, window, cx), listening.then(|| words::phase(status.phase).into()), look))
            .when(!empty, |all| all.child(phrases(heard, look))).when(empty && listening, |all| all.child(parts::note("Prueba: «oye trex, ¿me oyes?»", look).text_size(u(11.))))
    }

    // --- Micrófono y dictado ------------------------------------------------------------------------

    fn models(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let size = words::megabytes(status.total_bytes);
        let (lacks, ready) = match words::missing(status) { Missing::Nothing => (None, true), Missing::Speech => (Some(format!("Falta la voz de trex · {size}")), false), Missing::All => (Some(format!("Se descargan una vez · {size}")), false) };
        let end = if ready { Some(badge("modelos-estado", "Listos", true, look).into_any_element()) } else {
            (!status.downloading).then(|| action("modelos-descargar", None, "Descargar", Kind::Primary, look).aria_label("Descargar los modelos de voz").on_click(cx.listener(|page, _, _, cx| page.download(false, cx))).into_any_element())
        };
        let part = words::downloaded(status);
        parts::block(look).child(under(head(None, "Modelos de voz", None, end, look, window, cx), lacks.map(Into::into), look)).when(status.downloading, |all| all.child(
            div().id("modelos-avance").role(Role::ProgressIndicator).aria_label("Descarga de los modelos de voz").aria_numeric_value(f64::from((part * 100.).round())).aria_min_numeric_value(0.).aria_max_numeric_value(100.)
                .flex().flex_col().gap(u(6.)).font_family(MONO).text_size(u(11.)).text_color(look.muted)
                .child(div().h(u(6.)).w_full().rounded(u(4.)).bg(look.border).child(div().h_full().w(relative(part)).rounded(u(4.)).bg(look.accent))).child(format!("{} de {size}", words::megabytes(status.downloaded_bytes)))))
    }

    fn microphone(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "Algunos portátiles silencian el micrófono entre frases y cortan el principio de lo que dices. Déjalo activado salvo que trex oiga demasiado ruido.";
        let find = action("microfono-buscar", None, "Buscar", Kind::Plain, look).aria_label("Buscar micrófonos").on_click(cx.listener(|page, _, _, cx| page.find(cx)));
        let (mark, more) = parts::explain(&"Sin filtros del sistema".into(), Some(ABOUT), look, window, cx);
        let name = div().flex().items_center().gap(u(8.)).child("Sin filtros del sistema").children(mark);
        parts::block(look).child(head(None, "Micrófono", None, Some(find.into_any_element()), look, window, cx))
            .child(self.list("microfono", "Micrófono", None, words::microphones(&self.microphones, &status.device), &status.device, |settings, device| settings.device = device, look, cx))
            .children(self.meter.clone().filter(|_| words::listening(status)))
            .child(div().min_w_0().flex().flex_col().child(self.flag("microfono-filtros", "Captar el sonido sin filtros del sistema", name, status.raw_capture, |settings, on| settings.raw_capture = on, look, cx)).children(more))
    }

    fn dictation(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "El micrófono del chat muestra las palabras mientras hablas. Puedes corregirlas en el mismo campo y seguir dictando. Se transcribe en este equipo, con el modo llamada activado o apagado. El modelo mejorado ayuda con nombres y términos técnicos.";
        let end = if status.dictation_installed { Some(badge("dictado-estado", "Listo", true, look).into_any_element()) } else {
            let idle = !status.models_installed;
            (!status.downloading).then(|| off(action("dictado-descargar", None, "Descargar", Kind::Primary, look).aria_label("Descargar el modelo del dictado"), idle).when(!idle, |button| button.on_click(cx.listener(|page, _, _, cx| page.download(true, cx)))).into_any_element())
        };
        let lacks = (!status.dictation_installed).then(|| format!("Modelo mejorado · {}", words::megabytes(status.dictation_bytes)).into());
        parts::block(look).child(under(head(None, "Dictado", Some(ABOUT), end, look, window, cx), lacks, look)).when(!status.models_installed, |all| all.child(remark("Antes hacen falta los modelos de voz.", look)))
    }

    // --- Esfera -------------------------------------------------------------------------------------

    fn orb(&self, status: &VoiceStatus, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const ABOUT: &str = "Al decir «oye trex» aparece una esfera que te escucha, piensa y te habla, y se va cuando acaba la conversación. Flota encima de todo, pero deja pasar los clics y no te quita el teclado. Desactivada no gasta nada.";
        let idle = !status.orb || self.trial.is_some();
        let test = off(action("esfera-probar", None, "Probar", Kind::Plain, look).aria_label("Probar la esfera"), idle).when(!idle, |button| button.on_click(cx.listener(|page, _, _, cx| page.try_orb(cx))));
        const SHOW: &str = "Mostrar la esfera al llamar a trex";
        const SOUNDS: &str = "Sonidos de activación y cierre";
        parts::block(look).child(head(None, "Esfera", Some(ABOUT), Some(test.into_any_element()), look, window, cx)).child(self.flag("esfera", SHOW, SHOW, status.orb, |settings, on| settings.orb = on, look, cx))
            .when(status.orb, |all| all.child(below(self.flag("esfera-sonidos", SOUNDS, SOUNDS, status.orb_sounds, |settings, on| settings.orb_sounds = on, look, cx), look))
                .child(self.list("esfera-posicion", "Posición de la esfera", Some("Posición"), words::choices(&words::POSITIONS), &status.orb_position, |settings, place| settings.orb_position = place, look, cx))
                .child(self.list("esfera-tamano", "Tamaño de la esfera", Some("Tamaño"), words::choices(&words::SIZES), &status.orb_size, |settings, size| settings.orb_size = size, look, cx)))
    }
}

impl Render for Voice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let all = div().min_w_0().flex().flex_col().gap(u(16.));
        let Some(status) = self.voice.as_ref().and_then(|voice| voice.read(cx).status().cloned()) else { return all.child(parts::block(look).child(parts::note(self.trouble.clone().unwrap_or("Comprobando la voz…".into()), look))) };
        let draft = self.draft.clone();
        let mut cards: Vec<(&'static str, Div)> = Vec::new();
        // Donde no hay voz se dice una vez y no se enseña nada más.
        match self.page {
            _ if !status.supported => cards.push(("wake", self.wake(&status, look, window, cx))),
            Page::Audio => cards.extend([("models", self.models(&status, look, window, cx)), ("mic", self.microphone(&status, look, window, cx)), ("dictation", self.dictation(&status, look, window, cx))]),
            Page::Orb => cards.push(("orb", self.orb(&status, look, window, cx))),
            _ => {
                cards.extend([("wake", self.wake(&status, look, window, cx)), ("call", self.call(&status, look, window, cx))]);
                if status.mode != "live" { cards.push(("reply", self.reply(&status, look, window, cx))); }
                if status.enabled { cards.push(("activity", self.activity(&status, look, window, cx))); }
            }
        }
        all.children(cards.into_iter().map(|(target, card)| spot(target, &draft, look, card, cx))).children(self.trouble.clone().map(|why| parts::trouble("voz-orden-fallo", why, look)))
    }
}

/// Un nombre con su explicación debajo.
fn told(name: &'static str, about: &'static str, look: Look) -> Div {
    div().flex_1().min_w_0().flex().flex_col().gap(u(6.)).text_size(u(13.)).line_height(relative(1.5)).font_weight(FontWeight::MEDIUM).text_color(look.text).child(name)
        .child(div().text_size(u(12.)).line_height(relative(1.6)).font_weight(FontWeight::NORMAL).text_color(look.muted).child(about))
}

/// Un campo con su nombre en pequeño.
fn small(title: Option<&'static str>, control: impl IntoElement, look: Look) -> Div { div().min_w_0().flex().flex_col().gap(u(8.)).text_size(u(12.)).text_color(look.muted).children(title).child(div().min_w_0().text_color(look.text).child(control)) }

/// Un interruptor que sigue a otro, separado por una línea.
fn below(content: impl IntoElement, look: Look) -> Div { div().min_w_0().pt(u(10.)).border_t_1().border_color(look.subtle).child(content) }

/// Una cabecera con una línea debajo del nombre.
fn under(head: Div, text: Option<SharedString>, look: Look) -> Div { div().min_w_0().flex().flex_col().gap(u(4.)).child(head).children(text.map(|text| div().text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).child(text))) }

/// Lo que se oyó: la orden y, debajo, la frase entera.
fn phrases(heard: Vec<Utterance>, look: Look) -> Div {
    let last = heard.len().saturating_sub(1);
    div().min_w_0().flex().flex_col().children(heard.into_iter().enumerate().map(|(at, one)| {
        div().min_w_0().flex().gap(u(12.)).py(u(8.)).when(at < last, |row| row.border_b_1().border_color(look.subtle))
            .child(div().flex_none().pt(u(2.)).font_family(MONO).text_size(u(11.)).text_color(look.dim).child(format_clock(one.at)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).child(div().text_size(u(13.)).text_color(look.text).child(one.label().to_string())).child(div().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(one.text)))
    }))
}

/// Lo que gastó la última respuesta de Gemini, según él.
fn spent(usage: &Usage) -> String {
    let count = |number: u64| format_number(number as f64);
    let cached = match usage.cached {
        None => "caché sin informar".into(),
        Some(cached) if usage.prompt > 0 => format!("{} en caché ({} %)", count(cached), (100. * cached as f64 / usage.prompt as f64).round()),
        Some(cached) => format!("{} en caché", count(cached)),
    };
    let saved = usage.saved_usd.filter(|saved| *saved > 0.).map(|saved| format!(" · Ahorro estimado en esta muestra de {} USD", short(saved))).unwrap_or_default();
    format!("Último informe de Gemini · {} tokens de entrada · {cached} · {} de salida · {} de razonamiento{saved}", count(usage.prompt), usage.output, usage.thoughts)
}

/// Con tres cifras que digan algo, por pequeño que sea.
fn short(number: f64) -> String {
    let places = (2 - number.abs().log10().floor() as i32).clamp(0, 12) as usize;
    let text = format!("{number:.places$}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').replace('.', ",") } else { text }
}

/// El medidor del micrófono. Va aparte para que la página no se pinte cuatro veces por segundo.
struct Meter { level: Option<Level>, from: f32, since: Instant }

impl Meter {
    /// Lo que tarda en llegar a la altura nueva.
    const MOVES: f32 = 0.2;

    fn new(level: Entity<Option<Level>>, cx: &mut Context<Self>) -> Self {
        cx.observe(&level, |meter, level, cx| { (meter.from, meter.since) = (meter.shown(), Instant::now()); meter.level = *level.read(cx); cx.notify(); }).detach();
        Self { level: *level.read(cx), from: 0., since: Instant::now() }
    }

    fn height(&self) -> f32 { words::height(self.level.map_or(0., |level| level.peak)) }
    fn shown(&self) -> f32 { let part = (self.since.elapsed().as_secs_f32() / Self::MOVES).min(1.); self.from + (self.height() - self.from) * part }
}

impl Render for Meter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (voice, to) = (self.level.is_some_and(|level| level.voice), self.height());
        let shown = if cx.reduce_motion() { to } else { self.shown() };
        if (shown - to).abs() > 0.002 { window.request_animation_frame(); }
        let said = match self.level { None => "Esperando al micrófono…", Some(level) if level.deaf => "trex está hablando", Some(level) if level.voice => "Te oye", _ => "Sin voz" };
        let (full, rest, step) = (if voice { look.accent_strong } else { look.dim }, look.border, u(3.).to_pixels(window.rem_size()));
        div().id("microfono-nivel").role(Role::Meter).aria_label("Nivel del micrófono").aria_numeric_value(f64::from((to * 100.).round())).aria_min_numeric_value(0.).aria_max_numeric_value(100.)
            .min_w_0().flex().items_center().gap(u(12.)).font_family(MONO).text_size(u(11.)).text_color(if voice { look.accent_strong } else { look.muted })
            .child(canvas(|_, _, _| {}, move |place, (), window, _| {
                // Rayas de tres en tres: las llenas, hasta donde llega la voz.
                let end = place.left() + place.size.width * shown;
                let mut left = place.left();
                while left < place.right() {
                    let right = (left + step).min(place.right());
                    let mut bar = |from: Pixels, to: Pixels, color: Hsla| if to > from { window.paint_quad(fill(Bounds::from_corners(point(from, place.top()), point(to, place.bottom())), color)); };
                    bar(left, right.min(end), full);
                    bar(left.max(end), right, rest);
                    left += step * 2.;
                }
            }).flex_1().h(u(18.))).child(div().flex_none().child(said))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_report_says_what_was_spent_and_what_was_saved() {
        let usage = Usage { prompt: 12_480, cached: Some(9_000), output: 120, thoughts: 40, saved_usd: Some(0.004_567) };
        assert_eq!(spent(&usage), "Último informe de Gemini · 12.480 tokens de entrada · 9000 en caché (72 %) · 120 de salida · 40 de razonamiento · Ahorro estimado en esta muestra de 0,00457 USD");
        assert_eq!(spent(&Usage { cached: None, saved_usd: None, ..usage.clone() }), "Último informe de Gemini · 12.480 tokens de entrada · caché sin informar · 120 de salida · 40 de razonamiento");
        assert_eq!(spent(&Usage { prompt: 0, cached: Some(0), saved_usd: Some(0.), ..usage }), "Último informe de Gemini · 0 tokens de entrada · 0 en caché · 120 de salida · 40 de razonamiento");
        assert_eq!([1.5, 0.1, 12.345, 1234.].map(short), ["1,5", "0,1", "12,3", "1234"]);
    }
}
