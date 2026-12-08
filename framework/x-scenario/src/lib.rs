//! The attribute `#[scenario]`: a test of x written once that runs natively, under `cargo test`,
//! and as WASM, under `wasm-bindgen-test` (x-spec, chapter "Testy, CI i wydania", decision X-19, tests T-1 and T-2).
//!
//! ```ignore
//! use x_scenario::scenario;
//!
//! #[scenario]
//! async fn a_command_without_a_key_is_refused() {
//!     let world = world();
//!
//!     let refused = query(&world, request, None).await.unwrap_err();
//!
//!     assert_eq!(refused.code, "key_required");
//! }
//! ```
//!
//! A scenario may be `async`, because a browser never blocks: in WASM the test runner of
//! `wasm-bindgen-test` awaits it on the event loop. Natively the same body runs to its end under
//! `futures::executor::block_on`, which parks the test's thread while the future waits for a
//! wake-up. That parking is the one thing here that the framework itself may not do, and it
//! happens only in a native test binary.
//!
//! The test crate depends on what the written code names, so its manifest shows what it runs on:
//!
//! ```toml
//! [dev-dependencies]
//! futures = { version = "0.3", default-features = false, features = ["std", "executor"] }
//! x-scenario = { path = "../../framework/x-scenario" }
//!
//! [target.'cfg(target_arch = "wasm32")'.dev-dependencies]
//! wasm-bindgen-test = "0.3"
//! ```
//!
//! `#[ignore]` and `#[should_panic]` after `#[scenario]` hold on both targets.

#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use syn::{ItemFn, parse_macro_input};

/// Makes the function one test on each target: `#[test]` natively and `#[wasm_bindgen_test]`
/// in WASM. The function takes no arguments and returns what `#[test]` accepts.
#[proc_macro_attribute]
pub fn scenario(arguments: TokenStream, function: TokenStream) -> TokenStream {
    if !arguments.is_empty() {
        let error = syn::Error::new(Span::call_site(), "`#[scenario]` takes no arguments");

        return error.to_compile_error().into();
    }

    let function = parse_macro_input!(function as ItemFn);

    match test_on_both_targets(function) {
        Ok(tests) => tests.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn test_on_both_targets(function: ItemFn) -> syn::Result<proc_macro2::TokenStream> {
    let signature = &function.sig;

    if !signature.inputs.is_empty() {
        return Err(syn::Error::new_spanned(
            &signature.inputs,
            "a scenario takes no arguments: it builds its world itself",
        ));
    }
    if !signature.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &signature.generics,
            "a scenario has no type parameters",
        ));
    }

    let ItemFn {
        attrs: attributes,
        vis: visibility,
        sig: signature,
        block: body,
    } = function;
    let name = &signature.ident;
    let output = &signature.output;

    // The test's own attributes come after ours: `#[wasm_bindgen_test]` reads `#[ignore]` and
    // `#[should_panic]` only from the attributes that follow it.
    let native_test = if signature.asyncness.is_some() {
        quote! {
            #[cfg(not(target_arch = "wasm32"))]
            #[test]
            #(#attributes)*
            #visibility fn #name() #output {
                ::futures::executor::block_on(async move #body)
            }
        }
    } else {
        quote! {
            #[cfg(not(target_arch = "wasm32"))]
            #[test]
            #(#attributes)*
            #visibility #signature #body
        }
    };

    let wasm_test = quote! {
        #[cfg(target_arch = "wasm32")]
        #[::wasm_bindgen_test::wasm_bindgen_test]
        #(#attributes)*
        #visibility #signature #body
    };

    Ok(quote! {
        #native_test
        #wasm_test
    })
}
