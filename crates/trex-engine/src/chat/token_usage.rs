//! Tokens y coste que informa cada asistente. De `src/tokenUsage.ts`.
//!
//! Es consumo, no lo que ocupa la conversación en la ventana del modelo: eso es [`super::ContextUsage`].
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::format::{format_currency, format_number_up_to};
use crate::json::{record, Fields};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cached_read_tokens: Option<u64>,
    pub cached_write_tokens: Option<u64>,
    /// Entrada de las peticiones que informaron de la caché: el denominador del acierto (Trex CLI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_measured_input_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub requests: Option<u64>,
    #[serde(with = "crate::json::number::option")]
    pub cost_usd: Option<f64>,
    pub partial: bool,
    pub cost_partial: bool,
    /// El coste salió de precios configurados, no del proveedor (Trex CLI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_estimated: Option<bool>,
}

/// El mayor entero que JavaScript distingue del siguiente.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Un recuento válido: entero, no negativo y que JavaScript pueda representar.
pub fn token_count(value: &Value) -> Option<u64> {
    let whole = |number: f64| (number >= 0.0 && number.fract() == 0.0 && number <= MAX_SAFE_INTEGER as f64).then_some(number as u64);
    value.as_u64().or_else(|| value.as_f64().and_then(whole)).filter(|count| *count <= MAX_SAFE_INTEGER)
}

pub fn reported_cost(value: &Value) -> Option<f64> { value.as_f64().filter(|cost| cost.is_finite() && *cost >= 0.0) }

/// Consumo con los nombres comunes (Trex CLI y ACP); nada si no trae ningún dato.
pub fn read_api_usage(raw: &Value) -> Option<ApiUsage> {
    let raw = record(raw)?;
    let count = |key: &str| token_count(raw.field(key));
    let reasoning = if raw.field("reasoningTokens").is_null() { "thoughtTokens" } else { "reasoningTokens" };
    let (input_tokens, output_tokens) = (count("inputTokens"), count("outputTokens"));
    let usage = ApiUsage {
        input_tokens, output_tokens,
        reasoning_tokens: count(reasoning), cached_read_tokens: count("cachedReadTokens"), cached_write_tokens: count("cachedWriteTokens"),
        cache_measured_input_tokens: count("cacheMeasuredInputTokens"), total_tokens: count("totalTokens"), requests: count("requests"),
        cost_usd: reported_cost(raw.field("costUsd")),
        partial: raw.flag("partial") || input_tokens.is_none() || output_tokens.is_none(),
        cost_partial: raw.flag("costPartial"),
        cost_estimated: raw.flag("costEstimated").then_some(true),
    };
    let empty = ApiUsage { partial: usage.partial, cost_partial: usage.cost_partial, ..ApiUsage::default() };
    (usage != empty).then_some(usage)
}

/// Suma lo que se conozca; nada si falta en los dos.
fn sum(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    if a.is_none() && b.is_none() { return None; }
    Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))).filter(|total| *total <= MAX_SAFE_INTEGER)
}

/// Lo que creció `a` desde `b`, sin bajar de cero.
fn minus(a: Option<u64>, b: Option<u64>) -> Option<u64> { a.map(|a| a.saturating_sub(b.unwrap_or(0))) }

fn cost_minus(a: Option<f64>, b: Option<f64>) -> Option<f64> { a.map(|a| (a - b.unwrap_or(0.0)).max(0.0)) }

pub fn add_api_usage(previous: Option<&ApiUsage>, next: Option<&ApiUsage>) -> Option<ApiUsage> {
    let (Some(a), Some(b)) = (previous, next) else { return previous.or(next).cloned() };
    let costs = [a.cost_usd, b.cost_usd];
    Some(ApiUsage {
        input_tokens: sum(a.input_tokens, b.input_tokens), output_tokens: sum(a.output_tokens, b.output_tokens),
        reasoning_tokens: sum(a.reasoning_tokens, b.reasoning_tokens), cached_read_tokens: sum(a.cached_read_tokens, b.cached_read_tokens),
        cached_write_tokens: sum(a.cached_write_tokens, b.cached_write_tokens),
        cache_measured_input_tokens: sum(a.cache_measured_input_tokens, b.cache_measured_input_tokens),
        total_tokens: sum(a.total_tokens, b.total_tokens),
        // Con las peticiones de una sola parte el total engañaría.
        requests: a.requests.zip(b.requests).and_then(|(a, b)| sum(Some(a), Some(b))),
        cost_usd: costs.iter().any(Option::is_some).then(|| costs.iter().flatten().sum()),
        partial: a.partial || b.partial || a.total_tokens.is_none() || b.total_tokens.is_none(),
        cost_partial: a.cost_partial || b.cost_partial || costs.contains(&None),
        cost_estimated: (a.cost_estimated == Some(true) || b.cost_estimated == Some(true)).then_some(true),
    })
}

/// Consumo de una respuesta: el total de la conversación después menos el de antes.
pub fn subtract_api_usage(after: Option<&ApiUsage>, before: Option<&ApiUsage>) -> Option<ApiUsage> {
    let after = after?;
    let Some(before) = before else { return Some(after.clone()) };
    let usage = ApiUsage {
        input_tokens: minus(after.input_tokens, before.input_tokens), output_tokens: minus(after.output_tokens, before.output_tokens),
        reasoning_tokens: minus(after.reasoning_tokens, before.reasoning_tokens), cached_read_tokens: minus(after.cached_read_tokens, before.cached_read_tokens),
        cached_write_tokens: minus(after.cached_write_tokens, before.cached_write_tokens),
        cache_measured_input_tokens: minus(after.cache_measured_input_tokens, before.cache_measured_input_tokens),
        total_tokens: minus(after.total_tokens, before.total_tokens), requests: minus(after.requests, before.requests),
        cost_usd: cost_minus(after.cost_usd, before.cost_usd), partial: after.partial, cost_partial: after.cost_partial,
        cost_estimated: after.cost_estimated.filter(|estimated| *estimated),
    };
    [usage.total_tokens, usage.input_tokens, usage.output_tokens].iter().flatten().any(|tokens| *tokens > 0).then_some(usage)
}

/// `usage` de Claude Code (nombres de la API de Anthropic). Los tokens de la caché no van dentro de `input_tokens`.
pub fn claude_api_usage(raw: &Value) -> Option<ApiUsage> {
    let raw = record(raw)?;
    let count = |key: &str| token_count(raw.field(key));
    let (input, output, read, write) = (count("input_tokens"), count("output_tokens"), count("cache_read_input_tokens"), count("cache_creation_input_tokens"));
    if input.is_none() && output.is_none() { return None; }
    Some(ApiUsage { input_tokens: input, output_tokens: output, cached_read_tokens: read, cached_write_tokens: write,
        total_tokens: Some([input, output, read, write].iter().flatten().sum()), partial: input.is_none() || output.is_none(), ..ApiUsage::default() })
}

/// `TokenUsageBreakdown` de Codex: la caché leída va dentro de `inputTokens` y el razonamiento, dentro de `outputTokens`.
pub fn codex_api_usage(raw: &Value) -> Option<ApiUsage> {
    let raw = record(raw)?;
    let count = |key: &str| token_count(raw.field(key));
    let (input, cached, output) = (count("inputTokens"), count("cachedInputTokens"), count("outputTokens"));
    if input.is_none() && output.is_none() { return None; }
    Some(ApiUsage { input_tokens: minus(input, cached), output_tokens: output, reasoning_tokens: count("reasoningOutputTokens"), cached_read_tokens: cached,
        cached_write_tokens: count("cacheWriteInputTokens"), total_tokens: count("totalTokens").or(Some(input.unwrap_or(0) + output.unwrap_or(0))),
        partial: input.is_none() || output.is_none(), ..ApiUsage::default() })
}

/// Los totales al estilo de OpenAI (Trex CLI) cuentan la caché leída dentro de la entrada: su total queda por debajo de
/// entrada + salida + caché. Los de Anthropic y los de Codex ya normalizados la llevan aparte y suman justo.
pub fn cache_reads_in_input(usage: &ApiUsage) -> bool {
    let (input, output, read) = (usage.input_tokens.unwrap_or(0), usage.output_tokens.unwrap_or(0), usage.cached_read_tokens.unwrap_or(0));
    read > 0 && read <= input && usage.total_tokens.is_some_and(|total| total < input + output + read)
}

/// Tokens procesados por primera vez: entrada sin caché, salida (con su razonamiento) y escritura de caché. La caché leída
/// queda fuera: es releer barato el mismo texto y, si no, dominaría las conversaciones largas.
pub fn new_tokens(usage: Option<&ApiUsage>) -> Option<u64> {
    let usage = usage?;
    if usage.input_tokens.is_none() && usage.output_tokens.is_none() { return usage.total_tokens; }
    let (input, output) = (usage.input_tokens.unwrap_or(0), usage.output_tokens.unwrap_or(0));
    let (read, write) = (usage.cached_read_tokens.unwrap_or(0), usage.cached_write_tokens.unwrap_or(0));
    if cache_reads_in_input(usage) { return Some(input.saturating_sub(read) + output); }
    // El razonamiento que no va dentro de la salida (Gemini) también hubo que generarlo.
    let extra = usage.total_tokens.unwrap_or(0).saturating_sub(input + output + read + write);
    Some(input + output + write + extra)
}

/// De qué se componen los tokens nuevos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTokenParts {
    /// Entrada sin caché.
    pub input: u64,
    /// Casi todo el primer turno: el prompt fijo del agente y sus herramientas.
    pub cache_write: u64,
    pub output: u64,
}

/// Nada si el proveedor no los separa.
pub fn new_token_parts(usage: Option<&ApiUsage>) -> Option<NewTokenParts> {
    let usage = usage?;
    let (input, output) = usage.input_tokens.zip(usage.output_tokens)?;
    let read = if cache_reads_in_input(usage) { usage.cached_read_tokens.unwrap_or(0) } else { 0 };
    Some(NewTokenParts { input: input.saturating_sub(read), cache_write: usage.cached_write_tokens.unwrap_or(0), output })
}

/// La caché leída, que se enseña como un detalle junto a los tokens nuevos.
pub fn cache_read_tokens(usage: Option<&ApiUsage>) -> u64 { usage.and_then(|usage| usage.cached_read_tokens).unwrap_or(0) }

/// Parte de la entrada servida desde la caché del proveedor (0 a 1), contada solo sobre las peticiones que informaron de
/// ella: un proveedor sin ese dato nunca se lee como 0 %.
pub fn cache_hit_rate(usage: Option<&ApiUsage>) -> Option<f64> {
    let usage = usage?;
    let (measured, read) = usage.cache_measured_input_tokens.zip(usage.cached_read_tokens)?;
    (measured > 0).then(|| (read as f64 / measured as f64).min(1.0))
}

/// «93,4 %», con un decimal como mucho.
pub fn cache_hit_rate_label(rate: Option<f64>) -> Option<String> { rate.map(|rate| format!("{} %", format_number_up_to(rate * 100.0, 1))) }

/// Consumo resumido que se guarda por encargo, miembro y equipo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub new_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, with = "crate::json::number::option")]
    pub cost_usd: Option<f64>,
    pub requests: Option<u64>,
}

pub fn usage_totals(usage: Option<&ApiUsage>) -> Option<UsageTotals> {
    let new_tokens = new_tokens(usage)?;
    let usage = usage?;
    Some(UsageTotals { new_tokens, cache_read_tokens: cache_read_tokens(Some(usage)), output_tokens: usage.output_tokens.unwrap_or(0), cost_usd: usage.cost_usd, requests: usage.requests })
}

pub fn add_usage_totals(a: Option<&UsageTotals>, b: Option<&UsageTotals>) -> Option<UsageTotals> {
    let (Some(first), Some(second)) = (a, b) else { return a.or(b).cloned() };
    let costs = [first.cost_usd, second.cost_usd];
    Some(UsageTotals {
        new_tokens: first.new_tokens + second.new_tokens,
        cache_read_tokens: first.cache_read_tokens + second.cache_read_tokens,
        output_tokens: first.output_tokens + second.output_tokens,
        cost_usd: costs.iter().any(Option::is_some).then(|| costs.iter().flatten().sum()),
        requests: sum(first.requests, second.requests),
    })
}

/// Diferencia entre dos totales acumulados; nada si no se consumió nada nuevo.
pub fn subtract_usage_totals(after: Option<&UsageTotals>, before: Option<&UsageTotals>) -> Option<UsageTotals> {
    let after = after?;
    let Some(before) = before else { return (after.new_tokens > 0 || after.output_tokens > 0).then(|| after.clone()) };
    let totals = UsageTotals {
        new_tokens: after.new_tokens.saturating_sub(before.new_tokens),
        cache_read_tokens: after.cache_read_tokens.saturating_sub(before.cache_read_tokens),
        output_tokens: after.output_tokens.saturating_sub(before.output_tokens),
        cost_usd: cost_minus(after.cost_usd, before.cost_usd),
        requests: minus(after.requests, before.requests),
    };
    (totals.new_tokens > 0 || totals.output_tokens > 0 || totals.cache_read_tokens > 0).then_some(totals)
}

/// De dónde sale el coste: de los precios configurados en Trex o del proveedor.
pub fn cost_kind(usage: Option<&ApiUsage>) -> &'static str {
    if usage.is_some_and(|usage| usage.cost_estimated == Some(true)) { "Coste estimado" } else { "Coste informado" }
}

/// Solo el coste informado: uno que falta nunca se enseña como gratis.
pub fn cost_label(value: Option<f64>) -> Option<String> {
    let value = value.filter(|value| value.is_finite() && *value >= 0.0)?;
    if value > 0.0 && value < 0.0001 { return Some("< US$0,0001".to_string()); }
    format_currency(value, "USD", (value < 1.0).then_some(4))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(raw: Value) -> ApiUsage { read_api_usage(&raw).unwrap() }
    fn claude(raw: Value) -> ApiUsage { claude_api_usage(&raw).unwrap() }
    fn codex(raw: Value) -> ApiUsage { codex_api_usage(&raw).unwrap() }

    #[test]
    fn provider_usage_is_normalized_and_the_response_delta_is_a_difference_of_totals() {
        assert_eq!(claude(json!({ "input_tokens": 10, "output_tokens": 20, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 300 })),
            ApiUsage { input_tokens: Some(10), output_tokens: Some(20), cached_read_tokens: Some(1000), cached_write_tokens: Some(300), total_tokens: Some(1330), ..ApiUsage::default() });
        let total = codex(json!({ "inputTokens": 5000, "cachedInputTokens": 4000, "outputTokens": 300, "reasoningOutputTokens": 100, "totalTokens": 5300 }));
        assert_eq!((total.input_tokens, total.cached_read_tokens, total.reasoning_tokens, total.total_tokens), (Some(1000), Some(4000), Some(100), Some(5300)));
        let after = codex(json!({ "inputTokens": 8000, "cachedInputTokens": 6000, "outputTokens": 500, "totalTokens": 8500 }));
        assert_eq!(subtract_api_usage(Some(&after), Some(&total)).unwrap().total_tokens, Some(3200));
        assert_eq!(subtract_api_usage(Some(&total), Some(&total)), None);
        assert_eq!(subtract_api_usage(Some(&total), None).as_ref(), Some(&total));
        assert_eq!((add_api_usage(None, Some(&total)), add_api_usage(None, None)), (Some(total), None));
        assert_eq!((claude_api_usage(&json!({ "cache_read_input_tokens": 5 })), codex_api_usage(&json!([]))), (None, None));
    }

    #[test]
    fn counts_must_be_whole_and_unknown_values_stay_unknown() {
        let counts = json!([5, 5.0, 0, 5.5, -1, "5", null, 9_007_199_254_740_991u64, 9_007_199_254_740_992u64, 1e300]);
        let expected = [Some(5), Some(5), Some(0), None, None, None, None, Some(9_007_199_254_740_991), None, None];
        assert_eq!(crate::json::list(&counts).iter().map(token_count).collect::<Vec<_>>(), expected);
        assert_eq!(read_api_usage(&json!({ "partial": true, "costPartial": true, "requests": "2" })), None);
        assert_eq!(read_api_usage(&json!({ "costEstimated": true })).unwrap().cost_estimated, Some(true));
        let usage = read(json!({ "inputTokens": 1, "thoughtTokens": 7, "reasoningTokens": null }));
        assert_eq!((usage.reasoning_tokens, usage.partial), (Some(7), true));
        assert_eq!(read(json!({ "inputTokens": 1, "thoughtTokens": 7, "reasoningTokens": "x" })).reasoning_tokens, None);
        assert_eq!(serde_json::to_value(read(json!({ "inputTokens": 1, "outputTokens": 2, "costUsd": 3.0 }))).unwrap(), json!({ "inputTokens": 1, "outputTokens": 2,
            "reasoningTokens": null, "cachedReadTokens": null, "cachedWriteTokens": null, "totalTokens": null, "requests": null, "costUsd": 3, "partial": false, "costPartial": false }));
    }

    #[test]
    fn a_sum_keeps_what_is_known_and_marks_what_is_missing() {
        let (known, silent) = (read(json!({ "inputTokens": 100, "outputTokens": 10, "totalTokens": 110, "requests": 1, "costUsd": 0.5 })), read(json!({ "outputTokens": 5 })));
        let both = add_api_usage(Some(&known), Some(&silent)).unwrap();
        assert_eq!((both.input_tokens, both.output_tokens, both.reasoning_tokens, both.total_tokens), (Some(100), Some(15), None, Some(110)));
        assert_eq!((both.requests, both.cost_usd, both.partial, both.cost_partial), (None, Some(0.5), true, true));
        assert_eq!(add_api_usage(Some(&known), Some(&known)).unwrap(),
            ApiUsage { input_tokens: Some(200), output_tokens: Some(20), total_tokens: Some(220), requests: Some(2), cost_usd: Some(1.0), ..ApiUsage::default() });
    }

    #[test]
    fn new_tokens_exclude_cache_reads_for_every_provider() {
        let claude_usage = claude(json!({ "input_tokens": 10, "output_tokens": 20, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 300 }));
        assert_eq!(new_tokens(Some(&claude_usage)), Some(330));
        assert_eq!(new_token_parts(Some(&claude_usage)), Some(NewTokenParts { input: 10, cache_write: 300, output: 20 }));
        let inside = read(json!({ "inputTokens": 150, "outputTokens": 30, "totalTokens": 180, "cachedReadTokens": 80 }));
        assert_eq!(new_token_parts(Some(&inside)), Some(NewTokenParts { input: 70, cache_write: 0, output: 30 }), "la caché que va dentro de la entrada se resta");
        assert_eq!(new_token_parts(None), None);
        assert_eq!(new_tokens(Some(&codex(json!({ "inputTokens": 5000, "cachedInputTokens": 4000, "outputTokens": 300, "totalTokens": 5300 })))), Some(1300));
        assert_eq!(new_tokens(Some(&inside)), Some(100));
        assert_eq!(new_tokens(Some(&read(json!({ "inputTokens": 13138, "outputTokens": 6, "thoughtTokens": 80, "totalTokens": 13224, "cachedReadTokens": 0 })))), Some(13224));
        assert_eq!((new_tokens(Some(&read(json!({ "totalTokens": 42 })))), new_tokens(None)), (Some(42), None));
    }

    #[test]
    fn compact_totals_add_and_subtract() {
        let a = usage_totals(Some(&claude(json!({ "input_tokens": 10, "output_tokens": 20, "cache_read_input_tokens": 1000 })))).unwrap();
        assert_eq!(a, UsageTotals { new_tokens: 30, cache_read_tokens: 1000, output_tokens: 20, cost_usd: None, requests: None });
        let b = UsageTotals { cost_usd: Some(0.5), requests: Some(2), ..a.clone() };
        let both = add_usage_totals(Some(&a), Some(&b)).unwrap();
        assert_eq!(both, UsageTotals { new_tokens: 60, cache_read_tokens: 2000, output_tokens: 40, cost_usd: Some(0.5), requests: Some(2) });
        assert_eq!(subtract_usage_totals(Some(&both), Some(&a)), Some(b));
        assert_eq!((subtract_usage_totals(Some(&a), Some(&a)), subtract_usage_totals(None, Some(&a))), (None, None));
        assert_eq!(subtract_usage_totals(Some(&UsageTotals::default()), None), None);
        assert_eq!((add_usage_totals(Some(&a), None), usage_totals(None)), (Some(a), None));
    }

    #[test]
    fn the_cache_hit_rate_only_counts_requests_that_reported_it() {
        let reported = |input: u64, cached: u64, measured: u64| read(json!({ "inputTokens": input, "outputTokens": 10, "cachedReadTokens": cached,
            "cacheMeasuredInputTokens": measured, "totalTokens": input + 10, "requests": 1 }));
        // Una petición informó de su caché (900 de 1000); otro proveedor no informó de nada (5000 tokens).
        let silent = read(json!({ "inputTokens": 5000, "outputTokens": 10, "totalTokens": 5010, "requests": 1 }));
        let both = add_api_usage(Some(&reported(1000, 900, 1000)), Some(&silent)).unwrap();
        assert_eq!((both.input_tokens, both.cache_measured_input_tokens, cache_hit_rate(Some(&both))), (Some(6000), Some(1000), Some(0.9)));
        assert_eq!(cache_hit_rate_label(cache_hit_rate(Some(&both))).as_deref(), Some("90 %"));
        assert_eq!(cache_hit_rate(Some(&silent)), None, "sin datos de caché no se sabe: nunca es 0 %");
        // La respuesta del chat es una diferencia de totales y conserva su propio denominador.
        let delta = subtract_api_usage(add_api_usage(Some(&both), Some(&reported(2000, 500, 2000))).as_ref(), Some(&both)).unwrap();
        assert_eq!((delta.cache_measured_input_tokens, cache_hit_rate(Some(&delta))), (Some(2000), Some(0.25)));
        assert!(serde_json::to_value(&silent).unwrap().get("cacheMeasuredInputTokens").is_none());
        assert_eq!((cache_hit_rate(None), cache_hit_rate_label(None), cache_hit_rate_label(Some(0.93444))), (None, None, Some("93,4 %".to_string())));
    }

    #[test]
    fn an_estimated_cost_is_labelled_and_a_missing_one_is_never_free() {
        let (reported, estimated) = (read(json!({ "inputTokens": 100, "outputTokens": 10, "costUsd": 0.002 })),
            read(json!({ "inputTokens": 100, "outputTokens": 10, "costUsd": 0.001, "costEstimated": true })));
        assert_eq!([cost_kind(Some(&reported)), cost_kind(Some(&estimated)), cost_kind(None)], ["Coste informado", "Coste estimado", "Coste informado"]);
        // Con una parte estimada el total es una estimación, y la respuesta también.
        let both = add_api_usage(Some(&reported), Some(&estimated)).unwrap();
        assert_eq!(cost_kind(Some(&both)), "Coste estimado");
        assert_eq!(cost_kind(subtract_api_usage(Some(&both), Some(&reported)).as_ref()), "Coste estimado");
        assert_eq!(read(json!({ "inputTokens": 1, "outputTokens": 1, "costEstimated": "yes" })).cost_estimated, None);
        assert_eq!([0.0, 0.00005, 0.0123, 0.5, 1.25, 12345.678].map(|value| cost_label(Some(value)).unwrap()),
            ["0,00\u{a0}US$", "< US$0,0001", "0,0123\u{a0}US$", "0,50\u{a0}US$", "1,25\u{a0}US$", "12.345,68\u{a0}US$"]);
        assert_eq!([None, Some(-1.0), Some(f64::NAN)].map(cost_label), [None, None, None]);
    }
}
