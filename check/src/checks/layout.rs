//! R-4: a router and a host have the fixed layout of their layer (decision X-5).
//!
//! - A router: `Cargo.toml`; `build.rs` that runs `korea_build::neutral_routes()`; `src/lib.rs`
//!   with the router's declaration (`neutral_router!`) and module declarations only;
//!   `src/ports.rs`; `src/routes/`; `examples/`; `tests/contract.rs` and `tests/scenarios.rs`
//!   and no other test. Nothing else at the top.
//! - A host: `Cargo.toml`; `src/lib.rs`, the host as a library its tests reach, and `src/main.rs`
//!   when it is a program; `tests/` with at least one test file. Nothing else at the top, but
//!   for the Flutter host's `dart/` (decision X-63).
//! - The Dart package of the Flutter host, `dart/`, a directory: `pubspec.yaml`,
//!   `analysis_options.yaml`, `README.md`, `lib/x_host_flutter.dart`, `lib/testing.dart` and
//!   `test/` with at least one `_test.dart` file at any depth; `pubspec.lock` and `.gitignore`
//!   are there too, and what `dart` builds (`.dart_tool`, `build`) is no finding. Nothing else,
//!   and no platform directory (`android`, `ios`, ...) at any depth: platform code is the app's
//!   own library's.
//! - The directory of each layer holds its crates, and `routers/` and `framework/` their
//!   `clippy.toml`.

use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::Layer;
use crate::report::{Finding, ToolError};
use crate::repository::{file_name, rust_files_under, sorted_entries};
use crate::rust_source::{Aliases, line_of, parse_rust_file};

const RULE: u16 = 4;

/// The top of a router's directory.
const ROUTER_TOP: &[&str] = &["Cargo.toml", "build.rs", "examples", "src", "tests"];
/// The files a router's `src/` must have, besides the directory `routes`.
const ROUTER_SOURCES: &[&str] = &["lib.rs", "ports.rs"];
/// A router's tests: its contract and its scenarios, nothing else.
const ROUTER_TESTS: &[&str] = &["contract.rs", "scenarios.rs"];
/// The macro that declares a router.
const ROUTER_DECLARATION: &str = "neutral_router";
/// What a router's `build.rs` runs.
const ROUTE_BUILD: &str = "korea_build::neutral_routes";

/// The top of a host's directory.
const HOST_TOP: &[&str] = &["Cargo.toml", "src", "tests"];
/// The one host that has a Dart package, and where it lies.
const DART_HOST: &str = "x-host-flutter";
const DART_PACKAGE: &str = "dart";
/// The directories of platform code, which a pure Dart package has nowhere inside it.
const PLATFORM_DIRECTORIES: &[&str] = &["android", "ios", "linux", "macos", "web", "windows"];
/// What `dart` and `flutter` build into a package: neither a layout nor platform code.
const DART_ARTIFACTS: &[&str] = &[".dart_tool", "build"];
/// What a Dart package must have.
const DART_REQUIRED: &[&str] = &[
    "pubspec.yaml",
    "analysis_options.yaml",
    "README.md",
    "lib/x_host_flutter.dart",
    "lib/testing.dart",
    "test",
];
/// What a Dart package may have at its top: what it must have, and the files `dart` makes or git
/// keeps.
const DART_TOP: &[&str] = &[
    ".dart_tool",
    "build",
    ".gitignore",
    "README.md",
    "analysis_options.yaml",
    "lib",
    "pubspec.lock",
    "pubspec.yaml",
    "test",
];

/// What a layer's directory holds besides its crates.
fn layer_files(layer: Layer) -> &'static [&'static str] {
    match layer {
        Layer::Framework | Layer::Routers => &["clippy.toml"],
        Layer::Ports | Layer::Hosts | Layer::Tools => &[],
    }
}

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for layer in [Layer::Framework, Layer::Routers, Layer::Ports, Layer::Hosts] {
        let directory = context.repository.layer_directory(layer);
        if !directory.is_dir() {
            continue;
        }

        for entry in sorted_entries(&directory)? {
            let is_crate = entry.join("Cargo.toml").is_file();
            let is_layer_file = layer_files(layer).contains(&file_name(&entry).as_str());
            if !is_crate && !is_layer_file {
                findings.push(
                    Finding::new(
                        RULE,
                        context.display(&entry),
                        None,
                        format!("`{}/` holds only its crates", layer.directory()),
                    )
                    .with_fix(format!(
                        "move it into a crate or out of `{}/`",
                        layer.directory()
                    )),
                );
            }
        }
    }

    for router in context.crates_of(Layer::Routers)? {
        check_router(context, &router, &mut findings)?;
    }
    for host in context.crates_of(Layer::Hosts)? {
        check_host(context, &host, &mut findings)?;
    }

    Ok(findings)
}

fn check_router(
    context: &Context,
    router: &Path,
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    check_top(
        context, router, ROUTER_TOP, ROUTER_TOP, "a router", findings,
    )?;

    for source in ROUTER_SOURCES {
        require(context, &router.join("src").join(source), findings);
    }
    require(context, &router.join("src/routes"), findings);
    require(context, &router.join("examples"), findings);

    let tests = router.join("tests");
    for test in ROUTER_TESTS {
        require(context, &tests.join(test), findings);
    }
    if tests.is_dir() {
        for entry in sorted_entries(&tests)? {
            if !ROUTER_TESTS.contains(&file_name(&entry).as_str()) {
                findings.push(
                    Finding::new(
                        RULE,
                        context.display(&entry),
                        None,
                        "a router's tests are tests/contract.rs and tests/scenarios.rs only"
                            .to_owned(),
                    )
                    .with_fix("write the test as a scenario in tests/scenarios.rs"),
                );
            }
        }
    }

    let library = router.join("src/lib.rs");
    if library.is_file() {
        check_router_library(context, &library, findings)?;
    }

    let build_script = router.join("build.rs");
    if build_script.is_file() {
        let file = parse_rust_file(&build_script)?;
        let mut calls = BuildCalls {
            aliases: Aliases::of(&file.syntax),
            runs_route_build: false,
        };
        calls.visit_file(&file.syntax);

        if !calls.runs_route_build {
            findings.push(
                Finding::new(
                    RULE,
                    context.display(&build_script),
                    None,
                    format!("a router's build.rs does not run `{ROUTE_BUILD}()`"),
                )
                .with_fix(format!("write `fn main() {{ {ROUTE_BUILD}(); }}`")),
            );
        }
    }

    Ok(())
}

/// A router's `lib.rs` holds the router's declaration and module declarations only.
fn check_router_library(
    context: &Context,
    library: &Path,
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    let file = parse_rust_file(library)?;
    let mut declarations = 0;

    for item in &file.syntax.items {
        let (is_allowed, line) = match item {
            syn::Item::Mod(module) => (module.content.is_none(), line_of(module.ident.span())),
            syn::Item::Macro(invocation) => {
                let name = invocation
                    .mac
                    .path
                    .segments
                    .last()
                    .map(|segment| segment.ident.to_string())
                    .unwrap_or_default();
                let is_declaration = name == ROUTER_DECLARATION;
                declarations += usize::from(is_declaration);

                (
                    is_declaration,
                    invocation
                        .mac
                        .path
                        .segments
                        .first()
                        .map(|segment| line_of(segment.ident.span()))
                        .unwrap_or_default(),
                )
            }
            other => (false, item_line(other)),
        };

        if !is_allowed {
            findings.push(Finding::new(
                RULE,
                context.display(library),
                Some(line),
                "a router's lib.rs holds something besides the router's declaration and module \
                 declarations"
                    .to_owned(),
            ).with_fix("move it into a module of its own and declare the module in lib.rs"));
        }
    }

    if declarations != 1 {
        findings.push(Finding::new(
            RULE,
            context.display(library),
            None,
            format!("a router's lib.rs declares the router once, with `{ROUTER_DECLARATION}!`, and this one {declarations} times"),
        ).with_fix(format!("declare the router with one `korea_core::{ROUTER_DECLARATION}!`")));
    }

    Ok(())
}

fn item_line(item: &syn::Item) -> usize {
    use syn::spanned::Spanned as _;

    line_of(item.span())
}

/// Whether a build script calls Korea's route build.
struct BuildCalls {
    aliases: Aliases,
    runs_route_build: bool,
}

impl<'ast> Visit<'ast> for BuildCalls {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref()
            && self.aliases.resolve(&path.path).join("::") == ROUTE_BUILD
        {
            self.runs_route_build = true;
        }

        visit::visit_expr_call(self, call);
    }
}

fn check_host(
    context: &Context,
    host: &Path,
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    let has_dart_package = file_name(host) == DART_HOST;
    let top: Vec<&str> = HOST_TOP
        .iter()
        .copied()
        .chain(has_dart_package.then_some(DART_PACKAGE))
        .collect();
    check_top(context, host, &top, &top, "a host", findings)?;
    require(context, &host.join("src/lib.rs"), findings);
    if has_dart_package {
        check_dart_package(context, &host.join(DART_PACKAGE), findings)?;
    }

    let tests = host.join("tests");
    let has_a_test = tests.is_dir()
        && sorted_entries(&tests)?
            .iter()
            .any(|entry| entry.is_file() && file_name(entry).ends_with(".rs"));
    if tests.is_dir() && !has_a_test {
        findings.push(
            Finding::new(
                RULE,
                context.display(&tests),
                None,
                "a host's tests/ has no test file".to_owned(),
            )
            .with_fix("write the host's tests as tests/<subject>.rs"),
        );
    }

    let sources = host.join("src");
    for file in rust_files_under(&sources)? {
        let name = file_name(&file);
        let is_binary_outside_main = file.parent() == Some(sources.join("bin").as_path());
        if is_binary_outside_main {
            findings.push(
                Finding::new(
                    RULE,
                    context.display(&file),
                    None,
                    format!("a host is one program at most, src/main.rs, and this is `{name}`"),
                )
                .with_fix("make the program src/main.rs or a module of the host's library"),
            );
        }
    }

    Ok(())
}

/// The Dart package of the Flutter host (decision X-63): a pure Dart package with its tests.
fn check_dart_package(
    context: &Context,
    package: &Path,
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    if !package.exists() {
        return Ok(());
    }
    if !package.is_dir() {
        findings.push(
            Finding::new(
                RULE,
                context.display(package),
                None,
                "is not a directory".to_owned(),
            )
            .with_fix("make the Dart package a directory of its own"),
        );

        return Ok(());
    }

    check_top(
        context,
        package,
        DART_REQUIRED,
        DART_TOP,
        "a host's Dart package",
        findings,
    )?;

    let tests = package.join("test");
    let mut test_files = Vec::new();
    dart_files_under(&tests, &mut test_files)?;
    if tests.is_dir()
        && !test_files
            .iter()
            .any(|file| file_name(file).ends_with("_test.dart"))
    {
        findings.push(
            Finding::new(
                RULE,
                context.display(&tests),
                None,
                "a Dart package's test/ has no test file".to_owned(),
            )
            .with_fix("write the package's tests as test/<subject>_test.dart"),
        );
    }

    let mut platform = Vec::new();
    platform_directories_under(package, &mut platform)?;
    for directory in platform {
        findings.push(
            Finding::new(
                RULE,
                context.display(&directory),
                None,
                "platform code in a pure Dart package".to_owned(),
            )
            .with_fix("keep platform code in the app's own library, not in x's package"),
        );
    }

    Ok(())
}

/// Every file under `directory`, at any depth.
fn dart_files_under(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), ToolError> {
    if !directory.is_dir() {
        return Ok(());
    }
    for entry in sorted_entries(directory)? {
        if entry.is_dir() {
            dart_files_under(&entry, files)?;
        } else {
            files.push(entry);
        }
    }

    Ok(())
}

/// The directories of platform code anywhere under `directory`, the build artifacts aside.
fn platform_directories_under(directory: &Path, found: &mut Vec<PathBuf>) -> Result<(), ToolError> {
    for entry in sorted_entries(directory)? {
        let name = file_name(&entry);
        if !entry.is_dir() || DART_ARTIFACTS.contains(&name.as_str()) {
            continue;
        }
        if PLATFORM_DIRECTORIES.contains(&name.as_str()) {
            found.push(entry.clone());
        }
        platform_directories_under(&entry, found)?;
    }

    Ok(())
}

/// The entries at the top of a crate: `required` must be there, and nothing outside `allowed`.
fn check_top(
    context: &Context,
    crate_directory: &Path,
    required: &[&str],
    allowed: &[&str],
    what: &str,
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    for name in required {
        require(context, &crate_directory.join(name), findings);
    }

    for entry in sorted_entries(crate_directory)? {
        let name = file_name(&entry);
        if !allowed.contains(&name.as_str()) {
            findings.push(
                Finding::new(
                    RULE,
                    context.display(&entry),
                    None,
                    format!("`{name}` is not part of the layout of {what}"),
                )
                .with_fix(format!(
                    "keep at the top of {what} only {}",
                    allowed.join(", ")
                )),
            );
        }
    }

    Ok(())
}

fn require(context: &Context, path: &Path, findings: &mut Vec<Finding>) {
    if path.exists() {
        return;
    }

    findings.push(Finding::new(
        RULE,
        context.display(path),
        None,
        "missing from the layout".to_owned(),
    ));
}
