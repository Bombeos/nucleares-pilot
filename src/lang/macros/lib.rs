//! Macros `text!` et `tr!` (voir `src/lang/mod.rs`). Elles s'écrivent comme `format!`, valeurs prises
//! au passage comprises (`{niveau:.0}`), et passent le modèle et ses valeurs au module `lang`, qui
//! choisit la langue. `macro_rules!` ne sait pas lire les noms à l'intérieur d'un texte : d'où ce petit
//! module à part.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

/// Texte dans les deux langues, `lang::Text` : le français du code (journaux) et celui de l'écran.
#[proc_macro]
pub fn text(input: TokenStream) -> TokenStream {
    expand(input, "literal", "text")
}

/// Texte de l'écran seulement : `&'static str` sans valeur à placer, `String` sinon.
#[proc_macro]
pub fn tr(input: TokenStream) -> TokenStream {
    expand(input, "t", "tr")
}

/// `crate::lang::plain(modèle)`, ou `crate::lang::filled(modèle, &[("nom", &valeur), …])`.
fn expand(input: TokenStream, plain: &str, filled: &str) -> TokenStream {
    let mut tokens = input.into_iter().peekable();
    let Some(TokenTree::Literal(template)) = tokens.next() else {
        return error(Span::call_site(), "le premier argument est le texte français, entre guillemets");
    };
    let written = template.to_string();
    if !written.starts_with('"') {
        return error(template.span(), "le premier argument est le texte français, entre guillemets");
    }
    // Valeurs données après le texte : `valeur` ou `nom = valeur`.
    let mut given: Vec<(Option<String>, TokenStream)> = Vec::new();
    match tokens.next() {
        None => {}
        Some(TokenTree::Punct(p)) if p.as_char() == ',' => {
            let mut current: Vec<TokenTree> = Vec::new();
            for token in tokens.chain([TokenTree::Punct(Punct::new(',', Spacing::Alone))]) {
                if !matches!(&token, TokenTree::Punct(p) if p.as_char() == ',') {
                    current.push(token);
                    continue;
                }
                if current.is_empty() {
                    continue;
                }
                let name = match (&current[0], current.get(1)) {
                    (TokenTree::Ident(name), Some(TokenTree::Punct(p))) if p.as_char() == '=' && p.spacing() == Spacing::Alone => {
                        Some(name.to_string())
                    }
                    _ => None,
                };
                let value = current.drain(..).skip(if name.is_some() { 2 } else { 0 }).collect();
                given.push((name, value));
            }
        }
        Some(other) => return error(other.span(), "une virgule est attendue après le texte"),
    }

    let places = match places(&written) {
        Ok(places) => places,
        Err(message) => return error(template.span(), message),
    };
    // Chaque valeur est rangée sous son nom, ou sous son numéro si elle n'en a pas.
    let mut values: Vec<(String, TokenStream)> = Vec::new();
    let mut number = 0;
    for (name, value) in given {
        let name = name.unwrap_or_else(|| {
            number += 1;
            (number - 1).to_string()
        });
        values.push((name, value));
    }
    for (name, _) in &values {
        if !places.contains(name) {
            return error(template.span(), &format!("la valeur « {name} » n'est pas dans le texte"));
        }
    }
    for name in places {
        if values.iter().any(|(n, _)| *n == name) {
            continue;
        }
        if name.starts_with(|c: char| c.is_ascii_digit()) {
            return error(template.span(), "il manque une valeur après le texte");
        }
        // Prise au passage dans le code autour, comme avec `format!`.
        let ident = TokenTree::Ident(Ident::new(&name, template.span()));
        values.push((name, ident.into()));
    }

    let function = if values.is_empty() { plain } else { filled };
    let mut arguments: Vec<TokenTree> = vec![TokenTree::Literal(template)];
    if !values.is_empty() {
        let mut list: Vec<TokenTree> = Vec::new();
        for (name, value) in values {
            let pair = [
                TokenTree::Literal(Literal::string(&name)),
                punct(','),
                punct('&'),
                TokenTree::Group(Group::new(Delimiter::Parenthesis, value)),
            ];
            list.push(TokenTree::Group(Group::new(Delimiter::Parenthesis, pair.into_iter().collect())));
            list.push(punct(','));
        }
        arguments.extend([punct(','), punct('&'), TokenTree::Group(Group::new(Delimiter::Bracket, list.into_iter().collect()))]);
    }
    let mut call: Vec<TokenTree> = path(&["crate", "lang", function]);
    call.push(TokenTree::Group(Group::new(Delimiter::Parenthesis, arguments.into_iter().collect())));
    call.into_iter().collect()
}

/// Noms des places du texte (`{nom:.1}`), dans l'ordre ; les places sans nom (`{}`) sont numérotées.
fn places(text: &str) -> Result<Vec<String>, &'static str> {
    let mut places: Vec<String> = Vec::new();
    let mut unnamed = 0;
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        if rest[at..].starts_with("{{") || rest[at..].starts_with("}}") {
            rest = &rest[at + 2..];
            continue;
        }
        if rest[..at].ends_with("\\u") {
            // Caractère écrit par son code : « \\u{e9} ».
            rest = &rest[at + rest[at..].find('}').ok_or("accolade non refermée")? + 1..];
            continue;
        }
        let end = rest[at..].find('}').ok_or("accolade non refermée")?;
        let inside = rest[at..].strip_prefix('{').ok_or("accolade fermée sans être ouverte")?;
        let name = inside[..end - 1].split(':').next().unwrap_or("");
        let name = if name.is_empty() {
            unnamed += 1;
            (unnamed - 1).to_string()
        } else {
            name.to_string()
        };
        if !places.contains(&name) {
            places.push(name);
        }
        rest = &rest[at + end + 1..];
    }
    Ok(places)
}

fn punct(c: char) -> TokenTree {
    TokenTree::Punct(Punct::new(c, Spacing::Alone))
}

fn path(names: &[&str]) -> Vec<TokenTree> {
    let mut tokens = Vec::new();
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            tokens.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
            tokens.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
        }
        tokens.push(TokenTree::Ident(Ident::new(name, Span::call_site())));
    }
    tokens
}

fn error(span: Span, message: &str) -> TokenStream {
    let mut tokens = path(&["core", "compile_error"]);
    tokens.push(punct('!'));
    tokens.push(TokenTree::Group(Group::new(Delimiter::Brace, TokenTree::Literal(Literal::string(message)).into())));
    let mut absolute = vec![TokenTree::Punct(Punct::new(':', Spacing::Joint)), TokenTree::Punct(Punct::new(':', Spacing::Alone))];
    absolute.append(&mut tokens);
    absolute.into_iter().map(|mut t| { t.set_span(span); t }).collect()
}
