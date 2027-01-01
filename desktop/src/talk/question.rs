//! Lo que pregunta el asistente, en el sitio donde se escribe: una pregunta cada vez, con sus opciones numeradas, una
//! respuesta propia y, si las hay, vistas previas. Los números eligen, las flechas recorren y Entrar confirma.
use gpui_kit::component::input::{Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::content::{choice_answers, questions_of, questions_title, Question as Asked, QuestionKind};
use trex_engine::chat::{PermissionItem, QuestionChoice};

use super::items::tag;
use super::markdown::Prose;
use crate::look::{icon, Look, MONO};
use crate::ui::{button, off, press, u, Kind};

/// Lo que se contestó; `None` si se omitió.
pub struct Answered(pub Option<Vec<QuestionChoice>>);

/// Donde se escribe una respuesta propia.
enum Field { Line(Entity<InputState>), Lines(Entity<TextareaState>) }

impl Field {
    fn handle(&self, cx: &App) -> FocusHandle { match self { Self::Line(line) => line.focus_handle(cx), Self::Lines(lines) => lines.focus_handle(cx) } }
}

pub struct Question {
    pub item: PermissionItem,
    title: SharedString,
    asked: Vec<Asked>,
    choices: Vec<QuestionChoice>,
    step: usize,
    /// La opción resaltada con el teclado o el ratón: decide la vista previa. Detrás de la última va la respuesta propia.
    highlight: usize,
    options: Vec<FocusHandle>,
    fields: Vec<Option<Field>>,
    bars: Vec<Option<Entity<SliderState>>>,
    root: FocusHandle,
    prose: Prose,
    size: f32,
}

impl EventEmitter<Answered> for Question {}
impl Focusable for Question { fn focus_handle(&self, _: &App) -> FocusHandle { self.root.clone() } }

fn first_choice(question: &Asked) -> QuestionChoice {
    QuestionChoice { question: question.question.clone(), selected: Vec::new(), other: question.number.as_ref().and_then(|number| number.initial).map(|value| value.to_string()).unwrap_or_default() }
}

/// Lo elegido tras pulsar una opción: en una pregunta de respuesta única sustituye a lo demás.
fn picked(question: &Asked, choice: &QuestionChoice, label: &str) -> QuestionChoice {
    let mut next = choice.clone();
    if !question.multi_select { (next.selected, next.other) = (vec![label.into()], String::new()); }
    else if let Some(at) = next.selected.iter().position(|selected| selected == label) { next.selected.remove(at); }
    else { next.selected.push(label.into()); }
    next
}

/// Lo elegido tras escribir una respuesta propia: en una pregunta de respuesta única sustituye a la opción.
fn written(question: &Asked, choice: &QuestionChoice, text: &str) -> QuestionChoice {
    let selected = if question.multi_select || text.trim().is_empty() { choice.selected.clone() } else { Vec::new() };
    QuestionChoice { other: text.into(), selected, question: choice.question.clone() }
}

/// Una vista previa con bloques de Markdown se pinta como tal; si no, tal cual.
fn formatted(text: &str) -> bool {
    text.contains("```") || text.lines().any(|line| {
        let hashes = line.len() - line.trim_start_matches('#').len();
        ((1..=3).contains(&hashes) && line[hashes..].starts_with(' ')) || line.trim_start().starts_with("- ") || line.trim_start().starts_with("* ")
    })
}

impl Question {
    pub fn new(item: PermissionItem, agent: &'static str, size: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let asked = questions_of(&item.input);
        let title = Some(questions_title(&item.input)).filter(|title| !title.is_empty()).map_or_else(|| format!("{agent} te pregunta"), str::to_string);
        let mut fields = Vec::new();
        let mut bars = Vec::new();
        for (at, question) in asked.iter().enumerate() {
            let hint = if !question.placeholder.is_empty() { question.placeholder.clone() } else { match question.kind { QuestionKind::Number => "Escribe un número", QuestionKind::Text => "Escribe tu respuesta…", QuestionKind::Choice => "Otra respuesta…" }.into() };
            let start = first_choice(question).other;
            fields.push(if question.kind == QuestionKind::Text && !question.secret {
                let lines = cx.new(|cx| TextareaState::new(window, cx).placeholder(hint).auto_grow(1, 6).submit_on_enter(true));
                cx.subscribe_in(&lines, window, move |question, lines, event: &InputEvent, window, cx| { let text = lines.read(cx).value(); question.typed(at, event, &text, window, cx); }).detach();
                Some(Field::Lines(lines))
            } else if question.kind != QuestionKind::Choice || question.other {
                let line = cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(question.secret).default_value(start));
                cx.subscribe_in(&line, window, move |question, line, event: &InputEvent, window, cx| { let text = line.read(cx).value(); question.typed(at, event, &text, window, cx); }).detach();
                Some(Field::Line(line))
            } else { None });
            bars.push(question.number.as_ref().filter(|_| question.kind == QuestionKind::Number).and_then(|number| Some((number.min?, number.max?, number))).filter(|(min, max, _)| min < max).map(|(min, max, number)| {
                let bar = cx.new(|_| SliderState::new().min(min as f32).max(max as f32).step(number.step.unwrap_or(1.) as f32).default_value(number.initial.unwrap_or(min) as f32));
                cx.subscribe_in(&bar, window, move |question, _, event: &SliderEvent, window, cx| if let SliderEvent::Change(value) = event {
                    let text = value.start().to_string();
                    if let Some(Some(Field::Line(line))) = question.fields.get(at) { line.update(cx, |line, cx| line.set_value(text.clone(), window, cx)); }
                    question.say(at, &text, cx);
                }).detach();
                bar
            }));
        }
        let most = asked.iter().map(|question| question.options.len()).max().unwrap_or(0);
        Self { choices: asked.iter().map(first_choice).collect(), options: (0..most).map(|_| cx.focus_handle().tab_stop(true)).collect(), item, title: title.into(), asked, step: 0, highlight: 0, fields, bars, root: cx.focus_handle(), prose: Prose::new(""), size }
    }

    /// El foco va a lo que se responde: la opción elegida, la primera o el campo de texto.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(question), Some(choice)) = (self.asked.get(self.step), self.choices.get(self.step)) else { return };
        let start = question.options.iter().position(|option| choice.selected.contains(&option.label)).unwrap_or(0);
        let own = question.kind != QuestionKind::Choice || question.options.is_empty() || (!choice.other.is_empty() && !question.multi_select);
        let target = match self.fields[self.step].as_ref().filter(|_| own) { Some(field) => field.handle(cx), None => self.options.get(start).cloned().unwrap_or_else(|| self.root.clone()) };
        self.highlight = if own { question.options.len() } else { start };
        window.focus(&target, cx);
        cx.notify();
    }

    fn typing(&self, window: &Window, cx: &App) -> bool { self.fields.get(self.step).and_then(Option::as_ref).is_some_and(|field| field.handle(cx).contains_focused(window, cx)) }

    fn say(&mut self, at: usize, text: &str, cx: &mut Context<Self>) {
        if self.choices[at].other == text { return; }
        self.choices[at] = written(&self.asked[at], &self.choices[at], text);
        cx.notify();
    }

    fn typed(&mut self, at: usize, event: &InputEvent, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => self.say(at, text, cx),
            InputEvent::Focus => { self.highlight = self.asked[at].options.len(); cx.notify(); }
            InputEvent::PressEnter { shift: false, .. } if self.answered(self.step) || !self.last() => self.advance(window, cx),
            _ => {}
        }
    }

    fn last(&self) -> bool { self.step + 1 >= self.asked.len() }
    fn answered(&self, at: usize) -> bool { self.choices.get(at).is_some_and(|choice| !choice_answers(choice).is_empty()) }

    /// Pasa a la siguiente pregunta o, en la última, responde.
    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.last() { self.go(self.step + 1, window, cx); }
        else if (0..self.asked.len()).any(|at| self.answered(at)) { cx.emit(Answered(Some(self.choices.clone()))); }
    }

    fn go(&mut self, step: usize, window: &mut Window, cx: &mut Context<Self>) { self.step = step; self.focus(window, cx); }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let question = &self.asked[self.step];
        let Some(option) = question.options.get(at) else { return };
        let multi = question.multi_select;
        self.choices[self.step] = picked(question, &self.choices[self.step], &option.label);
        self.highlight = at;
        if !multi {
            if let Some(Some(Field::Line(line))) = self.fields.get(self.step) { line.update(cx, |line, cx| line.set_value("", window, cx)); }
            self.advance(window, cx);
        }
        cx.notify();
    }

    fn step_to(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let question = &self.asked[self.step];
        let count = question.options.len() + usize::from(question.other);
        if count == 0 { return; }
        self.point((self.highlight as isize + by).rem_euclid(count as isize) as usize, window, cx);
    }

    fn point(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let target = if at < self.asked[self.step].options.len() { Some(self.options[at].clone()) } else { self.fields[self.step].as_ref().map(|field| field.handle(cx)) };
        self.highlight = at;
        if let Some(target) = target { window.focus(&target, cx); }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = self.asked.get(self.step) else { return };
        let modifiers = event.keystroke.modifiers;
        if question.kind != QuestionKind::Choice || modifiers.control || modifiers.alt || modifiers.platform || self.typing(window, cx) { return; }
        let (options, other, multi) = (question.options.len(), question.other, question.multi_select);
        match event.keystroke.key.as_str() {
            "down" => self.step_to(1, window, cx),
            "up" => self.step_to(-1, window, cx),
            // Con varias respuestas, Entrar sigue y la barra espaciadora marca.
            "enter" if multi && self.options.iter().any(|option| option.is_focused(window)) => if self.answered(self.step) || !self.last() { self.advance(window, cx); },
            digit => match digit.parse::<usize>() {
                Ok(at) if (1..=options).contains(&at) => { self.point(at - 1, window, cx); self.pick(at - 1, window, cx); }
                Ok(at) if at == options + 1 && other => self.point(options, window, cx),
                _ => return,
            },
        }
        cx.stop_propagation();
    }

    fn arrow(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked.get(self.step).is_some_and(|question| question.kind == QuestionKind::Choice) { self.step_to(by, window, cx); cx.stop_propagation(); }
    }

    fn mark(&self, text: String, chosen: bool, multi: bool, look: Look) -> Div {
        div().flex_none().size(u(18.)).flex().items_center().justify_center().rounded(u(if multi { 5. } else { 9. })).border_1().font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(u(11.)).line_height(relative(1.))
            .border_color(if chosen { look.accent_strong } else { look.strong }).text_color(if chosen { look.accent_strong } else { look.muted }).child(text)
    }

    fn list(&self, question: &Asked, choice: &QuestionChoice, look: Look, cx: &mut Context<Self>) -> Div {
        let row = |lit: bool, chosen: bool| if chosen { look.accent_strong.opacity(0.11) } else if lit { look.hover } else { transparent_black() };
        let options = question.options.iter().enumerate().map(|(at, option)| {
            let chosen = choice.selected.contains(&option.label);
            press(("opcion", at), option.title.clone(), look).track_focus(&self.options[at]).role(if question.multi_select { Role::CheckBox } else { Role::RadioButton }).aria_toggled(if chosen { accesskit::Toggled::True } else { accesskit::Toggled::False })
                .w_full().items_start().gap(u(10.)).px(u(10.)).py(u(8.)).rounded(u(14.)).bg(row(self.highlight == at, chosen)).focus_visible(move |option| option.border_color(if chosen { look.accent_strong } else { look.strong }))
                .on_hover(cx.listener(move |question, over: &bool, _, cx| if *over && question.highlight != at { question.highlight = at; cx.notify(); }))
                .on_click(cx.listener(move |question, _, window, cx| question.pick(at, window, cx)))
                .child(self.mark(if chosen { "✓".into() } else { (at + 1).to_string() }, chosen, question.multi_select, look))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).pt(px(1.)).line_height(relative(1.4))
                    .child(div().flex().flex_wrap().items_center().gap(u(6.)).child(div().min_w_0().font_weight(FontWeight::SEMIBOLD).child(option.title.clone()))
                        .when(option.recommended, |title| title.child(div().px(u(6.)).py(px(1.)).rounded_full().bg(look.accent.opacity(0.26)).text_color(look.accent_strong).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).child("Recomendada"))))
                    .when(!option.description.is_empty(), |text| text.child(div().text_size(u(12.)).text_color(look.muted).child(option.description.clone()))))
        });
        let own = question.options.len();
        div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).children(options).when_some(self.fields[self.step].as_ref().filter(|_| question.other), |list, field| {
            let filled = !choice.other.trim().is_empty();
            let handle = field.handle(cx);
            list.child(div().id("otra-respuesta").w_full().flex().items_center().gap(u(10.)).px(u(10.)).py(u(8.)).rounded(u(14.)).border_1().border_color(transparent_black()).bg(row(self.highlight == own, filled)).cursor_text()
                .on_click(move |_, window, cx| window.focus(&handle, cx)).child(self.mark((own + 1).to_string(), filled, false, look)).child(self.field(field, format!("Otra respuesta para: {}", question.question))))
        })
    }

    fn field(&self, field: &Field, label: String) -> Div {
        div().flex_1().min_w_0().text_size(u(self.size)).child(match field {
            Field::Line(line) => Input::new(line).appearance(false).bordered(false).p_0().h(u(24.)).text_size(u(self.size)).aria_label(label).into_any_element(),
            Field::Lines(lines) => Textarea::new(lines).appearance(false).bordered(false).p_0().text_size(u(self.size)).line_height(relative(1.45)).aria_label(label).into_any_element(),
        })
    }

    fn boxed(&self, question: &Asked, look: Look) -> Option<Div> {
        let field = self.fields[self.step].as_ref()?;
        Some(div().flex().px(u(10.)).py(u(8.)).rounded(u(14.)).border_1().border_color(look.border).bg(look.text.opacity(0.03)).child(self.field(field, question.question.clone())))
    }
}

impl Render for Question {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let step = self.step;
        let (Some(question), Some(choice)) = (self.asked.get(step), self.choices.get(step)) else { return div().id("pregunta") };
        let (many, last) = (self.asked.len() > 1, self.last());
        let previews = question.options.iter().any(|option| !option.preview.is_empty());
        let answer = match question.kind {
            QuestionKind::Choice => Some(self.list(question, choice, look, cx)),
            QuestionKind::Text => self.boxed(question, look),
            QuestionKind::Number => Some(div().flex().flex_col().gap(u(8.)).children(self.bars[step].as_ref().map(|bar| Slider::new(bar).accessibility_label(question.question.clone())))
                .child(div().flex().items_center().gap(u(8.)).children(self.boxed(question, look).map(|field| field.w(u(160.)))).when_some(question.number.as_ref().filter(|number| !number.unit.is_empty()), |row, number| row.child(div().text_size(u(12.)).text_color(look.muted).child(number.unit.clone()))))),
        };
        let preview = previews.then(|| {
            let shown = question.options.get(self.highlight).or_else(|| question.options.iter().find(|option| choice.selected.contains(&option.label))).map(|option| option.preview.clone()).unwrap_or_default();
            div().id("vista-previa").flex_1().min_w_0().max_h(u(320.)).overflow_scroll().rounded(u(14.)).border_1().border_color(look.border).bg(look.code.opacity(0.7)).child(
                if shown.is_empty() { div().px(u(12.)).py(u(16.)).flex().justify_center().text_size(u(12.)).text_color(look.dim).child("Sin vista previa") }
                else if formatted(&shown) { div().px(u(12.)).py(u(10.)).child(self.prose.view(SharedString::from(format!("previa-{step}-{}", self.highlight)), shown, self.size - 1., look)) }
                else { div().px(u(12.)).py(u(10.)).font_family(MONO).text_size(u(12.)).line_height(relative(1.5)).whitespace_nowrap().child(shown) })
        });
        let options = question.options.len();
        let hint = if question.kind == QuestionKind::Choice {
            format!("{} para elegir{}{}", if options > 1 { format!("1–{options}") } else { "1".into() }, if question.other { " · escribe otra respuesta" } else { "" }, if question.multi_select { " · Enter para seguir" } else { "" })
        } else if last { "Enter para responder".into() } else { "Enter para seguir".into() };
        let stuck = last && !(0..self.asked.len()).any(|at| self.answered(at));
        let tall = (window.viewport_size().height * 0.46).min(window.rem_size() * 30.);
        div().id("pregunta").track_focus(&self.root).role(Role::Group).aria_label(self.title.clone()).capture_key_down(cx.listener(Self::key))
            .capture_action(cx.listener(|question, _: &MoveUp, window, cx| question.arrow(-1, window, cx))).capture_action(cx.listener(|question, _: &MoveDown, window, cx| question.arrow(1, window, cx)))
            .flex().flex_col().gap(u(10.)).pt(u(14.)).pb(u(2.)).pl(u(16.)).pr(u(14.)).text_color(look.text).text_size(u(13.))
            .child(div().flex().items_center().gap(u(8.)).child(div().flex_none().size(u(24.)).flex().items_center().justify_center().rounded(u(8.)).bg(look.inset).child(icon("question", 15.)))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(self.title.clone())).when(many, |head| head.child(div().text_size(u(11.)).text_color(look.dim).child(format!("{} de {}", step + 1, self.asked.len())))))
            .when(many, |panel| panel.child(div().flex().flex_wrap().gap(u(6.)).children(self.asked.iter().enumerate().map(|(at, question)| {
                let (name, done, here) = (if question.header.is_empty() { format!("Pregunta {}", at + 1) } else { question.header.clone() }, self.answered(at), at == step);
                press(("paso", at), name.clone(), look).role(Role::Tab).aria_selected(here).gap(u(4.)).max_w(u(180.)).h(u(24.)).px(u(8.)).rounded_full().border_color(if here { look.strong } else { look.border }).text_size(u(12.)).text_color(if here || done { look.text } else { look.muted }).when(here, |tab| tab.bg(look.selected))
                    .hover(move |tab| tab.bg(look.hover).text_color(look.text)).when(done, |tab| tab.child(icon("check", 11.).text_color(look.ok))).child(div().min_w_0().truncate().child(name)).on_click(cx.listener(move |question, _, window, cx| question.go(at, window, cx)))
            }))))
            .child(div().flex().flex_col().items_start().gap(u(4.)).when(!question.header.is_empty() && !many, |text| text.child(tag(question.header.clone(), look)))
                .child(div().w_full().font_weight(FontWeight::MEDIUM).child(self.prose.view(SharedString::from(format!("pregunta-{}-{step}", self.item.id)), question.question.clone(), self.size + 0.5, look).line_height(relative(1.5))))
                .when(!question.description.is_empty(), |text| text.child(div().text_size(u(12.)).text_color(look.muted).child(question.description.clone())))
                .when(question.multi_select, |text| text.child(div().text_size(u(12.)).text_color(look.muted).child("Puedes elegir varias."))))
            .child(div().id("respuestas").max_h(tall).overflow_y_scroll().child(div().flex().items_start().gap(u(10.)).children(answer.map(|answer| answer.flex_1().min_w_0())).children(preview)))
            .child(div().flex().flex_wrap().items_center().gap(u(8.)).child(div().flex_1().min_w_0().text_size(u(11.)).text_color(look.dim).child(hint))
                .child(button("omitir", if many { "Omitir preguntas" } else { "Omitir" }, Kind::Ghost, look).on_click(cx.listener(|_, _, _, cx| cx.emit(Answered(None)))))
                .when(step > 0, |foot| foot.child(button("atras", "Atrás", Kind::Plain, look).on_click(cx.listener(move |question, _, window, cx| question.go(step - 1, window, cx)))))
                .child(off(button("seguir", if last { "Responder" } else { "Siguiente" }, Kind::Primary, look).when(!last, |next| next.child(icon("arrow-right", 13.))), stuck).when(!stuck, |next| next.on_click(cx.listener(|question, _, window, cx| question.advance(window, cx))))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use serde_json::json;

    use super::*;

    fn asked(multi: bool) -> Asked {
        let input = serde_json::from_value(json!({ "questions": [{ "question": "¿Color?", "header": "Color", "multiSelect": multi, "options": [{ "label": "Rojo" }, { "label": "Azul" }] }] })).unwrap();
        questions_of(&input).remove(0)
    }

    #[test]
    fn an_own_answer_replaces_the_option_unless_several_fit() {
        let question = asked(false);
        let one = picked(&question, &first_choice(&question), "Rojo");
        assert_eq!(picked(&question, &one, "Azul").selected, ["Azul"]);
        let own = written(&question, &one, "Verde");
        assert_eq!((own.selected.len(), own.other.as_str()), (0, "Verde"));
        assert_eq!(written(&question, &one, "  ").selected, ["Rojo"], "un espacio no es una respuesta");
        assert_eq!(picked(&question, &own, "Rojo").other, "");

        let question = asked(true);
        let both = picked(&question, &picked(&question, &first_choice(&question), "Rojo"), "Azul");
        assert_eq!((both.selected.len(), written(&question, &both, "Verde").selected.len()), (2, 2));
        assert_eq!(picked(&question, &both, "Rojo").selected, ["Azul"], "pulsar otra vez la quita");
    }

    #[test]
    fn a_preview_is_markdown_only_when_it_looks_like_it() {
        for text in ["# Título", "- uno\n- dos", "antes\n```rust\nfn a() {}\n```"] { assert!(formatted(text), "{text}"); }
        for text in ["fn main() {}", "#include <a>", "a - b", "┌──┐\n│  │"] { assert!(!formatted(text), "{text}"); }
    }
}
