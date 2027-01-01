//! `#[command]`: convierte una función del núcleo en una orden que se puede pedir por nombre.
//!
//! Hace el mismo trabajo que `#[tauri::command]`, pero sin ventana: la función queda igual y a su
//! lado aparece un tipo con el mismo nombre que sabe leer los argumentos en JSON y devolver el
//! resultado en JSON. Los argumentos se llaman como en Rust pero en camelCase (`queue_id` llega
//! como `queueId`), igual que hasta ahora. Un parámetro `Core` o `&Core` recibe el núcleo.
//!
//! Una función normal se ejecuta al llamarla y una `async`, al esperar su respuesta, también como en
//! Tauri: así las novedades que la ventana manda seguidas no pueden adelantarse unas a otras.
use proc_macro::TokenStream;
use quote::quote;
use syn::spanned::Spanned;
use syn::{parse_macro_input, Error, FnArg, ItemFn, Pat, ReturnType, Type};

#[proc_macro_attribute]
pub fn command(_: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    expand(&function).unwrap_or_else(|error| error.to_compile_error()).into()
}

fn expand(function: &ItemFn) -> Result<proc_macro2::TokenStream, Error> {
    let name = &function.sig.ident;
    let visibility = &function.vis;
    let text = name.to_string();
    let (mut reads, mut passes) = (Vec::new(), Vec::new());
    for input in &function.sig.inputs {
        let FnArg::Typed(input) = input else { return Err(Error::new(input.span(), "un comando no puede recibir self")) };
        let Pat::Ident(pattern) = &*input.pat else { return Err(Error::new(input.pat.span(), "un comando necesita parámetros con nombre")) };
        let (ident, ty) = (&pattern.ident, &*input.ty);
        match ty {
            Type::Reference(reference) if ends_with(&reference.elem, "Core") => passes.push(quote!(&core)),
            Type::Reference(_) => return Err(Error::new(ty.span(), "los argumentos de un comando se reciben por valor")),
            _ if ends_with(ty, "Core") => passes.push(quote!(core.clone())),
            _ => {
                let key = camel_case(&ident.to_string());
                reads.push(quote!(let #ident: #ty = args.take(#text, #key)?;));
                passes.push(quote!(#ident));
            }
        }
    }
    let wait = function.sig.asyncness.map(|_| quote!(.await));
    let call = quote!(#name(#(#passes),*) #wait);
    let answer = match &function.sig.output {
        ReturnType::Default => quote!({ #call; Ok(::serde_json::Value::Null) }),
        ReturnType::Type(_, ty) if ends_with(ty, "Result") => quote!(::trex_core::commands::reply(#call)),
        ReturnType::Type(..) => quote!(::trex_core::commands::value(#call)),
    };
    let work = quote!({ #(#reads)* #answer });
    let run = match function.sig.asyncness {
        Some(_) => quote!(::std::boxed::Box::pin(async move #work)),
        None => quote! {
            #[allow(unused_mut, unused_variables)]
            fn now(core: ::trex_core::Core, mut args: ::trex_core::commands::Args)
                -> ::std::result::Result<::serde_json::Value, ::serde_json::Value> #work
            ::std::boxed::Box::pin(::std::future::ready(now(core, args)))
        },
    };
    Ok(quote! {
        #function

        #[doc(hidden)]
        #[allow(non_camel_case_types)]
        #visibility struct #name {}

        impl ::trex_core::commands::Command for #name {
            const NAME: &'static str = #text;
            #[allow(unused_mut, unused_variables)]
            fn run(core: ::trex_core::Core, mut args: ::trex_core::commands::Args) -> ::trex_core::commands::CommandFuture { #run }
        }
    })
}

/// El último tramo del tipo es `name` (`Core`, `crate::Core`, `Result<…>`).
fn ends_with(ty: &Type, name: &str) -> bool {
    matches!(ty, Type::Path(path) if path.path.segments.last().is_some_and(|segment| segment.ident == name))
}

fn camel_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for part in name.trim_start_matches("r#").split('_').filter(|part| !part.is_empty()) {
        if out.is_empty() { out.push_str(part); continue; }
        let mut letters = part.chars();
        out.extend(letters.next().map(|first| first.to_ascii_uppercase()));
        out.push_str(letters.as_str());
    }
    out
}
