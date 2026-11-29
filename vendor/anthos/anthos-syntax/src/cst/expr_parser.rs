//! Lossless Expression, Type, Attribute, Match-Arm, Closure, & Call CST Enrichment
//! (`anthos_syntax::cst::expr_parser`).
//!
//! Operates as a pure lossless tree-folding pass over balanced [`GreenElement`] slices:
//! every input element is preserved in exact byte order (`sum(out.byte_len) == sum(in.byte_len)`).

use std::sync::Arc;

use crate::{SyntaxLang, TokenKind};

use super::{CstKind, GreenElement, GreenNode};

fn token_text(elem: &GreenElement) -> Option<&str> {
    match elem {
        GreenElement::Token(t) => Some(t.text.as_ref()),
        GreenElement::Node(_) => None,
    }
}

fn is_trivia_or_comment(elem: &GreenElement) -> bool {
    matches!(
        elem,
        GreenElement::Token(t)
            if matches!(
                t.kind,
                CstKind::Trivia | CstKind::LexToken(TokenKind::Comment | TokenKind::DocComment)
            )
    )
}

fn next_non_trivia(elems: &[GreenElement], idx: usize) -> Option<usize> {
    (idx..elems.len()).find(|&k| !is_trivia_or_comment(&elems[k]))
}

fn is_ident_like(elem: &GreenElement) -> bool {
    matches!(
        elem,
        GreenElement::Token(t)
            if matches!(
                t.kind,
                CstKind::Identifier
                    | CstKind::LexToken(TokenKind::Function | TokenKind::Type | TokenKind::Property)
            )
    )
}

fn is_decl_keyword(word: &str) -> bool {
    matches!(word, "fn" | "def" | "function" | "class" | "struct" | "enum" | "trait" | "interface")
}

/// Enriches a balanced [`GreenElement`] sequence with expression-level CST nodes while preserving exact byte order.
pub(super) fn enrich_expression_nodes(elems: Vec<GreenElement>, lang: SyntaxLang) -> Vec<GreenElement> {
    if elems.is_empty() || matches!(lang, SyntaxLang::Markdown | SyntaxLang::Json | SyntaxLang::Toml | SyntaxLang::Shell) {
        return elems;
    }
    fold_statements_and_control(fold_atoms_and_calls(elems, lang), lang)
}

fn fold_atoms_and_calls(elems: Vec<GreenElement>, lang: SyntaxLang) -> Vec<GreenElement> {
    let mut out = Vec::with_capacity(elems.len());
    let mut i = 0usize;
    let mut prev_sig_word: Option<String> = None;

    while i < elems.len() {
        // 1. Attribute / Decorator (`#[...]` in Rust, `@decorator(...)` in Python/TS)
        if let GreenElement::Token(tok) = &elems[i]
            && tok.kind == CstKind::LexToken(TokenKind::Attribute)
        {
            let attr_lbl = tok
                .text
                .trim_start_matches("#![")
                .trim_start_matches("#[")
                .trim_start_matches('@')
                .trim_end_matches(']')
                .split(['(', ' ', '['])
                .next()
                .unwrap_or("")
                .trim();
            let mut end = i + 1;
            if matches!(lang, SyntaxLang::Python | SyntaxLang::TypeScript)
                && end < elems.len()
                && elems[end].kind() == CstKind::ParenList
            {
                end += 1;
            }
            let lbl = (!attr_lbl.is_empty()).then(|| Arc::from(attr_lbl));
            let slice: Vec<GreenElement> = elems[i..end].to_vec();
            out.push(GreenElement::Node(GreenNode::new(
                CstKind::AttributeItem,
                lbl,
                slice,
            )));
            i = end;
            prev_sig_word = None;
            continue;
        }

        // 2. Macro invocation (`println!(...)`, `vec![...]`, `quote! { ... }`)
        if let GreenElement::Token(tok) = &elems[i]
            && tok.kind == CstKind::LexToken(TokenKind::Macro)
            && let Some(arg_idx) = next_non_trivia(&elems, i + 1)
            && matches!(
                elems[arg_idx].kind(),
                CstKind::ParenList | CstKind::BracketList | CstKind::Block
            )
        {
            let mac_name = tok.text.trim_end_matches('!');
            let lbl = (!mac_name.is_empty()).then(|| Arc::from(mac_name));
            let slice = elems[i..=arg_idx].to_vec();
            out.push(GreenElement::Node(GreenNode::new(
                CstKind::MacroInvokeExpr,
                lbl,
                slice,
            )));
            i = arg_idx + 1;
            prev_sig_word = None;
            continue;
        }

        // 3. Function / Method / Path Call (`foo(...)`, `a.b(...)`, `Mod::func(...)`)
        if is_ident_like(&elems[i]) && !prev_sig_word.as_deref().is_some_and(is_decl_keyword) {
            let mut end_ident = i;
            let mut last_name = token_text(&elems[i]).unwrap_or("").to_string();
            loop {
                let Some(sep_idx) = next_non_trivia(&elems, end_ident + 1) else {
                    break;
                };
                let sep_txt = token_text(&elems[sep_idx]).unwrap_or("");
                if (sep_txt == "." || sep_txt == "::")
                    && let Some(nxt_id) = next_non_trivia(&elems, sep_idx + 1)
                    && is_ident_like(&elems[nxt_id])
                {
                    last_name = token_text(&elems[nxt_id]).unwrap_or("").to_string();
                    end_ident = nxt_id;
                } else {
                    break;
                }
            }
            if let Some(paren_idx) = next_non_trivia(&elems, end_ident + 1)
                && elems[paren_idx].kind() == CstKind::ParenList
            {
                let after_paren = next_non_trivia(&elems, paren_idx + 1);
                let is_arrow_closure = after_paren
                    .and_then(|idx| token_text(&elems[idx]))
                    .is_some_and(|t| t == "=>");
                if !is_arrow_closure {
                    let lbl = (!last_name.is_empty()).then(|| Arc::from(last_name.as_str()));
                    let slice = elems[i..=paren_idx].to_vec();
                    out.push(GreenElement::Node(GreenNode::new(
                        CstKind::CallExpr,
                        lbl,
                        slice,
                    )));
                    i = paren_idx + 1;
                    prev_sig_word = None;
                    continue;
                }
            }
        }

        // 4. Type Annotation (`-> RetType` or `: TypeName`)
        if let Some(txt) = token_text(&elems[i])
            && (txt == "->"
                || (txt == ":" && prev_sig_word.as_deref().is_some_and(|w| w != "case" && w != "default")))
            && let Some(ty_idx) = next_non_trivia(&elems, i + 1)
            && matches!(
                &elems[ty_idx],
                GreenElement::Token(t)
                    if matches!(t.kind, CstKind::LexToken(TokenKind::Type) | CstKind::Identifier)
            )
        {
            let mut ty_end = ty_idx;
            let ty_name = token_text(&elems[ty_idx]).unwrap_or("").to_string();
            if let Some(gen_open) = next_non_trivia(&elems, ty_idx + 1)
                && token_text(&elems[gen_open]) == Some("<")
            {
                let mut depth = 1i32;
                let mut scan = gen_open + 1;
                while scan < elems.len() && depth > 0 {
                    match token_text(&elems[scan]) {
                        Some("<") => depth += 1,
                        Some(">") => depth -= 1,
                        Some(";") | Some("{") => break,
                        _ => {}
                    }
                    if depth == 0 {
                        ty_end = scan;
                        break;
                    }
                    scan += 1;
                }
            }
            let lbl = (!ty_name.is_empty()).then(|| Arc::from(ty_name.as_str()));
            let slice = elems[i..=ty_end].to_vec();
            out.push(GreenElement::Node(GreenNode::new(
                CstKind::TypeAnnotation,
                lbl,
                slice,
            )));
            i = ty_end + 1;
            prev_sig_word = None;
            continue;
        }

        if !is_trivia_or_comment(&elems[i]) {
            prev_sig_word = token_text(&elems[i]).map(str::to_string);
        }
        out.push(elems[i].clone());
        i += 1;
    }
    out
}

fn fold_statements_and_control(elems: Vec<GreenElement>, lang: SyntaxLang) -> Vec<GreenElement> {
    let mut out = Vec::with_capacity(elems.len());
    let mut i = 0usize;

    while i < elems.len() {
        let word = token_text(&elems[i]).unwrap_or("");

        // 1. Rust `match scrutinee { arms... }` or TS `switch (...) { ... }`
        if (word == "match" && lang == SyntaxLang::Rust)
            || (word == "switch" && lang == SyntaxLang::TypeScript)
        {
            let mut scan = i + 1;
            let mut found_block = None;
            while scan < elems.len() {
                if token_text(&elems[scan]) == Some(";") {
                    break;
                }
                if elems[scan].kind() == CstKind::Block {
                    found_block = Some(scan);
                    break;
                }
                scan += 1;
            }
            if let Some(blk_idx) = found_block {
                let mut match_children = elems[i..blk_idx].to_vec();
                if let GreenElement::Node(blk) = &elems[blk_idx] {
                    let enriched_blk = enrich_match_arms_block(blk);
                    match_children.push(GreenElement::Node(enriched_blk));
                } else {
                    match_children.push(elems[blk_idx].clone());
                }
                out.push(GreenElement::Node(GreenNode::new(
                    CstKind::MatchExpr,
                    None,
                    match_children,
                )));
                i = blk_idx + 1;
                continue;
            }
        }

        // 2. Arrow Closure `(a, b) => body` (TypeScript)
        if lang == SyntaxLang::TypeScript
            && elems[i].kind() == CstKind::ParenList
            && let Some(arrow_idx) = next_non_trivia(&elems, i + 1)
            && token_text(&elems[arrow_idx]) == Some("=>")
            && let Some(body_idx) = next_non_trivia(&elems, arrow_idx + 1)
        {
            let slice = elems[i..=body_idx].to_vec();
            out.push(GreenElement::Node(GreenNode::new(
                CstKind::ClosureExpr,
                None,
                slice,
            )));
            i = body_idx + 1;
            continue;
        }

        // 3. Rust Pipe Closure `|x, y| body`
        if lang == SyntaxLang::Rust && word == "|" {
            let mut close_pipe = None;
            for (offset, el) in elems[i + 1..].iter().enumerate() {
                let idx = i + 1 + offset;
                if token_text(el) == Some("|") {
                    close_pipe = Some(idx);
                    break;
                }
                if matches!(token_text(el), Some(";") | Some("{")) || idx - i > 24 {
                    break;
                }
            }
            if let Some(cp) = close_pipe
                && let Some(body_idx) = next_non_trivia(&elems, cp + 1)
            {
                let slice = elems[i..=body_idx].to_vec();
                out.push(GreenElement::Node(GreenNode::new(
                    CstKind::ClosureExpr,
                    None,
                    slice,
                )));
                i = body_idx + 1;
                continue;
            }
        }

        // 4. `let` / `const` binding statement up to `;`
        if matches!(word, "let" | "const") && matches!(lang, SyntaxLang::Rust | SyntaxLang::TypeScript) {
            let mut semi_idx = None;
            let mut binding_name: Option<String> = None;
            for (offset, el) in elems[i + 1..].iter().enumerate() {
                let idx = i + 1 + offset;
                if binding_name.is_none()
                    && is_ident_like(el)
                    && token_text(el) != Some("mut")
                {
                    binding_name = token_text(el).map(str::to_string);
                }
                if token_text(el) == Some(";") {
                    semi_idx = Some(idx);
                    break;
                }
                if offset > 64 {
                    break;
                }
            }
            if let Some(end_s) = semi_idx {
                let lbl = binding_name.as_deref().map(Arc::from);
                let slice = elems[i..=end_s].to_vec();
                out.push(GreenElement::Node(GreenNode::new(
                    CstKind::LetBinding,
                    lbl,
                    slice,
                )));
                i = end_s + 1;
                continue;
            }
        }

        out.push(elems[i].clone());
        i += 1;
    }
    out
}

fn enrich_match_arms_block(blk: &Arc<GreenNode>) -> Arc<GreenNode> {
    if blk.children.len() < 3 {
        return blk.clone();
    }
    let last_idx = blk.children.len() - 1;
    let open = blk.children[0].clone();
    let close = blk.children[last_idx].clone();
    let interior = &blk.children[1..last_idx];
    if !interior.iter().any(|e| token_text(e) == Some("=>")) {
        return blk.clone();
    }

    let mut wrapped = Vec::with_capacity(blk.children.len());
    wrapped.push(open);

    let mut arm_buf: Vec<GreenElement> = Vec::new();
    let mut seen_fat_arrow = false;
    for el in interior {
        let txt = token_text(el);
        if txt == Some("=>") {
            seen_fat_arrow = true;
        }
        let finishes_arm = seen_fat_arrow
            && (txt == Some(",") || (el.kind() == CstKind::Block && arm_buf.len() >= 2));
        arm_buf.push(el.clone());
        if finishes_arm {
            wrapped.push(GreenElement::Node(GreenNode::new(
                CstKind::MatchArm,
                None,
                 std::mem::take(&mut arm_buf),
            )));
            seen_fat_arrow = false;
        }
    }
    if !arm_buf.is_empty() {
        if seen_fat_arrow {
            wrapped.push(GreenElement::Node(GreenNode::new(
                CstKind::MatchArm,
                None,
                arm_buf,
            )));
        } else {
            wrapped.extend(arm_buf);
        }
    }
    wrapped.push(close);
    GreenNode::new(CstKind::Block, blk.label.clone(), wrapped)
}
