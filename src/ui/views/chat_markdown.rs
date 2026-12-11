//! Chat-native Markdown & Git/Developer component renderer for Hushroom (`chat_markdown.rs`):
//! - Preserves single line breaks (`\n` from `Shift+Enter`) inside prose paragraphs and blockquotes
//! - Renders headings, inline formatting (`**bold**`, `*italic*`, `` `code` ``, `~~strike~~`, `[links](url)`),
//!   clickable `||spoiler||` spans, bullet/numbered/task lists, GFM alert callouts (`> [!NOTE]`, etc.),
//!   GFM tables, and horizontal rules
//! - Renders syntax-highlighted `CodeBlock`s and auto-detected unified Git diffs (`CodeBlock::unified_diff(true)`)
//!   with `+added -removed` diff stats, file headers, and one-click Copy
//! - Renders structured Git Commit cards (`commit <sha>`), NIP-34 / `gitworkshop.dev` & Git Forge
//!   Repository / Issue / Pull Request / Commit / Compare cards (plus consolidated `GitWorkshopList` for >3 links),
//!   Cordn invite cards (`cordn1...`), and Nostr note embeds.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

use kit::core::{ActiveTheme, Theme};
use kit::icons::{Icon, Lucide};
use kit::syntax::SyntaxLang;
use kit::ui::{
    Button, ButtonSize, ButtonVariant, Card, CodeBlock, InlineMarkdownPalette, MarkdownListKind,
    Separator, parse_inline_markdown_spans, styled_inline_markdown,
};
use gpui::{
    AnyElement, App, Entity, FontWeight, HighlightStyle, Hsla, MouseButton, RenderImage,
    SharedString, StyledText, div, img, prelude::*, px,
};
use hushroom_core::{
    chat::{Embed, Picture},
    cordn::{
        BuiltInPack, Nip30,
        links::{self, CordnLink},
        references,
    },
    git_links::{
        self as git, GIT_CARDS_FULL, GitLinkKind, GitRef, GitStatus, ParsedCommitHeader,
        is_unified_diff, normalize_unified_diff, parse_commit_header,
    },
};

use crate::ui::{
    store::HushroomStore,
    theme::HushroomPalette,
    views::common::copy_with_toast,
};

/// Chat-native block AST node that preserves user line breaks (`\n`) inside paragraphs and blockquotes
/// and auto-detects raw unfenced Git commit headers and `diff --git` patches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatBlock {
    Heading {
        level: u8,
        text: String,
    },
    /// Consecutive non-empty prose lines separated by `\n` (each line is rendered on its own row).
    Paragraph(Vec<String>),
    Callout {
        kind: String,
        lines: Vec<String>,
    },
    Blockquote(Vec<String>),
    Code {
        lang: String,
        filename: Option<String>,
        source: String,
        is_diff: bool,
    },
    CommitHeader(ParsedCommitHeader),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    List(Vec<(MarkdownListKind, String)>),
    Rule,
}

fn parse_list_marker(trimmed: &str) -> Option<(MarkdownListKind, &str)> {
    if let Some(rest) = trimmed
        .strip_prefix("- [x] ")
        .or_else(|| trimmed.strip_prefix("- [X] "))
        .or_else(|| trimmed.strip_prefix("* [x] "))
        .or_else(|| trimmed.strip_prefix("* [X] "))
    {
        return Some((MarkdownListKind::Task(true), rest.trim()));
    }
    if let Some(rest) = trimmed
        .strip_prefix("- [ ] ")
        .or_else(|| trimmed.strip_prefix("* [ ] "))
    {
        return Some((MarkdownListKind::Task(false), rest.trim()));
    }
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        return Some((MarkdownListKind::Bullet, rest.trim()));
    }
    let digits_end = trimmed
        .as_bytes()
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if digits_end > 0
        && digits_end <= 4
        && let Some(after_dot) = trimmed[digits_end..].strip_prefix(". ")
        && let Ok(num) = trimmed[..digits_end].parse::<usize>()
    {
        return Some((MarkdownListKind::Numbered(num), after_dot.trim()));
    }
    None
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    matches!(trimmed, "---" | "***" | "___" | "- - -" | "* * *")
}

fn parse_fence_open(trimmed: &str) -> Option<(&str, &str)> {
    if let Some(rest) = trimmed.strip_prefix("```") {
        Some(("```", rest.trim()))
    } else if let Some(rest) = trimmed.strip_prefix("~~~") {
        Some(("~~~", rest.trim()))
    } else {
        None
    }
}

fn split_lang_and_filename(info: &str) -> (String, Option<String>) {
    let trimmed = info.trim();
    if trimmed.is_empty() {
        return (String::new(), None);
    }
    // Supports `rust:src/main.rs` or `rust title="src/main.rs"` or `rust src/main.rs`
    if let Some((l, f)) = trimmed.split_once(':')
        && !f.is_empty()
        && !f.eq_ignore_ascii_case("diff")
    {
        return (l.trim().to_string(), Some(f.trim().to_string()));
    }
    let mut parts = trimmed.split_whitespace();
    let lang = parts.next().unwrap_or("").to_string();
    if let Some(rest) = parts.next() {
        let clean = rest
            .strip_prefix("title=")
            .or_else(|| rest.strip_prefix("file="))
            .unwrap_or(rest)
            .trim_matches(['"', '\'']);
        if !clean.is_empty() {
            return (lang, Some(clean.to_string()));
        }
    }
    (lang, None)
}

fn starts_raw_diff_at(lines: &[&str], idx: usize) -> bool {
    let l = lines[idx].trim_start();
    if l.starts_with("diff --git ") {
        return true;
    }
    if l.starts_with("--- a/")
        && lines
            .get(idx + 1)
            .is_some_and(|n| n.trim_start().starts_with("+++ b/"))
    {
        return true;
    }
    if l.starts_with("@@ -") && l.contains(" +") && l.contains(" @@") {
        return true;
    }
    false
}

/// Parses a chat message into [`ChatBlock`]s, preserving user `\n` line breaks inside paragraphs
/// and blockquotes while recognizing fenced code/diff blocks and raw unfenced Git commits & diffs.
pub fn parse_chat_blocks(src: &str) -> Vec<ChatBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = src
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut i = 0usize;

    while i < lines.len() {
        let raw_line = lines[i];
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code or diff blocks (``` or ~~~, streaming-safe if unclosed)
        if let Some((fence_marker, info)) = parse_fence_open(trimmed) {
            let (lang, filename) = split_lang_and_filename(info);
            i += 1;
            let mut buf = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with(fence_marker) {
                buf.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let source = buf.join("\n");
            let is_diff = is_unified_diff(info, &source);
            blocks.push(ChatBlock::Code {
                lang,
                filename,
                source,
                is_diff,
            });
            continue;
        }

        // 2. Raw unfenced Git commit header (`commit <sha>`)
        if trimmed.starts_with("commit ")
            && let Some(commit_hdr) = parse_commit_header(&lines[i..].join("\n"))
        {
            blocks.push(ChatBlock::CommitHeader(commit_hdr));
            i += 1;
            while i < lines.len() {
                let lt = lines[i].trim();
                if lt.is_empty() {
                    i += 1;
                    // Also consume indented commit subject line if next line isn't a diff
                    if i < lines.len()
                        && !starts_raw_diff_at(&lines, i)
                        && !lines[i].trim_start().starts_with("```")
                    {
                        i += 1;
                    }
                    break;
                }
                if lt.starts_with("Author:")
                    || lt.starts_with("Date:")
                    || lt.starts_with("Merge:")
                {
                    i += 1;
                } else {
                    break;
                }
            }
            continue;
        }

        // 3. Raw unfenced unified Git diff (`diff --git ...` or `--- a/...\n+++ b/...` or `@@ -... @@`)
        if starts_raw_diff_at(&lines, i) {
            let mut buf = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                let lt = l.trim();
                if lt.starts_with("```") {
                    break;
                }
                let looks_diff_line = l.starts_with("diff --git ")
                    || l.starts_with("index ")
                    || l.starts_with("--- ")
                    || l.starts_with("+++ ")
                    || l.starts_with("@@ ")
                    || l.starts_with('+')
                    || l.starts_with('-')
                    || l.starts_with(' ')
                    || l.starts_with("new file mode")
                    || l.starts_with("deleted file mode")
                    || l.starts_with("similarity index")
                    || l.starts_with("rename from")
                    || l.starts_with("rename to");
                if looks_diff_line {
                    buf.push(l);
                    i += 1;
                } else {
                    break;
                }
            }
            if !buf.is_empty() {
                blocks.push(ChatBlock::Code {
                    lang: "diff".into(),
                    filename: None,
                    source: buf.join("\n"),
                    is_diff: true,
                });
                continue;
            }
        }

        // 4. Horizontal rule (only if not followed immediately by `+++ b/`)
        if is_horizontal_rule(trimmed) {
            blocks.push(ChatBlock::Rule);
            i += 1;
            continue;
        }

        // 5. Headings (# .. ####)
        if let Some((lvl, rest)) = trimmed
            .strip_prefix("#### ")
            .map(|r| (4u8, r))
            .or_else(|| trimmed.strip_prefix("### ").map(|r| (3u8, r)))
            .or_else(|| trimmed.strip_prefix("## ").map(|r| (2u8, r)))
            .or_else(|| trimmed.strip_prefix("# ").map(|r| (1u8, r)))
        {
            blocks.push(ChatBlock::Heading {
                level: lvl,
                text: rest.trim().to_string(),
            });
            i += 1;
            continue;
        }

        // 6. GitHub Alert Callout (> [!NOTE], > [!IMPORTANT], etc.)
        if let Some(after_alert) = trimmed.strip_prefix("> [!")
            && let Some(close_br) = after_alert.find(']')
        {
            let kind = after_alert[..close_br].trim().to_ascii_uppercase();
            let trailing_same_line = after_alert[close_br + 1..].trim();
            i += 1;
            let mut body_lines = Vec::new();
            if !trailing_same_line.is_empty() {
                body_lines.push(trailing_same_line.to_string());
            }
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let q = lines[i].trim_start().trim_start_matches('>').trim();
                if !q.is_empty() {
                    body_lines.push(q.to_string());
                }
                i += 1;
            }
            blocks.push(ChatBlock::Callout {
                kind,
                lines: body_lines,
            });
            continue;
        }

        // 7. Standard Blockquote (preserves multi-line quoted lines)
        if trimmed.starts_with("> ") || trimmed == ">" {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim();
                if qt.starts_with("> [!") {
                    break;
                }
                if qt.starts_with('>') {
                    let clean = qt.trim_start_matches('>').trim();
                    quote_lines.push(clean.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            if !quote_lines.is_empty() {
                blocks.push(ChatBlock::Blockquote(quote_lines));
            }
            continue;
        }

        // 8. GFM Table
        if trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() > 2 {
            let split_cells = |row: &str| -> Vec<String> {
                row.trim()
                    .trim_matches('|')
                    .split('|')
                    .map(|c| c.trim().to_string())
                    .collect()
            };
            let headers = split_cells(trimmed);
            i += 1;
            if i < lines.len() && lines[i].contains("---") {
                i += 1;
            }
            let mut rows = Vec::new();
            while i < lines.len() {
                let rt = lines[i].trim();
                if rt.starts_with('|') && rt.ends_with('|') {
                    rows.push(split_cells(rt));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(ChatBlock::Table { headers, rows });
            continue;
        }

        // 9. Bullet, Numbered, and Task Lists
        if parse_list_marker(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                let lt = lines[i].trim();
                if let Some((kind, text)) = parse_list_marker(lt) {
                    items.push((kind, text.to_string()));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(ChatBlock::List(items));
            continue;
        }

        // 10. Paragraph: keeps each `\n`-separated line as its own row so Shift+Enter line breaks
        // always render as visual line breaks in chat!
        let mut para_lines = vec![raw_line.trim_end().to_string()];
        i += 1;
        while i < lines.len() {
            let nxt_raw = lines[i];
            let nxt = nxt_raw.trim();
            if nxt.is_empty()
                || nxt.starts_with("# ")
                || nxt.starts_with("## ")
                || nxt.starts_with("### ")
                || nxt.starts_with("#### ")
                || parse_fence_open(nxt).is_some()
                || starts_raw_diff_at(&lines, i)
                || nxt.starts_with('>')
                || (nxt.starts_with('|') && nxt.ends_with('|') && nxt.len() > 2)
                || is_horizontal_rule(nxt)
                || parse_list_marker(nxt).is_some()
            {
                break;
            }
            para_lines.push(nxt_raw.trim_end().to_string());
            i += 1;
        }
        blocks.push(ChatBlock::Paragraph(para_lines));
    }

    blocks
}

thread_local! {
    static BLOCK_CACHE: RefCell<HashMap<String, Vec<ChatBlock>>> = RefCell::new(HashMap::new());
    static LINK_CACHE: RefCell<HashMap<String, (Option<(String, String, &'static str)>, Vec<(String, GitRef)>)>> =
        RefCell::new(HashMap::new());
}

fn parse_chat_blocks_cached(src: &str) -> Vec<ChatBlock> {
    BLOCK_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if let Some(cached) = map.get(src) {
            return cached.clone();
        }
        let parsed = parse_chat_blocks(src);
        if map.len() > 512 {
            map.clear();
        }
        map.insert(src.to_owned(), parsed.clone());
        parsed
    })
}

fn extract_links_cached(
    body: &str,
) -> (
    Option<(String, String, &'static str)>,
    Vec<(String, GitRef)>,
) {
    LINK_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if let Some(cached) = map.get(body) {
            return cached.clone();
        }
        let pair = (extract_cordn_link(body), git::extract_git_links(body));
        if map.len() > 512 {
            map.clear();
        }
        map.insert(body.to_owned(), pair.clone());
        pair
    })
}

/// Renders a full chat message body including multi-line Markdown, clickable `||spoilers||`,
/// inline `:custom_emojis:`, shrunk inline GIFs, stickers, syntax-highlighted `CodeBlock`s,
/// unified diffs (`+added -removed`), Git Commit / NIP-34 / Forge cards and Cordn invite cards.
/// The cards for Nostr events it refers to are [`render_embed_cards`], drawn after it.
#[allow(clippy::too_many_arguments)]
pub fn render_chat_message_content(
    store: &Entity<HushroomStore>,
    ix: usize,
    item_id: &str,
    body: &str,
    inline_emojis: &[(String, Arc<Picture>)],
    revealed_spoilers: &HashSet<(String, usize)>,
    edited: bool,
    p: &HushroomPalette,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let (invite_link, git_links) = extract_links_cached(body);

    // Resolve any `:shortcode:` tokens in `body` to GPU `RenderImage`s from `inline_emojis` or `CordnSnapshot`.
    let mut emoji_images: HashMap<String, Arc<RenderImage>> = HashMap::new();
    let shortcodes = Nip30::extract_shortcodes(body);
    if !shortcodes.is_empty() {
        let s = store.read(cx);
        for sc in &shortcodes {
            if let Some(pic) = inline_emojis
                .iter()
                .find(|(k, _)| k == sc)
                .map(|(_, pic)| pic)
                .or_else(|| {
                    s.app
                        .state
                        .cordn
                        .as_ref()
                        .and_then(|snap| snap.custom_emoji_pictures.get(sc))
                }) && let Some(ri) = s.images.get_picture(pic)
            {
                emoji_images.insert(sc.clone(), ri);
            }
        }
    }

    let mut children: Vec<AnyElement> = Vec::new();
    let mut code_idx = 0usize;

    // Special case 1: Lone sticker message (`:sticker-name:`)
    if let Some(sticker_sc) = Nip30::lone_sticker(body)
        && let Some(ri) = emoji_images.get(sticker_sc)
    {
        children.push(
            div()
                .py_1()
                .flex()
                .items_center()
                .child(
                    img(ri.clone())
                        .id(SharedString::from(format!("sticker-img-{ix}")))
                        .w(px(108.0))
                        .h(px(108.0))
                        .object_fit(gpui::ObjectFit::Contain),
                )
                .into_any_element(),
        );
    } else if is_pure_custom_emoji_row(body, &emoji_images) {
        // Special case 2: 1..=4 custom emojis or shrunk inline GIFs with no surrounding prose
        let mut row = div().py_0p5().flex().flex_wrap().items_center().gap_1p5();
        for (tix, tok) in body.split_whitespace().enumerate() {
            if let Some(sc) = tok.strip_prefix(':').and_then(|s| s.strip_suffix(':'))
                && let Some(ri) = emoji_images.get(sc)
            {
                let sz = if BuiltInPack::is_builtin(sc) {
                    76.0
                } else {
                    42.0
                };
                row = row.child(
                    img(ri.clone())
                        .id(SharedString::from(format!("emoji-row-img-{ix}-{tix}")))
                        .w(px(sz))
                        .h(px(sz))
                        .object_fit(gpui::ObjectFit::Contain),
                );
            }
        }
        children.push(row.into_any_element());
    } else if body.contains("||") {
        let parts: Vec<&str> = body.split("||").collect();
        for (six, part) in parts.iter().enumerate() {
            if part.is_empty() {
                continue;
            }
            if six % 2 == 1 && six + 1 < parts.len() {
                let key = (item_id.to_owned(), six);
                let shown = revealed_spoilers.contains(&key);
                let st_rev = store.clone();
                let key_c = key.clone();
                children.push(
                    div()
                        .id(SharedString::from(format!("spoiler-txt-{ix}-{six}")))
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(if shown { p.raised } else { p.sunken })
                        .border_1()
                        .border_color(p.line)
                        .text_xs()
                        .text_color(if shown { p.text } else { p.muted })
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            st_rev.update(cx, |s, cx| {
                                s.revealed_spoilers.insert(key_c.clone());
                                cx.notify();
                            });
                        })
                        .child(if shown {
                            (*part).to_owned()
                        } else {
                            "SPOILER · Click to reveal".to_owned()
                        })
                        .into_any_element(),
                );
            } else {
                render_blocks_into(
                    &mut children,
                    ix,
                    &mut code_idx,
                    part,
                    &emoji_images,
                    &theme,
                    p,
                );
            }
        }
    } else {
        render_blocks_into(
            &mut children,
            ix,
            &mut code_idx,
            body,
            &emoji_images,
            &theme,
            p,
        );
    }

    if edited {
        children.push(
            div()
                .text_size(px(10.5))
                .text_color(p.faint)
                .child("(edited)")
                .into_any_element(),
        );
    }

    // Git / NIP-34 Cards (1..=3 full cards, 4..=25 consolidated list card matching Staircase)
    if !git_links.is_empty() {
        if git_links.len() > GIT_CARDS_FULL {
            children.push(render_git_list_card(store, ix, &git_links, p));
        } else {
            for (gix, (raw_link, git_ref)) in git_links.iter().enumerate() {
                children.push(render_git_card(store, ix, gix, raw_link, git_ref, p));
            }
        }
    }

    // Cordn Invite Card (`cordn1...`, `https://staircase.chat/...`, `https://cordn.net/...`)
    if let Some((link, card_title, action_label)) = invite_link {
        let st_join = store.clone();
        let link_copy = link.clone();
        children.push(
            div()
                .mt_1p5()
                .max_w(px(420.0))
                .child(
                    Card::compact()
                        .title(card_title)
                        .description(link.clone())
                        .footer(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new(
                                        SharedString::from(format!("inv-card-join-{ix}")),
                                        action_label,
                                    )
                                    .size(ButtonSize::Sm)
                                    .icon(Lucide::ArrowRight)
                                    .on_click(move |_, _, cx| {
                                        st_join.update(cx, |s, cx| {
                                            s.open_cordn_link(&link, cx);
                                        });
                                    }),
                                )
                                .child(
                                    Button::new(
                                        SharedString::from(format!("inv-card-copy-{ix}")),
                                        "Copy Link",
                                    )
                                    .size(ButtonSize::Sm)
                                    .variant(ButtonVariant::Secondary)
                                    .icon(Lucide::Copy)
                                    .on_click(move |_, _, cx| {
                                        copy_with_toast("invite link", link_copy.clone(), cx);
                                    }),
                                ),
                        ),
                )
                .into_any_element(),
        );
    }

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1p5()
        .children(children)
        .into_any_element()
}

fn is_pure_custom_emoji_row(
    body: &str,
    emoji_images: &HashMap<String, Arc<RenderImage>>,
) -> bool {
    if emoji_images.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = body.split_whitespace().collect();
    if tokens.is_empty() || tokens.len() > 4 {
        return false;
    }
    tokens.iter().all(|tok| {
        tok.strip_prefix(':')
            .and_then(|s| s.strip_suffix(':'))
            .is_some_and(|sc| emoji_images.contains_key(sc))
    })
}

/// Byte ranges of bare `http(s)://` URLs in an inline segment. The scan only
/// slices at UTF-8 boundaries: message text can contain characters such as `₿`
/// before an address, and byte-wise scanning must not split them.
fn link_ranges(seg: &str) -> Vec<Range<usize>> {
    let bytes = seg.as_bytes();
    let mut pos = 0usize;
    let mut ranges = Vec::new();
    while pos + 8 < bytes.len() {
        let Some(rest) = seg.get(pos..) else {
            pos += 1;
            continue;
        };
        let is_url_start = (rest.starts_with("https://") || rest.starts_with("http://"))
            && (pos == 0 || !matches!(bytes[pos - 1], b'/' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'(' | b']' | b'='));
        if is_url_start {
            let mut end = pos;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() && bytes[end] != b'<' && bytes[end] != b'>' {
                end += 1;
            }
            // Trim trailing punctuation that is virtually never part of the
            // intended URL when written in prose.
            let mut url_end = end;
            while url_end > pos && matches!(bytes[url_end - 1], b'.' | b',' | b';' | b':' | b'!' | b'?' | b')' | b']' | b'"' | b'\'') {
                url_end -= 1;
            }
            if url_end > pos + 8 {
                ranges.push(pos..url_end);
                pos = end;
                continue;
            }
        }
        pos += 1;
    }
    ranges
}

/// A stretch of an inline segment that leads somewhere.
struct InlineLink {
    range: Range<usize>,
    /// What is drawn in its place.
    shown: String,
    /// The page a click opens.
    opens: String,
    /// What a right click copies.
    copies: String,
}

/// The web addresses in an inline segment, and the Nostr notes, articles and
/// other events it refers to. An address shows as it is. A reference shows
/// short, since the whole of it is a hundred characters that say nothing to a
/// reader; it opens on njump.me, as the Git cards do, and copies whole.
fn inline_links(seg: &str) -> Vec<InlineLink> {
    let mut links: Vec<InlineLink> = link_ranges(seg)
        .into_iter()
        .map(|range| {
            let url = seg[range.clone()].to_owned();
            InlineLink {
                range,
                shown: url.clone(),
                opens: url.clone(),
                copies: url,
            }
        })
        .collect();
    let addresses = links.len();
    for reference in references::find(seg) {
        let inside_an_address = links[..addresses].iter().any(|link| {
            link.range.start < reference.range.end && reference.range.start < link.range.end
        });
        if inside_an_address {
            continue;
        }
        links.push(InlineLink {
            shown: reference.short(),
            opens: format!("https://njump.me/{}", reference.token),
            copies: seg[reference.range.clone()].to_owned(),
            range: reference.range,
        });
    }
    links.sort_by_key(|link| link.range.start);
    links
}

/// The longest run of characters one wrap token keeps before it is split, so
/// flex-wrap can move the rest of it onto the next line. Long unbroken tokens
/// (URLs, pasted keys) would otherwise overflow the message column no matter
/// how narrow the window is; ordinary words are far shorter than this.
const WORD_WRAP_CHARS: usize = 24;

/// Byte ranges of wrap tokens in `plain`: every word carries the whitespace
/// run after it, so the tokens flow in a zero-gap flex-wrap row with natural
/// spacing, and the row can break lines at the same places a typesetter would.
fn wrap_token_ranges(plain: &str) -> Vec<Range<usize>> {
    let mut tokens = Vec::new();
    let mut start = 0usize;
    let mut trailing_ws = false;
    for (index, ch) in plain.char_indices() {
        if ch.is_whitespace() {
            trailing_ws = true;
        } else {
            if trailing_ws {
                tokens.push(start..index);
                start = index;
            }
            trailing_ws = false;
        }
    }
    if start < plain.len() {
        tokens.push(start..plain.len());
    }
    tokens
}

/// One piece of inline markdown as a [`StyledText`] element, carrying the
/// highlight spans of the whole line that intersect its byte range, rebased
/// to the piece.
fn styled_text_piece(
    plain: &str,
    highlights: &[(Range<usize>, HighlightStyle)],
    start: usize,
    end: usize,
) -> AnyElement {
    let piece = &plain[start..end];
    let spans: Vec<(Range<usize>, HighlightStyle)> = highlights
        .iter()
        .filter_map(|(range, style)| {
            let from = range.start.max(start);
            let to = range.end.min(end);
            (from < to).then(|| (from - start..to - start, style.clone()))
        })
        .collect();
    let styled = StyledText::new(SharedString::from(piece.to_owned()));
    if spans.is_empty() {
        styled.into_any_element()
    } else {
        styled.with_highlights(spans).into_any_element()
    }
}

/// Pushes inline markdown text into `out` as word-level elements for a
/// zero-gap flex-wrap row. Unlike one large text element, words are laid out
/// as flex items, so the row wraps them once the window narrows even where
/// text measurement alone wouldn't; words longer than [`WORD_WRAP_CHARS`]
/// split so unbroken strings can't overflow either.
fn push_word_elements(text: &str, theme: &Theme, italic: bool, out: &mut Vec<AnyElement>) {
    let (plain, highlights) =
        parse_inline_markdown_spans(text, InlineMarkdownPalette::from_theme(theme, italic));
    for range in wrap_token_ranges(&plain) {
        let token = &plain[range.clone()];
        let mut piece_start = range.start;
        let mut chars = 0usize;
        for (offset, _) in token.char_indices() {
            if chars == WORD_WRAP_CHARS {
                out.push(styled_text_piece(
                    &plain,
                    &highlights,
                    piece_start,
                    range.start + offset,
                ));
                piece_start = range.start + offset;
                chars = 0;
            }
            chars += 1;
        }
        out.push(styled_text_piece(&plain, &highlights, piece_start, range.end));
    }
}

/// Renders an inline text segment, splitting bare `http(s)://` URLs out into
/// interactive spans: left-click opens the link in the system browser,
/// right-click copies it. Non-URL parts flow through the usual inline-markdown
/// styling, so formatting composes with linkification.
fn render_segment_with_links(
    seg: &str,
    theme: &Theme,
    italic: bool,
    out: &mut Vec<AnyElement>,
) {
    let links = inline_links(seg);
    if links.is_empty() {
        push_word_elements(seg, theme, italic, out);
        return;
    }
    let mut text_start = 0usize;
    for InlineLink {
        range,
        shown: url,
        opens,
        copies,
    } in links
    {
        if range.start > text_start {
            let head = &seg[text_start..range.start];
            if !head.is_empty() {
                push_word_elements(head, theme, italic, out);
            }
        }
        // A long URL splits into pieces of its own so the wrap row can break
        // inside it; every piece opens or copies the whole address.
        let mut chunks: Vec<(usize, &str)> = Vec::new();
        let mut piece_start = 0usize;
        let mut chars = 0usize;
        for (offset, _) in url.char_indices() {
            if chars == WORD_WRAP_CHARS {
                chunks.push((piece_start, &url[piece_start..offset]));
                piece_start = offset;
                chars = 0;
            }
            chars += 1;
        }
        chunks.push((piece_start, &url[piece_start..]));
        for (chunk_index, (piece_start, piece)) in chunks.into_iter().enumerate() {
            let url_open = opens.clone();
            let url_copy = copies.clone();
            out.push(
                div()
                    .id(SharedString::from(format!(
                        "link-{}-{}-{}",
                        range.start + piece_start,
                        range.end,
                        chunk_index
                    )))
                    .text_color(theme.primary)
                    .cursor_pointer()
                    .child(piece.to_owned())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        crate::ui::browser::open(&url_open);
                    })
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        copy_with_toast("link", url_copy.clone(), cx);
                    })
                    .into_any_element(),
            );
        }
        text_start = range.end;
    }
    if text_start < seg.len() {
        let tail = &seg[text_start..];
        if !tail.is_empty() {
            push_word_elements(tail, theme, italic, out);
        }
    }
}

fn render_inline_line_with_emojis(
    line: &str,
    emoji_images: &HashMap<String, Arc<RenderImage>>,
    theme: &Theme,
    italic: bool,
    msg_ix: usize,
    line_ix: usize,
) -> Vec<AnyElement> {
    if emoji_images.is_empty() || !line.contains(':') {
        let mut parts = Vec::new();
        render_segment_with_links(line, theme, italic, &mut parts);
        return parts;
    }
    let mut parts: Vec<AnyElement> = Vec::new();
    let mut text_start = 0usize;
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut matched_any = false;
    let mut emoji_ix = 0usize;

    while i < bytes.len() {
        if bytes[i] == b':'
            && let Some(rel_end) = line[i + 1..].find(':')
        {
            let end = i + 1 + rel_end;
            let sc = &line[i + 1..end];
            if !sc.is_empty()
                && let Some(ri) = emoji_images.get(sc)
            {
                matched_any = true;
                if i > text_start {
                    let seg = &line[text_start..i];
                    if !seg.is_empty() {
                        render_segment_with_links(seg, theme, italic, &mut parts);
                    }
                }
                parts.push(
                    img(ri.clone())
                        .id(SharedString::from(format!(
                            "inline-emoji-img-{msg_ix}-{line_ix}-{emoji_ix}"
                        )))
                        .w(px(22.0))
                        .h(px(22.0))
                        .object_fit(gpui::ObjectFit::Contain)
                        .into_any_element(),
                );
                emoji_ix += 1;
                i = end + 1;
                text_start = i;
                continue;
            }
        }
        i += 1;
    }

    if !matched_any {
        let mut parts = Vec::new();
        render_segment_with_links(line, theme, italic, &mut parts);
        return parts;
    }
    if text_start < line.len() {
        let tail = &line[text_start..];
        if !tail.is_empty() {
            render_segment_with_links(tail, theme, italic, &mut parts);
        }
    }
    parts
}

fn render_blocks_into(
    out: &mut Vec<AnyElement>,
    msg_ix: usize,
    code_idx: &mut usize,
    markdown: &str,
    emoji_images: &HashMap<String, Arc<RenderImage>>,
    theme: &Theme,
    p: &HushroomPalette,
) {
    let blocks = parse_chat_blocks_cached(markdown);
    let base_fg = theme.foreground;
    let mut inline_line_ix = 0usize;

    for block in blocks {
        match block {
            ChatBlock::Heading { level, text } => {
                out.push(render_heading_block(level, &text, theme));
            }
            ChatBlock::Paragraph(lines) => {
                // Render each `\n`-separated line as its own row so Shift+Enter line breaks
                // are always preserved visually!
                let mut para_col = div().w_full().min_w_0().flex().flex_col().gap_0p5();
                for line in lines {
                    let line_ix = inline_line_ix;
                    inline_line_ix += 1;
                    para_col = para_col.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .text_sm()
                            .line_height(px(21.0))
                            .text_color(base_fg)
                            .children(render_inline_line_with_emojis(
                                &line,
                                emoji_images,
                                theme,
                                false,
                                msg_ix,
                                line_ix,
                            )),
                    );
                }
                out.push(para_col.into_any_element());
            }
            ChatBlock::Callout { kind, lines } => {
                out.push(render_callout_block(kind, &lines, theme));
            }
            ChatBlock::Blockquote(lines) => {
                let mut bq_col = div().flex_1().min_w_0().flex().flex_col().gap_0p5();
                for line in lines {
                    let line_ix = inline_line_ix;
                    inline_line_ix += 1;
                    bq_col = bq_col.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .text_sm()
                            .line_height(px(20.0))
                            .text_color(theme.muted_foreground)
                            .children(render_inline_line_with_emojis(
                                &line,
                                emoji_images,
                                theme,
                                true,
                                msg_ix,
                                line_ix,
                            )),
                    );
                }
                let bq = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_stretch()
                    .gap_2p5()
                    .py_0p5()
                    .child(
                        div()
                            .w(px(3.0))
                            .flex_shrink_0()
                            .rounded(theme.radius_full())
                            .bg(p.accent.opacity(0.75)),
                    )
                    .child(bq_col);
                out.push(bq.into_any_element());
            }
            ChatBlock::Code {
                lang,
                filename,
                source,
                is_diff,
            } => {
                let cix = *code_idx;
                *code_idx += 1;
                out.push(render_chat_code_or_diff_block(
                    msg_ix,
                    cix,
                    &lang,
                    filename.as_deref(),
                    &source,
                    is_diff,
                ));
            }
            ChatBlock::CommitHeader(hdr) => {
                let cix = *code_idx;
                *code_idx += 1;
                out.push(render_commit_header_card(msg_ix, cix, &hdr, p));
            }
            ChatBlock::Table { headers, rows } => {
                out.push(render_table_block(&headers, &rows, theme));
            }
            ChatBlock::List(items) => {
                out.push(render_list_block(items, base_fg, theme));
            }
            ChatBlock::Rule => {
                out.push(Separator::horizontal().into_any_element());
            }
        }
    }
}

fn render_heading_block(level: u8, text: &str, theme: &Theme) -> AnyElement {
    let mut parts = Vec::new();
    push_word_elements(text, theme, false, &mut parts);
    match level {
        1 => div()
            .w_full()
            .min_w_0()
            .pt_1()
            .flex()
            .flex_wrap()
            .items_center()
            .text_lg()
            .font_weight(FontWeight::BOLD)
            .text_color(theme.foreground)
            .children(parts)
            .into_any_element(),
        2 => div()
            .w_full()
            .min_w_0()
            .pt_1()
            .pb_0p5()
            .border_b_1()
            .border_color(theme.border.opacity(0.6))
            .flex()
            .flex_wrap()
            .items_center()
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .children(parts)
            .into_any_element(),
        _ => div()
            .w_full()
            .min_w_0()
            .pt_0p5()
            .flex()
            .flex_wrap()
            .items_center()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .children(parts)
            .into_any_element(),
    }
}

fn render_callout_block(kind: String, lines: &[String], theme: &Theme) -> AnyElement {
    let (accent, bg_tone, icon) = match kind.as_str() {
        "IMPORTANT" => (theme.primary, theme.primary.opacity(0.08), Lucide::Sparkles),
        "TIP" => (
            theme.status_success(),
            theme.status_success_surface(),
            Lucide::CheckCircle2,
        ),
        "WARNING" => (
            theme.status_warning(),
            theme.status_warning_surface(),
            Lucide::AlertTriangle,
        ),
        "CAUTION" => (
            theme.destructive,
            theme.destructive.opacity(0.08),
            Lucide::Shield,
        ),
        _ => (theme.ring, theme.surface_sunken(), Lucide::Info),
    };
    let mut lines_col = div().w_full().min_w_0().flex().flex_col().gap_0p5();
    for line in lines {
        let mut parts = Vec::new();
        push_word_elements(line, theme, false, &mut parts);
        lines_col = lines_col.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .text_xs()
                .line_height(px(18.0))
                .text_color(theme.foreground)
                .children(parts),
        );
    }
    div()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2()
        .rounded(theme.radius_md())
        .bg(bg_tone)
        .flex()
        .items_stretch()
        .gap_3()
        .child(
            div()
                .w(px(3.0))
                .flex_shrink_0()
                .rounded(theme.radius_full())
                .bg(accent),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(Icon::new(icon).size(px(12.0)).color(accent))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent)
                                .child(kind),
                        ),
                )
                .child(lines_col),
        )
        .into_any_element()
}

fn render_chat_code_or_diff_block(
    msg_ix: usize,
    code_ix: usize,
    lang: &str,
    filename: Option<&str>,
    source: &str,
    is_diff: bool,
) -> AnyElement {
    let trimmed_buf = source.trim_end_matches(['\r', '\n']);
    let tag = lang.trim();

    let (effective_source, detected_file) = if is_diff {
        let (norm, file, _add, _rem) = normalize_unified_diff(trimmed_buf);
        (norm, file)
    } else {
        (trimmed_buf.to_string(), None)
    };

    let base_tag = tag.strip_suffix(":diff").unwrap_or(tag);
    let syn = if let Some(f) = filename.or(detected_file.as_deref())
        && let Some(ext) = f.rsplit('.').next()
        && let Some(mapped) = SyntaxLang::from_fence_tag(ext)
    {
        mapped
    } else if !base_tag.is_empty()
        && !matches!(base_tag.to_ascii_lowercase().as_str(), "diff" | "patch" | "git")
        && let Some(mapped) = SyntaxLang::from_fence_tag(base_tag)
    {
        mapped
    } else {
        SyntaxLang::detect(&effective_source)
    };

    let title: SharedString = if let Some(f) = filename {
        if is_diff {
            format!("diff · {f}").into()
        } else {
            f.to_string().into()
        }
    } else if let Some(df) = detected_file {
        format!("diff · {df}").into()
    } else if is_diff {
        "Unified Diff".into()
    } else if !tag.is_empty() {
        tag.to_string().into()
    } else {
        syn.label().into()
    };

    let cid = SharedString::from(format!("msg-code-{msg_ix}-{code_ix}"));
    CodeBlock::new(cid, effective_source)
        .lang(syn)
        .filename(title)
        .unified_diff(is_diff)
        .compact(true)
        .into_any_element()
}

fn render_commit_header_card(
    msg_ix: usize,
    code_ix: usize,
    hdr: &ParsedCommitHeader,
    p: &HushroomPalette,
) -> AnyElement {
    let short_sha = if hdr.sha.len() > 8 {
        hdr.sha[..8].to_string()
    } else {
        hdr.sha.clone()
    };
    let full_sha = hdr.sha.clone();
    let meta = match (&hdr.author, &hdr.date) {
        (Some(a), Some(d)) => Some(format!("{a} · {d}")),
        (Some(a), None) => Some(a.clone()),
        (None, Some(d)) => Some(d.clone()),
        (None, None) => None,
    };

    div()
        .w_full()
        .max_w(px(560.0))
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            Icon::new(Lucide::GitCommitHorizontal)
                                .size(px(15.0))
                                .color(p.accent),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.accent)
                                .child("Git Commit"),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(p.sunken)
                                .border_1()
                                .border_color(p.line)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(short_sha),
                        ),
                )
                .child(
                    Button::new(
                        SharedString::from(format!("commit-copy-{msg_ix}-{code_ix}")),
                        "Copy SHA",
                    )
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Ghost)
                    .icon(Lucide::Copy)
                    .on_click(move |_, _, cx| {
                        copy_with_toast("commit SHA", full_sha.clone(), cx);
                    }),
                ),
        )
        .when_some(hdr.subject.clone(), |d, subj| {
            d.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(subj),
            )
        })
        .when_some(meta, |d, m| {
            d.child(div().text_size(px(11.0)).text_color(p.muted).child(m))
        })
        .into_any_element()
}

fn git_ref_icon(git_ref: &GitRef) -> Lucide {
    match &git_ref.kind {
        GitLinkKind::Repository => Lucide::GitBranch,
        GitLinkKind::Issue { .. } => Lucide::CircleDot,
        GitLinkKind::PullRequest { .. } => Lucide::GitPullRequest,
        GitLinkKind::Commit { .. } => Lucide::GitCommitHorizontal,
        GitLinkKind::Compare { .. } => Lucide::MessageSquareDiff,
    }
}

fn render_git_status_pill(status: GitStatus, is_pr: bool, p: &HushroomPalette) -> AnyElement {
    let (bg, fg) = match status {
        GitStatus::Open => (p.accent_soft, p.accent),
        GitStatus::Resolved => (p.live.opacity(0.16), p.live),
        GitStatus::Closed | GitStatus::Draft => (p.sunken, p.muted),
    };
    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(bg)
        .flex()
        .items_center()
        .gap_1()
        .child(div().size(px(6.0)).rounded_full().bg(fg))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child(status.label(is_pr)),
        )
        .into_any_element()
}

fn render_git_card(
    store: &Entity<HushroomStore>,
    msg_ix: usize,
    git_ix: usize,
    raw_link: &str,
    git_ref: &GitRef,
    p: &HushroomPalette,
) -> AnyElement {
    let icon = git_ref_icon(git_ref);
    let repo_label = git_ref.repo_display();
    let headline = match (&git_ref.kind, git_ref.short_ref()) {
        (GitLinkKind::Repository, _) => format!("Repository · {repo_label}"),
        (_, Some(short)) => format!("{} {short} · {repo_label}", git_ref.kind_word()),
        (_, None) => format!("{} · {repo_label}", git_ref.kind_word()),
    };

    let subtitle = if git_ref.is_nostr {
        if git_ref.relays.is_empty() {
            format!("NIP-34 {} on {}", git_ref.kind_word(), git_ref.host)
        } else {
            let relays_str = git_ref
                .relays
                .iter()
                .map(|r| r.trim_start_matches("wss://").trim_start_matches("ws://"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("NIP-34 · {relays_str}")
        }
    } else {
        format!("{} · {}", git_ref.host, git_ref.url)
    };

    let open_url = git_ref.url.clone();
    let copy_url = raw_link.to_owned();
    let st_open = store.clone();

    div()
        .id(SharedString::from(format!("git-card-{msg_ix}-{git_ix}")))
        .mt_1()
        .max_w(px(460.0))
        .p_3()
        .rounded_lg()
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(Icon::new(icon).size(px(16.0)).color(p.accent))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .truncate()
                                .child(headline),
                        ),
                )
                .when_some(git_ref.status, |d, st| {
                    d.child(render_git_status_pill(st, git_ref.is_pr(), p))
                }),
        )
        .child(
            div()
                .w_full()
                .text_size(px(11.0))
                .text_color(p.muted)
                .truncate()
                .child(subtitle),
        )
        .child(
            div()
                .pt_0p5()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new(
                        SharedString::from(format!("git-open-{msg_ix}-{git_ix}")),
                        format!("Open {}", git_ref.kind_word()),
                    )
                    .size(ButtonSize::Xs)
                    .icon(Lucide::ExternalLink)
                    .on_click(move |_, _, cx| {
                        let _ = st_open;
                        let _ = cx;
                        crate::ui::browser::open(&open_url);
                    }),
                )
                .child(
                    Button::new(
                        SharedString::from(format!("git-copy-{msg_ix}-{git_ix}")),
                        "Copy Link",
                    )
                    .size(ButtonSize::Xs)
                    .variant(ButtonVariant::Secondary)
                    .icon(Lucide::Copy)
                    .on_click(move |_, _, cx| {
                        copy_with_toast("Git link", copy_url.clone(), cx);
                    }),
                ),
        )
        .into_any_element()
}

fn render_git_list_card(
    store: &Entity<HushroomStore>,
    msg_ix: usize,
    refs: &[(String, GitRef)],
    p: &HushroomPalette,
) -> AnyElement {
    let rows: Vec<AnyElement> = refs
        .iter()
        .enumerate()
        .map(|(rix, (raw_link, git_ref))| {
            let icon = git_ref_icon(git_ref);
            let repo_label = git_ref.repo_display();
            let title = match git_ref.short_ref() {
                Some(short) => format!("{} {short} · {repo_label}", git_ref.kind_word()),
                None => format!("{} · {repo_label}", git_ref.kind_word()),
            };
            let st_open = store.clone();
            let open_url = git_ref.url.clone();
            let copy_url = raw_link.clone();
            div()
                .id(SharedString::from(format!("git-list-row-{msg_ix}-{rix}")))
                .w_full()
                .px_3()
                .py_1p5()
                .when(rix > 0, |d| d.border_t_1().border_color(p.line))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let _ = st_open;
                    crate::ui::browser::open(&open_url);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(Icon::new(icon).size(px(14.0)).color(p.accent))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .truncate()
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when_some(git_ref.status, |d, st| {
                            d.child(render_git_status_pill(st, git_ref.is_pr(), p))
                        })
                        .child(
                            Button::new(
                                SharedString::from(format!("git-lcopy-{msg_ix}-{rix}")),
                                "",
                            )
                            .size(ButtonSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .icon(Lucide::Copy)
                            .on_click(move |_, _, cx| {
                                copy_with_toast("Git link", copy_url.clone(), cx);
                            }),
                        ),
                )
                .into_any_element()
        })
        .collect();

    div()
        .id(SharedString::from(format!("git-list-card-{msg_ix}")))
        .mt_1()
        .max_w(px(460.0))
        .rounded_lg()
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
        .flex()
        .flex_col()
        .children(rows)
        .into_any_element()
}

/// A message's cards for the Nostr events it refers to. `media` holds the
/// pictures and videos placed in a card, each with its card's index, already
/// drawn as the message's attachments are.
pub fn render_embed_cards(
    msg_ix: usize,
    embeds: &[Embed],
    media: Vec<(usize, AnyElement)>,
    p: &HushroomPalette,
) -> Vec<AnyElement> {
    let mut by_card: Vec<Vec<AnyElement>> = embeds.iter().map(|_| Vec::new()).collect();
    for (card, shown) in media {
        if let Some(of_card) = by_card.get_mut(card) {
            of_card.push(shown);
        }
    }
    embeds
        .iter()
        .zip(by_card)
        .enumerate()
        .map(|(emb_ix, (emb, media))| render_embed_card(msg_ix, emb_ix, emb, media, p))
        .collect()
}

fn render_embed_card(
    msg_ix: usize,
    emb_ix: usize,
    emb: &Embed,
    media: Vec<AnyElement>,
    p: &HushroomPalette,
) -> AnyElement {
    let header_label = if !emb.provider.is_empty() && !emb.author.is_empty() {
        format!("{} · {}", emb.provider, emb.author)
    } else if !emb.author.is_empty() {
        emb.author.clone()
    } else if !emb.provider.is_empty() {
        emb.provider.clone()
    } else {
        "Referenced Note".to_owned()
    };

    // A card that leads somewhere opens it on a click and copies it on a
    // right click, as a link in the text does.
    let leads_to = (!emb.url.is_empty()).then(|| emb.url.clone());
    div()
        .id(SharedString::from(format!("msg-embed-{msg_ix}-{emb_ix}")))
        .mt_1()
        .max_w(px(460.0))
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(p.panel)
        .border_1()
        .border_color(p.line)
        .flex()
        .flex_col()
        .gap_1()
        .when_some(leads_to, |card, url| {
            let (open, copy) = (url.clone(), url);
            let accent = p.accent;
            card.cursor_pointer()
                .hover(move |style| style.border_color(accent))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    crate::ui::browser::open(&open);
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    copy_with_toast("link", copy.clone(), cx);
                })
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(header_label),
                )
                .when(!emb.footer.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(p.faint)
                            .child(emb.footer.clone()),
                    )
                }),
        )
        .when(!emb.title.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(emb.title.clone()),
            )
        })
        .when(!emb.description.is_empty(), |d| {
            d.child(
                div()
                    .text_xs()
                    .line_height(px(18.0))
                    .text_color(p.secondary)
                    .child(emb.description.clone()),
            )
        })
        .children(media)
        .into_any_element()
}

fn render_table_block(headers: &[String], rows: &[Vec<String>], theme: &Theme) -> AnyElement {
    let mut hdr = div()
        .w_full()
        .min_w_0()
        .px_3()
        .py_1p5()
        .bg(theme.surface_sunken())
        .border_b_1()
        .border_color(theme.border)
        .flex()
        .items_center()
        .gap_3();
    for h in headers {
        hdr = hdr.child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(styled_inline_markdown(h, theme, false)),
        );
    }
    let mut tbl = div()
        .w_full()
        .min_w_0()
        .rounded(theme.radius_md())
        .border_1()
        .border_color(theme.border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(hdr);
    for (ri, r) in rows.iter().enumerate() {
        let mut r_div = div()
            .w_full()
            .min_w_0()
            .px_3()
            .py_1p5()
            .when(ri + 1 < rows.len(), |d| {
                d.border_b_1().border_color(theme.border.opacity(0.5))
            })
            .flex()
            .items_start()
            .gap_3();
        for cell in r {
            r_div = r_div.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .line_height(px(17.0))
                    .text_color(theme.foreground)
                    .child(styled_inline_markdown(cell, theme, false)),
            );
        }
        tbl = tbl.child(r_div);
    }
    tbl.into_any_element()
}

fn render_list_block(
    items: Vec<(MarkdownListKind, String)>,
    base_fg: Hsla,
    theme: &Theme,
) -> AnyElement {
    let mut list = div().w_full().min_w_0().flex().flex_col().gap_1();
    for (kind, item_text) in items {
        let marker: AnyElement = match kind {
            MarkdownListKind::Bullet => div()
                .mt(px(8.0))
                .size(px(4.5))
                .flex_shrink_0()
                .rounded(theme.radius_full())
                .bg(theme.primary.opacity(0.85))
                .into_any_element(),
            MarkdownListKind::Numbered(n) => div()
                .min_w(px(16.0))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(format!("{n}."))
                .into_any_element(),
            MarkdownListKind::Task(done) => div()
                .mt(px(3.0))
                .flex_shrink_0()
                .child(
                    Icon::new(if done {
                        Lucide::CheckSquare
                    } else {
                        Lucide::Square
                    })
                    .size(px(13.0))
                    .color(if done {
                        theme.status_success()
                    } else {
                        theme.muted_foreground
                    }),
                )
                .into_any_element(),
        };
        let mut item_parts = Vec::new();
        push_word_elements(&item_text, theme, false, &mut item_parts);
        let text_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .text_sm()
            .line_height(px(21.0))
            .text_color(base_fg)
            .children(item_parts);
        list = list.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap_2()
                .child(marker)
                .child(text_col),
        );
    }
    list.into_any_element()
}

/// Extracts an embedded Cordn invite link (`cordn1...`, `https://staircase.chat/...`, `https://cordn.net/...`),
/// including links wrapped in backticks or sentence punctuation.
pub fn extract_cordn_link(body: &str) -> Option<(String, String, &'static str)> {
    for token in body.split_whitespace() {
        let clean = git::trim_token(token);
        let lower = clean.to_ascii_lowercase();
        let looks_like_cordn = lower.starts_with("cordn1")
            || lower.starts_with("staircase:")
            || lower.starts_with("nostr:cordn1")
            || lower.starts_with("https://staircase.chat/")
            || lower.starts_with("https://www.staircase.chat/")
            || lower.starts_with("https://cordn.net/")
            || lower.starts_with("https://www.cordn.net/")
            || lower.starts_with("https://cordn.relay.tools/");
        if !looks_like_cordn {
            continue;
        }
        if let Some(parsed) = links::parse(clean).link {
            let (title, action) = match parsed {
                CordnLink::Group { metadata, .. } => {
                    let title = match metadata.and_then(|m| m.name).filter(|n| !n.is_empty()) {
                        Some(name) => format!("Cordn Group Invite · #{name}"),
                        None => "Cordn Group Invite".to_owned(),
                    };
                    (title, "Join Group")
                }
                CordnLink::Coordinator { label, .. } => {
                    let title = match label.filter(|l| !l.is_empty()) {
                        Some(l) => format!("Cordn Coordinator Invite · {l}"),
                        None => "Cordn Coordinator Invite".to_owned(),
                    };
                    (title, "Add Coordinator")
                }
                CordnLink::Profile { .. } => ("Cordn Profile Invite".to_owned(), "Start DM"),
                _ => ("Cordn Link".to_owned(), "Open Link"),
            };
            return Some((clean.to_owned(), title, action));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{WORD_WRAP_CHARS, inline_links, link_ranges, references, wrap_token_ranges};

    fn tokens(text: &str) -> Vec<String> {
        wrap_token_ranges(text)
            .into_iter()
            .map(|range| text[range].to_owned())
            .collect()
    }

    #[test]
    fn wrap_tokens_keep_words_with_their_trailing_whitespace() {
        assert_eq!(tokens("hello wide world"), ["hello ", "wide ", "world"]);
        assert_eq!(tokens("  spaced   out "), ["  ", "spaced   ", "out "]);
        assert_eq!(tokens("one"), ["one"]);
        assert!(tokens("").is_empty());
    }

    #[test]
    fn wrap_tokens_cover_the_whole_line_without_loss() {
        for text in [
            "a  b\t c\n",
            "₿ unicode ₇ text",
            "https://example.com/some/long/path then words",
        ] {
            let joined: String = tokens(text).concat();
            assert_eq!(joined, text);
        }
    }

    #[test]
    fn long_unbroken_tokens_split_into_wrap_pieces() {
        // The chunking in `push_word_elements` and `render_segment_with_links`
        // uses this constant: a token longer than it must not survive whole,
        // or it would overflow a narrow window instead of wrapping.
        let long = "x".repeat(WORD_WRAP_CHARS * 2 + 5);
        let ranges = wrap_token_ranges(&long);
        assert_eq!(ranges.len(), 1, "one unbroken token");
        assert!(
            ranges[0].len() > WORD_WRAP_CHARS,
            "the tokenizer leaves splitting to the renderer, which chunks at WORD_WRAP_CHARS"
        );
        assert_eq!(WORD_WRAP_CHARS, 24);
    }

    fn urls(text: &str) -> Vec<String> {
        link_ranges(text)
            .into_iter()
            .map(|range| text[range].to_owned())
            .collect()
    }

    #[test]
    fn link_scanning_respects_utf8_boundaries() {
        let text = "₿ chat https://example.com/₿?x=1.";
        assert_eq!(urls(text), ["https://example.com/₿?x=1"]);
    }

    #[test]
    fn markdown_link_destinations_are_not_bare_urls() {
        assert!(urls("[site](https://example.com)").is_empty());
        assert_eq!(urls("see https://example.com."), ["https://example.com"]);
    }

    /// `note1…` for the event whose id is all `11`.
    const NOTE: &str = "note1zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygsglnzgl";

    #[test]
    fn a_reference_in_the_text_shows_short_opens_on_the_web_and_copies_whole() {
        assert_eq!(references::find(NOTE).len(), 1, "the test's note decodes");
        let seg = format!("read nostr:{NOTE} and https://example.com/a?b=c, ok");
        let links = inline_links(&seg);
        assert_eq!(links.len(), 2);

        let reference = &links[0];
        assert_eq!(&seg[reference.range.clone()], format!("nostr:{NOTE}"));
        assert_eq!(reference.shown, "note1…gsglnzgl");
        assert_eq!(reference.opens, format!("https://njump.me/{NOTE}"));
        assert_eq!(reference.copies, format!("nostr:{NOTE}"));

        let address = &links[1];
        assert_eq!(address.shown, "https://example.com/a?b=c");
        assert_eq!(address.opens, address.shown);
        assert_eq!(address.copies, address.shown);
    }

    #[test]
    fn a_reference_inside_a_web_address_is_part_of_the_address() {
        let seg = format!("https://njump.me/{NOTE} {NOTE}");
        let links = inline_links(&seg);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].shown, format!("https://njump.me/{NOTE}"));
        assert_eq!(links[1].copies, NOTE);
        assert!(inline_links("nothing to see, note1 or otherwise").is_empty());
    }
}
