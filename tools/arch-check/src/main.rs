//! Syntax extraction only. Module resolution and policy live in scripts/architecture/.
use proc_macro2::{Span, TokenStream, TokenTree};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io};
use syn::{
    spanned::Spanned,
    visit::{self, Visit},
    Attribute, Item, UseTree,
};

#[derive(Default)]
struct Scan {
    facts: Vec<Value>,
    modules: Vec<String>,
    function: String,
    scopes: Vec<usize>,
    command: bool,
}

// Shared fixtures are enabled by workspace dev-dependencies, not production builds.
fn test_cfg(meta: &syn::Meta) -> bool {
    match meta {
        syn::Meta::Path(path) => path.is_ident("test"),
        syn::Meta::NameValue(pair) if pair.path.is_ident("feature") => {
            matches!(&pair.value, syn::Expr::Lit(lit) if matches!(&lit.lit, syn::Lit::Str(s) if s.value() == "test-support"))
        }
        syn::Meta::List(list) if list.path.is_ident("any") => list
            .parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            )
            .is_ok_and(|items| !items.is_empty() && items.iter().all(test_cfg)),
        _ => false,
    }
}

fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg")
                && a.parse_args::<syn::Meta>().is_ok_and(|cfg| test_cfg(&cfg)))
    })
}

fn path(p: &syn::Path) -> String {
    p.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}

impl Scan {
    fn emit(&mut self, kind: &str, span: Span, target: &str, alias: &str) {
        let at = span.start();
        self.facts
            .push(json!({"kind":kind, "target":target, "alias":alias,
            "line":at.line, "column":at.column+1, "inline":self.modules,
            "fn":self.function, "scopes":self.scopes, "command":self.command}));
    }

    fn imports(&mut self, prefix: &str, tree: &UseTree) {
        match tree {
            UseTree::Path(p) => self.imports(&format!("{prefix}{}::", p.ident), &p.tree),
            UseTree::Group(g) => g.items.iter().for_each(|t| self.imports(prefix, t)),
            UseTree::Glob(_) => self.emit("unsupported", tree.span(), "glob import", ""),
            leaf => {
                let (name, alias) = match leaf {
                    UseTree::Name(n) => (&n.ident, &n.ident),
                    UseTree::Rename(r) => (&r.ident, &r.rename),
                    _ => unreachable!(),
                };
                let target = if name == "self" {
                    prefix.trim_end_matches("::").to_owned()
                } else {
                    format!("{prefix}{name}")
                };
                let binding = if alias == "self" {
                    target.rsplit("::").next().unwrap().to_owned()
                } else {
                    alias.to_string()
                };
                self.emit("import", leaf.span(), &target, &binding);
            }
        }
    }

    // Macro bodies are token trees, not parsed expressions. Preserve nested paths and strings.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut ts = tokens.into_iter().peekable();
        while let Some(t) = ts.next() {
            match t {
                TokenTree::Group(g) => self.tokens(g.stream()),
                TokenTree::Literal(l) => {
                    if let Ok(s) = syn::parse_str::<syn::LitStr>(&l.to_string()) {
                        self.emit("literal", l.span(), &s.value(), "");
                    }
                }
                TokenTree::Ident(i) => {
                    let mut name = i.to_string();
                    while matches!(ts.peek(), Some(TokenTree::Punct(p)) if p.as_char() == ':') {
                        let mut look = ts.clone();
                        look.next();
                        if !matches!(look.next(), Some(TokenTree::Punct(p)) if p.as_char() == ':') {
                            break;
                        }
                        let Some(TokenTree::Ident(next)) = look.next() else {
                            break;
                        };
                        name.push_str(&format!("::{next}"));
                        ts = look;
                    }
                    self.emit("path", i.span(), &name, "");
                }
                _ => (),
            }
        }
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Fn(i) => &i.attrs,
            Item::Use(i) => &i.attrs,
            Item::Mod(i) => &i.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Const(i) => &i.attrs,
            Item::Static(i) => &i.attrs,
            Item::Struct(i) => &i.attrs,
            Item::Enum(i) => &i.attrs,
            Item::Type(i) => &i.attrs,
            Item::Macro(i) => &i.attrs,
            Item::Trait(i) => &i.attrs,
            _ => return visit::visit_item(self, item),
        };
        if test_only(attrs) {
            if let Item::Mod(m) = item {
                if m.content.is_none() {
                    self.emit("test-module", m.span(), &m.ident.to_string(), "");
                }
            }
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if m.attrs.iter().any(|a| a.path().is_ident("path")) {
            self.emit("unsupported", m.span(), "#[path]", "");
        }
        self.emit("module", m.ident.span(), &m.ident.to_string(), "");
        self.modules.push(m.ident.to_string());
        visit::visit_item_mod(self, m);
        self.modules.pop();
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let prev = std::mem::replace(&mut self.function, f.sig.ident.to_string());
        let command = self.command;
        self.command |= f.attrs.iter().any(|a| {
            a.path()
                .segments
                .last()
                .is_some_and(|s| s.ident == "command")
        });
        for a in &f.attrs {
            let options = a
                .meta
                .require_list()
                .map(|list| list.tokens.to_string())
                .unwrap_or_default();
            self.emit("attribute", a.span(), &path(a.path()), &options);
        }
        visit::visit_item_fn(self, f);
        self.function = prev;
        self.command = command;
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if test_only(&f.attrs) {
            return;
        }
        let prev = std::mem::replace(&mut self.function, f.sig.ident.to_string());
        visit::visit_impl_item_fn(self, f);
        self.function = prev;
    }

    fn visit_block(&mut self, b: &'ast syn::Block) {
        self.scopes.push(b.span().byte_range().start);
        visit::visit_block(self, b);
        self.scopes.pop();
    }

    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        self.imports("", &u.tree);
    }

    fn visit_item_extern_crate(&mut self, c: &'ast syn::ItemExternCrate) {
        let name = c.rename.as_ref().map_or(&c.ident, |(_, alias)| alias);
        self.emit("import", c.span(), &c.ident.to_string(), &name.to_string());
    }

    fn visit_path(&mut self, p: &'ast syn::Path) {
        self.emit("path", p.span(), &path(p), "");
        visit::visit_path(self, p);
    }

    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        // Generic method names such as query() also occur on URLs and HTTP clients.
        let receiver = match &*m.receiver {
            syn::Expr::Path(p) => path(&p.path),
            syn::Expr::Field(f) => match &f.member {
                syn::Member::Named(id) => id.to_string(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        if m.method == "invoke_handler" {
            let handler = match m.args.first() {
                Some(syn::Expr::Call(call)) if call.args.is_empty() => match &*call.func {
                    syn::Expr::Path(p) => path(&p.path),
                    _ => String::new(),
                },
                _ => String::new(),
            };
            self.emit("ipc-handler", m.method.span(), &handler, "");
        }
        self.emit("method", m.method.span(), &m.method.to_string(), &receiver);
        visit::visit_expr_method_call(self, m);
    }

    fn visit_lit_str(&mut self, l: &'ast syn::LitStr) {
        self.emit("literal", l.span(), &l.value(), "");
    }

    // Extract the first function in the single-arm registry macro without
    // expanding it. Its body must be a direct call to a handler macro.
    fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
        if item.ident.as_ref().is_some_and(|i| i == "ipc_registry") {
            use syn::parse::Parser;
            let tokens = item.mac.tokens.clone().into_iter().collect::<Vec<_>>();
            if let [_, _, _, TokenTree::Group(body), ..] = tokens.as_slice() {
                let first = |input: syn::parse::ParseStream| {
                    let f = input.parse::<syn::ItemFn>()?;
                    Ok((f, input.parse::<TokenStream>()?))
                };
                if let Ok((f, tail)) = first.parse2(body.stream()) {
                    if let [syn::Stmt::Expr(syn::Expr::Macro(m), None)] = f.block.stmts.as_slice() {
                        self.emit(
                            "ipc-registry",
                            f.sig.ident.span(),
                            &format!("{}:{}", f.sig.ident, path(&m.mac.path)),
                            &m.mac.tokens.to_string(),
                        );
                    }
                    // The exporter contains macro repetitions, not Rust expressions.
                    // Skip the tail only if every function is provably test-only.
                    let tests = |input: syn::parse::ParseStream| {
                        while !input.is_empty() {
                            if !test_only(&input.call(Attribute::parse_outer)?) {
                                return Err(input.error("production item"));
                            }
                            input.parse::<syn::Signature>()?;
                            let block;
                            syn::braced!(block in input);
                            block.parse::<TokenStream>()?;
                        }
                        Ok(())
                    };
                    let single_arm = tokens.len() == 4
                        || matches!(&tokens[4..], [TokenTree::Punct(p)] if p.as_char() == ';');
                    if single_arm && tests.parse2(tail).is_ok() {
                        self.visit_item_fn(&f);
                        return;
                    }
                }
            }
        }
        visit::visit_item_macro(self, item);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        if m.path.is_ident("include") {
            self.emit("unsupported", m.span(), "include!", "");
        }
        self.visit_path(&m.path);
        self.tokens(m.tokens.clone());
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let files: BTreeMap<String, String> = serde_json::from_reader(io::stdin())?;
    let mut output = BTreeMap::new();
    for (file, source) in files {
        let ast = syn::parse_file(&source)
            .map_err(|e| format!("{file}:{}: {e}", e.span().start().line))?;
        let mut scan = Scan::default();
        if !test_only(&ast.attrs) {
            scan.visit_file(&ast);
        }
        output.insert(file, scan.facts);
    }
    serde_json::to_writer(io::stdout(), &output)?;
    Ok(())
}
