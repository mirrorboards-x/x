//! Rust sources read as syntax: the paths a file names with its `use` aliases resolved, its
//! items and attributes. Comments and string literals are never paths, so a word in them is
//! never a finding.
//!
//! The body of a macro call is tokens, not syntax, so a visitor of syn does not see into it.
//! [`macro_expressions`] reads a body as the expressions it holds when it can, and
//! [`token_paths`] and [`token_keywords`] read any body as tokens: a path or a keyword inside a
//! macro call is never hidden from a rule.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use proc_macro2::{Spacing, TokenStream, TokenTree};
use syn::parse::Parser as _;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};

use crate::report::ToolError;
use crate::repository::read_text;

/// A parsed `.rs` file.
pub struct SourceFile {
    pub path: PathBuf,
    pub syntax: syn::File,
}

pub fn parse_rust_file(path: &Path) -> Result<SourceFile, ToolError> {
    let text = read_text(path)?;
    let syntax = syn::parse_file(&text)
        .map_err(|error| ToolError(format!("cannot parse {}: {error}", path.display())))?;

    Ok(SourceFile {
        path: path.to_owned(),
        syntax,
    })
}

pub fn parse_rust_files(paths: &[PathBuf]) -> Result<Vec<SourceFile>, ToolError> {
    paths.iter().map(|path| parse_rust_file(path)).collect()
}

pub fn line_of(span: proc_macro2::Span) -> usize {
    span.start().line
}

/// A path as code names it, with the aliases of its file resolved.
#[derive(Debug, Clone)]
pub struct UsedPath {
    pub segments: Vec<String>,
    pub line: usize,
}

impl UsedPath {
    pub fn joined(&self) -> String {
        self.segments.join("::")
    }
}

/// The `use` aliases of a file: the last name of each import and the path it stands for. Scopes
/// inside the file are not told apart.
#[derive(Default)]
pub struct Aliases {
    aliases: BTreeMap<String, Vec<String>>,
    /// Every path an import names; a glob ends in `*`.
    pub imports: Vec<UsedPath>,
}

impl Aliases {
    pub fn of(file: &syn::File) -> Self {
        let mut collector = AliasCollector::default();
        collector.visit_file(file);

        collector.aliases
    }

    /// The path with its first segment replaced by what an import says it stands for.
    pub fn resolve(&self, path: &syn::Path) -> Vec<String> {
        let segments: Vec<String> = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();

        let Some(first) = segments.first() else {
            return segments;
        };
        match self.aliases.get(first) {
            Some(full) if path.leading_colon.is_none() => {
                let mut resolved = full.clone();
                resolved.extend(segments.into_iter().skip(1));
                resolved
            }
            _ => segments,
        }
    }

    /// Segments of a path read from tokens, resolved as [`Aliases::resolve`] does.
    pub fn resolve_segments(&self, segments: &[String], leading_colon: bool) -> Vec<String> {
        let Some(first) = segments.first() else {
            return segments.to_vec();
        };
        match self.aliases.get(first) {
            Some(full) if !leading_colon => {
                let mut resolved = full.clone();
                resolved.extend(segments.iter().skip(1).cloned());
                resolved
            }
            _ => segments.to_vec(),
        }
    }

    fn collect_tree(&mut self, tree: &syn::UseTree, prefix: &[String]) {
        match tree {
            syn::UseTree::Path(path) => {
                let mut longer = prefix.to_vec();
                longer.push(path.ident.to_string());
                self.collect_tree(&path.tree, &longer);
            }
            syn::UseTree::Name(name) => {
                let ident = name.ident.to_string();
                let mut full = prefix.to_vec();
                if ident != "self" {
                    full.push(ident);
                }
                self.add(full, name.ident.span(), None);
            }
            syn::UseTree::Rename(rename) => {
                let mut full = prefix.to_vec();
                let ident = rename.ident.to_string();
                if ident != "self" {
                    full.push(ident);
                }
                self.add(full, rename.ident.span(), Some(rename.rename.to_string()));
            }
            syn::UseTree::Glob(glob) => {
                let mut full = prefix.to_vec();
                full.push("*".to_owned());
                self.imports.push(UsedPath {
                    segments: full,
                    line: line_of(glob.star_token.span),
                });
            }
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.collect_tree(tree, prefix);
                }
            }
        }
    }

    fn add(&mut self, full: Vec<String>, span: proc_macro2::Span, rename: Option<String>) {
        let Some(last) = full.last().cloned() else {
            return;
        };

        self.imports.push(UsedPath {
            segments: full.clone(),
            line: line_of(span),
        });
        if rename.as_deref() != Some("_") {
            self.aliases.insert(rename.unwrap_or(last), full);
        }
    }
}

#[derive(Default)]
struct AliasCollector {
    aliases: Aliases,
}

impl<'ast> Visit<'ast> for AliasCollector {
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.aliases.collect_tree(&item.tree, &[]);
    }
}

/// Every path a file names in code (expressions, types, patterns, trait bounds, macro names),
/// resolved, and every import.
pub fn used_paths(file: &syn::File) -> Vec<UsedPath> {
    let aliases = Aliases::of(file);
    let mut collector = PathCollector {
        aliases: &aliases,
        paths: Vec::new(),
    };
    collector.visit_file(file);

    let mut paths = collector.paths;
    paths.extend(aliases.imports.iter().cloned());

    paths
}

struct PathCollector<'aliases> {
    aliases: &'aliases Aliases,
    paths: Vec<UsedPath>,
}

impl<'ast> Visit<'ast> for PathCollector<'_> {
    fn visit_item_use(&mut self, _item: &'ast syn::ItemUse) {}

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        for path in token_paths(&invocation.tokens) {
            self.paths.push(UsedPath {
                segments: self
                    .aliases
                    .resolve_segments(&path.segments, path.leading_colon),
                line: path.line,
            });
        }

        visit::visit_macro(self, invocation);
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let line = path
            .segments
            .first()
            .map(|segment| line_of(segment.ident.span()))
            .unwrap_or_default();
        self.paths.push(UsedPath {
            segments: self.aliases.resolve(path),
            line,
        });

        visit::visit_path(self, path);
    }
}

/// `#[cfg(test)]`.
pub fn is_test_only(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        let syn::Meta::List(list) = &attribute.meta else {
            return false;
        };

        list.path.is_ident("cfg") && list.tokens.to_string() == "test"
    })
}

/// The name of the last segment of an attribute's path: `test` for `#[tokio::test]`.
pub fn attribute_name(attribute: &syn::Attribute) -> String {
    attribute
        .path()
        .segments
        .last()
        .map(|segment| segment.ident.to_string())
        .unwrap_or_default()
}

/// The name of a type's last path segment, `BrowserClock` for `crate::BrowserClock<T>`.
pub fn type_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        syn::Type::Reference(reference) => type_name(&reference.elem),
        syn::Type::Paren(paren) => type_name(&paren.elem),
        syn::Type::Group(group) => type_name(&group.elem),
        _ => None,
    }
}

/// One `impl Trait for Type` outside `#[cfg(test)]`.
pub struct TraitImplementation {
    /// The trait's last segment, `Signer`.
    pub trait_name: String,
    pub type_name: String,
    pub line: usize,
}

pub fn trait_implementations(file: &syn::File) -> Vec<TraitImplementation> {
    let mut collector = ImplementationCollector::default();
    collector.visit_file(file);

    collector.found
}

#[derive(Default)]
struct ImplementationCollector {
    found: Vec<TraitImplementation>,
}

impl<'ast> Visit<'ast> for ImplementationCollector {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !is_test_only(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_impl(&mut self, implementation: &'ast syn::ItemImpl) {
        let Some((_, trait_path, _)) = &implementation.trait_ else {
            return;
        };
        let Some(segment) = trait_path.segments.last() else {
            return;
        };

        self.found.push(TraitImplementation {
            trait_name: segment.ident.to_string(),
            type_name: type_name(&implementation.self_ty).unwrap_or_default(),
            line: line_of(segment.ident.span()),
        });
    }
}

/// The value of every `const NAME: &str = "…";` of the files, by name.
pub fn string_constants(files: &[SourceFile]) -> BTreeMap<String, String> {
    let mut constants = BTreeMap::new();

    for file in files {
        let mut collector = ConstantCollector {
            constants: &mut constants,
        };
        collector.visit_file(&file.syntax);
    }

    constants
}

struct ConstantCollector<'constants> {
    constants: &'constants mut BTreeMap<String, String>,
}

impl<'ast> Visit<'ast> for ConstantCollector<'_> {
    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        if let syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(literal),
            ..
        }) = item.expr.as_ref()
        {
            self.constants
                .insert(item.ident.to_string(), literal.value());
        }
    }
}

/// A path read from the tokens of a macro call, as written.
#[derive(Debug, Clone)]
pub struct TokenPath {
    pub segments: Vec<String>,
    pub leading_colon: bool,
    pub line: usize,
}

/// Every path in `tokens`, nested groups included: each run of names joined by `::`.
pub fn token_paths(tokens: &TokenStream) -> Vec<TokenPath> {
    let mut paths = Vec::new();
    collect_token_paths(tokens.clone(), &mut paths);

    paths
}

fn collect_token_paths(tokens: TokenStream, paths: &mut Vec<TokenPath>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let is_separator = |at: usize| {
        matches!((trees.get(at), trees.get(at + 1)),
            (Some(TokenTree::Punct(first)), Some(TokenTree::Punct(second)))
                if first.as_char() == ':' && first.spacing() == Spacing::Joint
                    && second.as_char() == ':')
    };
    let is_a_lifetime = |at: usize| {
        at > 0 && matches!(&trees[at - 1], TokenTree::Punct(punct) if punct.as_char() == '\'')
    };

    let mut index = 0;
    while index < trees.len() {
        match &trees[index] {
            TokenTree::Group(group) => {
                collect_token_paths(group.stream(), paths);
                index += 1;
            }
            TokenTree::Ident(ident) if !is_a_lifetime(index) => {
                let mut path = TokenPath {
                    segments: vec![ident.to_string()],
                    leading_colon: index >= 2 && is_separator(index - 2),
                    line: line_of(ident.span()),
                };
                index += 1;
                while is_separator(index) {
                    let Some(TokenTree::Ident(next)) = trees.get(index + 2) else {
                        break;
                    };
                    path.segments.push(next.to_string());
                    index += 3;
                }
                paths.push(path);
            }
            _ => index += 1,
        }
    }
}

/// The keywords `keywords` in `tokens`, nested groups included, with their lines; `'static`
/// is a lifetime, not the keyword.
pub fn token_keywords(tokens: &TokenStream, keywords: &[&str]) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    collect_token_keywords(tokens.clone(), keywords, &mut found);

    found
}

fn collect_token_keywords(
    tokens: TokenStream,
    keywords: &[&str],
    found: &mut Vec<(usize, String)>,
) {
    let mut after_a_quote = false;

    for tree in tokens {
        match &tree {
            TokenTree::Group(group) => {
                collect_token_keywords(group.stream(), keywords, found);
            }
            TokenTree::Ident(ident) if !after_a_quote => {
                let word = ident.to_string();
                if keywords.contains(&word.as_str()) {
                    found.push((line_of(ident.span()), word));
                }
            }
            _ => {}
        }
        after_a_quote = matches!(&tree, TokenTree::Punct(punct) if punct.as_char() == '\'');
    }
}

/// The expressions a macro call's body holds, when it reads as expressions apart by `,` (as
/// `vec![…]`, `assert!(…)` and `format!(…)` do), as `<expression>; <count>` (`vec![x; n]`) or
/// as statements; `None` when it reads as none of them.
pub fn macro_expressions(invocation: &syn::Macro) -> Option<Vec<syn::Expr>> {
    let tokens = invocation.tokens.clone();

    if let Ok(list) =
        Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated.parse2(tokens.clone())
    {
        return Some(list.into_iter().collect());
    }

    let repeated = |input: syn::parse::ParseStream| {
        let value: syn::Expr = input.parse()?;
        let _: syn::Token![;] = input.parse()?;
        let count: syn::Expr = input.parse()?;
        Ok(vec![value, count])
    };
    if let Ok(pair) = repeated.parse2(tokens.clone()) {
        return Some(pair);
    }

    let block = syn::Block::parse_within.parse2(tokens).ok()?;
    let as_expression = syn::Expr::Block(syn::ExprBlock {
        attrs: Vec::new(),
        label: None,
        block: syn::Block {
            brace_token: syn::token::Brace::default(),
            stmts: block,
        },
    });

    Some(vec![as_expression])
}
