//! La pantalla de emparejar: el código que enseña el equipo, escrito o leído de su QR.
use web_sys::{HtmlElement, HtmlInputElement};
use yew::platform::spawn_local;
use yew::prelude::*;

use crate::art;
use crate::client;
use crate::page;

const LONG: usize = 6;

/// Lo que se ha escrito, como lo espera el equipo: «ab1-2cd» es «AB12CD».
fn tidy(text: &str) -> String { text.to_uppercase().chars().filter(|letter| letter.is_ascii_uppercase() || letter.is_ascii_digit()).take(LONG).collect() }

#[derive(Properties, PartialEq)]
pub struct Props { /** Por qué hay que emparejar otra vez, si lo dijo el equipo. */ pub reason: Option<String> }

#[component]
pub fn Pair(props: &Props) -> Html {
    let code = use_state(|| tidy(&page::from_hash(&page::window().location().hash().unwrap_or_default(), "pair").unwrap_or_default()));
    let name = use_state(|| client::usual_name(&page::navigator().user_agent().unwrap_or_default()));
    let (busy, error, field) = (use_state(|| false), use_state(|| props.reason.clone()), use_node_ref());
    let submit = { let (code, name, busy, error) = (code.clone(), name.clone(), busy.clone(), error.clone()); Callback::from(move |()| {
        if code.len() < LONG || *busy { return; }
        busy.set(true);
        error.set(None);
        let (code, name, busy, error) = (code.clone(), name.clone(), busy.clone(), error.clone());
        spawn_local(async move {
            match client::pair(&code, &name).await {
                Ok(()) => { page::clean_address(); let _ = page::window().location().reload(); }
                Err(reason) => { error.set(Some(reason)); busy.set(false); }
            }
        });
    }) };
    // Desde el QR el código ya viene en la dirección: se empareja sin teclear nada.
    { let submit = submit.clone(); use_effect_with((), move |()| submit.emit(())); }
    let typed = { let code = code.clone(); move |event: InputEvent| code.set(tidy(&event.target_unchecked_into::<HtmlInputElement>().value())) };
    let named = { let name = name.clone(); move |event: InputEvent| name.set(event.target_unchecked_into::<HtmlInputElement>().value()) };
    let enter = { let submit = submit.clone(); move |event: KeyboardEvent| if event.key() == "Enter" { submit.emit(()); } };
    let focus = { let field = field.clone(); move |_| if let Some(field) = field.cast::<HtmlElement>() { let _ = field.focus(); } };
    let cells = (0..LONG).map(|at| html! {
        <>if at == LONG / 2 { <em>{ "–" }</em> }<span class={classes!("r-code-cell", (at == code.len()).then_some("is-current"))}>{ code.get(at..=at).unwrap_or_default() }</span></>
    });
    html! {
        <div class="r-screen">
            <header class="r-top">{ art::brand(18) }<span class="r-wordmark">{ "trex" }</span></header>
            <main class="r-pair">
                <h1>{ "Conecta con tu PC" }</h1>
                <details class="r-pair-help">
                    <summary>{ "¿Dónde está el código?" }</summary>
                    <p>{ "En Trex, abre Ajustes › Conexiones › Remoto. Pulsa «Emparejar un móvil» y escanea el QR o escribe los seis caracteres." }</p>
                </details>
                <div class="r-rule"><span>{ "Código de emparejamiento" }</span></div>
                <label class="r-code" onclick={focus}>
                    { for cells }
                    <input ref={field} aria-label="Código de emparejado" autocomplete="one-time-code" autocapitalize="characters" spellcheck="false" value={(*code).clone()} maxlength="8" oninput={typed} onkeydown={enter} />
                </label>
                <label class="r-field"><span>{ "Nombre de este dispositivo" }</span><input value={(*name).clone()} maxlength="60" oninput={named} /></label>
                <div class="r-addr"><span>{ "servidor" }</span><span>{ page::window().location().host().unwrap_or_default() }</span></div>
                if let Some(error) = &*error { <p class="r-error" role="alert">{ error }</p> }
                <div class="r-cta"><button type="button" class="r-btn is-primary is-large" disabled={code.len() < LONG || *busy} onclick={submit.reform(|_| ())}>
                    if *busy { { art::loader(14) }{ "Emparejando…" } } else { { "Vincular dispositivo" } }
                </button></div>
            </main>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_read_however_it_is_written() {
        assert_eq!([tidy("ab1-2cd"), tidy(" a b 1 2 c d e f "), tidy("ñ€1")], ["AB12CD", "AB12CD", "1"]);
    }
}
