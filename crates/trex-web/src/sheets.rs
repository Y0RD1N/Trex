//! Lo que espera una respuesta, en una hoja que sube desde abajo: un permiso, una pregunta o un plan.
use std::future::Future;

use trex_engine::chat::remote::{RemotePending, RemoteQuestion};
use trex_engine::chat::QuestionChoice;
use web_sys::{HtmlElement, HtmlTextAreaElement};
use yew::platform::spawn_local;
use yew::prelude::*;

use crate::art;
use crate::chat::{changes, Desk};
use crate::client::Action;
use crate::markdown::Markdown;

/// Qué respuesta se está mandando: mientras tanto no se puede dar otra.
#[derive(Clone)]
struct Busy(UseStateHandle<Option<&'static str>>);

impl Busy {
    fn any(&self) -> bool { self.0.is_some() }

    fn run(&self, key: &'static str, work: impl Future<Output = bool> + 'static) {
        if self.any() { return; }
        self.0.set(Some(key));
        let busy = self.0.clone();
        spawn_local(async move { work.await; busy.set(None); });
    }

    /// El texto de un botón, o el zarpazo si es el que se pulsó.
    fn label(&self, key: &str, text: &str) -> Html { if *self.0 == Some(key) { art::loader(14) } else { text.to_string().into() } }
}

#[hook]
fn use_busy() -> Busy { Busy(use_state(|| None)) }

#[derive(Properties, PartialEq)]
pub struct Props { pub agent: AttrValue, pub pending: RemotePending, pub desk: Desk, pub close: Callback<MouseEvent> }

#[component]
pub fn Sheet(Props { agent, pending, desk, close }: &Props) -> Html {
    let (label, inside) = match pending {
        RemotePending::Question { item, title, questions } => (format!("{agent} pregunta"), html! { <Questions agent={agent.clone()} item={item.clone()} title={title.clone()} questions={questions.clone()} desk={desk.clone()} /> }),
        RemotePending::Plan { .. } => (format!("{agent} terminó el plan"), html! { <Plan agent={agent.clone()} pending={pending.clone()} desk={desk.clone()} /> }),
        RemotePending::Permission { .. } => (format!("{agent} pide permiso"), html! { <Permission agent={agent.clone()} pending={pending.clone()} desk={desk.clone()} /> }),
    };
    html! {
        <div class="r-sheet-wrap">
            <button type="button" class="r-scrim" aria-label="Ocultar" onclick={close.clone()} />
            <div class="r-sheet" role="dialog" aria-modal="true" aria-label={label}>
                <button type="button" class="r-grab" aria-label="Ocultar" onclick={close.clone()} />
                { inside }
            </div>
        </div>
    }
}

/// Un botón que responde a un permiso o a un plan.
fn answer(desk: &Desk, busy: &Busy, item: &str, key: &'static str, allowed: bool, remember: bool) -> Callback<MouseEvent> {
    let (desk, busy, item) = (desk.clone(), busy.clone(), item.to_string());
    Callback::from(move |_| { let (desk, item) = (desk.clone(), item.clone()); busy.run(key, async move { desk.run(Action::Answer { item, allowed, remember, choices: None }).await }); })
}

#[derive(Properties, PartialEq)]
struct PendingProps { agent: AttrValue, pending: RemotePending, desk: Desk }

#[component]
fn Permission(PendingProps { agent, pending, desk }: &PendingProps) -> Html {
    let busy = use_busy();
    let RemotePending::Permission { item, verb, target, command, cwd, description, added, removed, remember, detail, .. } = pending else { return Html::default() };
    let what = if command.is_some() { "ejecutar un comando".to_string() } else if added + removed > 0 { format!("editar {target}") } else { format!("{} {target}", verb.to_lowercase()).trim().to_string() };
    let on = |key, allowed, remember| answer(desk, &busy, item, key, allowed, remember);
    html! {
        <>
            <div class="r-rule"><span>{ format!("{agent} pide permiso") }</span></div>
            <div class="r-perm">
                <div class="r-perm-what">{ "Quiere " }<b>{ what }</b>{ " en tu PC" }</div>
                if let Some(command) = command { <div class="r-cmd"><span class="r-cmd-p">{ "$" }</span>{ format!(" {command}") }<span class="r-cmd-cwd">{ cwd }</span></div> } else if let Some(detail) = detail { <div class="r-cmd">{ detail }</div> }
                { changes(*added, *removed) }
                if !description.is_empty() { <div class="r-why">{ description }</div> }
            </div>
            <div class="r-acts">
                <button type="button" class="r-btn is-tall" disabled={busy.any()} onclick={on("deny", false, false)}>{ busy.label("deny", "Rechazar") }</button>
                <button type="button" class="r-btn is-warn is-tall" disabled={busy.any()} onclick={on("allow", true, false)}>{ busy.label("allow", "Permitir una vez") }</button>
                if let Some(always) = remember { <button type="button" class="r-btn is-ghost is-wide" disabled={busy.any()} onclick={on("always", true, true)}>{ busy.label("always", always) }</button> }
            </div>
            <div class="r-hint">{ "también lo verás en el PC · lo que respondas primero manda" }</div>
        </>
    }
}

#[component]
fn Plan(PendingProps { agent, pending, desk }: &PendingProps) -> Html {
    let busy = use_busy();
    let RemotePending::Plan { item, plan } = pending else { return Html::default() };
    html! {
        <>
            <div class="r-rule"><span>{ format!("{agent} terminó el plan") }</span></div>
            <div class="r-plan"><Markdown text={if plan.is_empty() { "Sin detalles.".to_string() } else { plan.clone() }} /></div>
            <div class="r-acts">
                <button type="button" class="r-btn is-tall" disabled={busy.any()} onclick={answer(desk, &busy, item, "deny", false, false)}>{ busy.label("deny", "Seguir planificando") }</button>
                <button type="button" class="r-btn is-primary is-tall" disabled={busy.any()} onclick={answer(desk, &busy, item, "allow", true, false)}>{ busy.label("allow", "Aprobar plan") }</button>
            </div>
        </>
    }
}

/// Marca una opción. Si solo cabe una, sustituye a la anterior y a lo escrito; si caben varias, pulsarla otra vez la quita.
fn pick(question: &RemoteQuestion, choice: &mut QuestionChoice, label: &str) {
    if !question.multi_select { choice.selected = vec![label.into()]; choice.other.clear(); return; }
    match choice.selected.iter().position(|one| one == label) { Some(at) => { choice.selected.remove(at); } None => choice.selected.push(label.into()) }
}

fn write(question: &RemoteQuestion, choice: &mut QuestionChoice, text: String) {
    choice.other = text;
    if !question.multi_select { choice.selected.clear(); }
}

#[derive(Properties, PartialEq)]
struct QuestionProps { agent: AttrValue, item: String, title: String, questions: Vec<RemoteQuestion>, desk: Desk }

#[component]
fn Questions(QuestionProps { agent, item, title, questions, desk }: &QuestionProps) -> Html {
    let (step, writing, busy, area) = (use_state(|| 0), use_state(|| false), use_busy(), use_node_ref());
    let choices = use_state(|| questions.iter().map(|question| QuestionChoice { question: question.question.clone(), selected: Vec::new(), other: String::new() }).collect::<Vec<_>>());
    // Al pedir otra respuesta se escribe en el acto.
    { let area = area.clone(); use_effect_with(*writing, move |writing| if let Some(area) = area.cast::<HtmlElement>().filter(|_| *writing) { let _ = area.focus(); }); }
    let Some((question, choice)) = questions.get(*step).zip(choices.get(*step)) else { return Html::default() };
    let last = *step + 1 == questions.len();
    let answered = !choice.selected.is_empty() || !choice.other.trim().is_empty();
    let change = |work: Box<dyn Fn(&RemoteQuestion, &mut QuestionChoice, String)>| { let (choices, step, question) = (choices.clone(), *step, question.clone()); move |text: String| { let mut next = (*choices).clone(); work(&question, &mut next[step], text); choices.set(next); } };
    let on_pick = Callback::from(change(Box::new(|question, choice, label| pick(question, choice, &label))));
    let on_write = Callback::from(change(Box::new(write)));
    let send = |key: &'static str, allowed: bool| {
        let (desk, busy, action) = (desk.clone(), busy.clone(), Action::Answer { item: item.clone(), allowed, remember: false, choices: Some((*choices).clone()) });
        move || { let (desk, action) = (desk.clone(), action.clone()); busy.run(key, async move { desk.run(action).await }); }
    };
    let skip = { let send = send("skip", false); move |_: MouseEvent| send() };
    let advance = { let (send, step, writing) = (send("send", true), step.clone(), writing.clone()); move |_: MouseEvent| if last { send() } else { step.set(*step + 1); writing.set(false); } };
    html! {
        <>
            <div class="r-rule"><span>{ if title.is_empty() { format!("{agent} pregunta") } else { title.clone() } }</span>if questions.len() > 1 { <span class="r-n">{ format!("{} de {}", *step + 1, questions.len()) }</span> }</div>
            <p class="r-q">{ &question.question }</p>
            <div class="r-opts">
                { for question.options.iter().enumerate().map(|(at, option)| {
                    let (chosen, label) = (choice.selected.contains(&option.label), option.label.clone());
                    html! {
                        <button type="button" class={classes!("r-opt", chosen.then_some("is-sel"))} aria-pressed={chosen.to_string()} onclick={on_pick.reform(move |_| label.clone())}>
                            <span class="r-opt-k">{ at + 1 }</span>
                            <span><b>{ &option.title }if option.recommended { <small>{ " · recomendada" }</small> }</b>if !option.description.is_empty() { <span>{ &option.description }</span> }</span>
                        </button>
                    }
                }) }
                if question.other {
                    if *writing || question.options.is_empty() {
                        <textarea ref={area} key={*step} class="r-other-input" rows="2" value={choice.other.clone()} placeholder="Tu respuesta…" aria-label="Tu respuesta" oninput={on_write.reform(|event: InputEvent| event.target_unchecked_into::<HtmlTextAreaElement>().value())} />
                    } else {
                        <button type="button" class="r-other" onclick={let writing = writing.clone(); move |_| writing.set(true)}>{ art::icon(art::PENCIL, 15) }{ "Otra respuesta…" }</button>
                    }
                }
            </div>
            <div class="r-row">
                <button type="button" class="r-btn is-ghost is-tall" disabled={busy.any()} onclick={skip}>{ busy.label("skip", "Omitir") }</button>
                <button type="button" class="r-btn is-primary is-tall r-grow" disabled={!answered || busy.any()} onclick={advance}>{ busy.label("send", if last { "Responder" } else { "Siguiente" }) }</button>
            </div>
        </>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_answer_or_several() {
        let question = |multi_select| RemoteQuestion { question: "¿Cuál?".into(), header: String::new(), multi_select, other: true, secret: false, options: Vec::new() };
        let empty = || QuestionChoice { question: "¿Cuál?".into(), selected: Vec::new(), other: String::new() };
        let (one, mut choice) = (question(false), empty());
        pick(&one, &mut choice, "a");
        pick(&one, &mut choice, "b");
        assert_eq!(choice.selected, ["b"]);
        write(&one, &mut choice, "otra".into());
        assert_eq!((choice.selected.len(), choice.other.as_str()), (0, "otra"));
        pick(&one, &mut choice, "a");
        assert_eq!((choice.selected.as_slice(), choice.other.as_str()), (["a".to_string()].as_slice(), ""));
        let (many, mut choice) = (question(true), empty());
        for label in ["a", "b", "a", "c"] { pick(&many, &mut choice, label); }
        write(&many, &mut choice, "y otra".into());
        assert_eq!((choice.selected, choice.other), (vec!["b".to_string(), "c".to_string()], "y otra".to_string()));
    }
}
