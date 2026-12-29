use crate::{Candidate, Document, Kind, Record};
use roxmltree::Node;
use std::fmt::Write as _;
use url::Url;

const MAX_NODES: usize = 300_000;
const MAX_DEPTH: usize = 48;
const MAX_MARKDOWN: usize = 16 * 1024 * 1024;
const MAX_TABLES: usize = 128;
const MAX_TABLE_ROWS: usize = 512;
const MAX_TABLE_COLS: usize = 128;
const MAX_TABLE_CELLS: usize = 8_192;
const MAX_LINKS: usize = 256;
const MAX_URL: usize = 4096;
const MAX_TITLE: usize = 4096;
const MIN_BODY_CHARS: usize = 150;

const DC: &str = "http://purl.org/dc/elements/1.1/";
const XLINK: &str = "http://www.w3.org/1999/xlink";

/// Parse an Elsevier full-text envelope or an Elsevier namespaced article.
/// XML parsing and envelope selection happen in `jats`; this function only
/// consumes the already bounded tree and never fetches referenced media.
pub(crate) fn parse<'a, 'input>(
    root: Node<'a, 'input>,
    record: &Record,
    base: &str,
) -> Result<Document, String> {
    validate_tree(root)?;
    if !is_elsevier_root(root) {
        return Err("XML is not an Elsevier article".into());
    }
    if has_denial_text(root) {
        return Err("full-text denial or access stub".into());
    }

    let article = if local(root) == "article" {
        root
    } else {
        root.descendants()
            .find(|node| node.is_element() && local(*node) == "article")
            .ok_or("Elsevier envelope has no article")?
    };
    if !is_elsevier_article(article) {
        return Err("XML is not an Elsevier article".into());
    }
    let body = direct_child(article, "body").ok_or("Elsevier XML has no full-text body")?;
    if descendants(body).any(|node| local(node) == "rawtext") {
        return Err("Elsevier XML contains raw text instead of structured full text".into());
    }

    let declared_doi = declared_doi(root, article)?;
    if let (Some(expected), Some(actual)) = (record.doi.as_deref(), declared_doi.as_deref()) {
        if !same_doi(expected, actual) {
            return Err("XML declares a different article DOI".into());
        }
    }

    let title_node = root
        .descendants()
        .find(|node| {
            node.is_element() && node.tag_name().namespace() == Some(DC) && local(*node) == "title"
        })
        .or_else(|| {
            article.descendants().find(|node| {
                node.is_element()
                    && local(*node) == "title"
                    && node.ancestors().any(|a| local(a) == "head")
            })
        });
    let title_text = title_node.map(raw_text).map(|value| clean(&value));
    let title = title_text
        .clone()
        .filter(|value| !value.is_empty() && value.len() <= MAX_TITLE);

    let mut floats = collect_floats(root);
    let mut document = Document {
        title: title.clone(),
        ..Document::default()
    };
    collect_links(body, base, &mut document);

    let mut markdown = String::new();
    if let Some(title_node) = title_node {
        let title_md = inline(title_node, &[]);
        if !title_md.is_empty() {
            push(&mut markdown, &format!("# {title_md}\n\n"))?;
        }
    } else if let Some(title) = title.as_deref() {
        push(&mut markdown, &format!("# {}\n\n", safe_text(title)))?;
    }

    walk_children(body, &mut markdown, &mut document, base, &mut floats, 2)?;
    for index in 0..floats.len() {
        if !floats[index].emitted {
            let node = floats[index].node;
            floats[index].emitted = true;
            emit_node(node, &mut markdown, &mut document, base, &mut floats, 2)?;
        }
    }

    let body_chars = clean(&raw_text(body)).chars().count();
    let has_content = descendants(body).any(|node| {
        matches!(
            local(node),
            "para" | "simple-para" | "note-para" | "section" | "table" | "figure"
        )
    });
    if !has_content || body_chars < MIN_BODY_CHARS || markdown.trim().len() < MIN_BODY_CHARS {
        return Err("Elsevier XML contains an abstract-only or empty article".into());
    }
    document.markdown = markdown.trim().to_string();
    Ok(document)
}

#[derive(Clone, Copy)]
struct Float<'a, 'input> {
    node: Node<'a, 'input>,
    id: Option<&'a str>,
    emitted: bool,
}

fn collect_floats<'a, 'input>(root: Node<'a, 'input>) -> Vec<Float<'a, 'input>> {
    root.descendants()
        .filter(|node| node.is_element() && matches!(local(*node), "floats" | "floats-group"))
        .flat_map(|container| container.children().filter(|node| node.is_element()))
        .take(MAX_TABLES * 4)
        .map(|node| Float {
            node,
            id: node.attribute("id"),
            emitted: false,
        })
        .collect()
}

fn walk_children<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    document: &mut Document,
    base: &str,
    floats: &mut Vec<Float<'a, 'input>>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("XML nesting is too deep".into());
    }
    for child_node in node.children().filter(|node| node.is_element()) {
        emit_node(child_node, markdown, document, base, floats, depth)?;
    }
    Ok(())
}

fn emit_node<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    document: &mut Document,
    base: &str,
    floats: &mut Vec<Float<'a, 'input>>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("XML nesting is too deep".into());
    }
    match local(node) {
        "bibliography" | "ref-list" | "references" | "rawtext" | "abstract" => return Ok(()),
        "sections" | "body" | "tail" | "originalText" | "doc" | "serial-item" => {
            walk_children(node, markdown, document, base, floats, depth)?;
        }
        "section" => {
            if let Some(title) = direct_child(node, "section-title") {
                let heading = inline(title, &[]);
                if !heading.is_empty() {
                    push(
                        markdown,
                        &format!("\n{} {}\n\n", "#".repeat(depth.min(6)), heading),
                    )?;
                }
            }
            walk_children(node, markdown, document, base, floats, depth + 1)?;
        }
        "acknowledgment" | "acknowledgments" => {
            let heading = direct_child(node, "section-title")
                .map(|title| inline(title, &[]))
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "Acknowledgments".into());
            push(markdown, &format!("\n## {}\n\n", safe_text(&heading)))?;
            walk_children(node, markdown, document, base, floats, depth + 1)?;
        }
        "para" | "simple-para" | "note-para" => {
            let value = inline(
                node,
                &[
                    "display",
                    "list",
                    "table",
                    "figure",
                    "e-component",
                    "footnote",
                    "float-anchor",
                    "textbox",
                    "enunciation",
                ],
            );
            if !value.is_empty() {
                push(markdown, &format!("{value}\n\n"))?;
            }
            for child_node in node.children().filter(|node| node.is_element()) {
                if matches!(
                    local(child_node),
                    "display"
                        | "list"
                        | "table"
                        | "figure"
                        | "e-component"
                        | "footnote"
                        | "float-anchor"
                        | "textbox"
                        | "enunciation"
                ) {
                    emit_node(child_node, markdown, document, base, floats, depth + 1)?;
                }
            }
        }
        "list" => {
            for item in node
                .children()
                .filter(|node| node.is_element() && local(*node) == "list-item")
            {
                let label = direct_child(item, "label")
                    .map(|label| inline(label, &[]))
                    .filter(|value| value.chars().any(char::is_alphanumeric));
                let value = inline(item, &["label", "list"]);
                let line = match (label, value.is_empty()) {
                    (Some(label), false) => format!("{label} {value}"),
                    (Some(label), true) => label,
                    (None, false) => value,
                    (None, true) => String::new(),
                };
                if !line.is_empty() {
                    push(markdown, &format!("- {line}\n"))?;
                }
                for nested in item
                    .children()
                    .filter(|node| node.is_element() && local(*node) == "list")
                {
                    emit_node(nested, markdown, document, base, floats, depth + 1)?;
                }
            }
            push(markdown, "\n")?;
        }
        "table" => emit_table(node, markdown, document, depth)?,
        "display" => walk_children(node, markdown, document, base, floats, depth + 1)?,
        "formula" | "disp-formula" | "inline-formula" => {
            let value = formula(node);
            if !value.is_empty() {
                push(markdown, &format!("\n$$ {} $$\n\n", safe_text(&value)))?;
            }
        }
        "figure" | "e-component" => emit_figure(node, markdown, document, base)?,
        "float-anchor" => {
            let refid = node.attribute("refid").unwrap_or("");
            let target = floats
                .iter_mut()
                .find(|float| float.id == Some(refid))
                .map(|float| {
                    float.emitted = true;
                    float.node
                });
            if let Some(target) = target {
                emit_node(target, markdown, document, base, floats, depth + 1)?;
            }
        }
        "footnote" => {
            let label = direct_child(node, "label")
                .map(raw_text)
                .map(|value| clean(&value));
            let value = inline(node, &["label", "display", "table", "figure"]);
            if !value.is_empty() {
                let marker = label
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| "note".into());
                push(markdown, &format!("> **[footnote {marker}]** {value}\n\n"))?;
            }
            for child_node in descendants(node).filter(|child| {
                local(*child) == "display"
                    || (matches!(local(*child), "table" | "figure")
                        && !child
                            .ancestors()
                            .any(|ancestor| local(ancestor) == "display"))
            }) {
                emit_node(child_node, markdown, document, base, floats, depth + 1)?;
            }
        }
        "supplementary-material" | "supplement" => {
            let label = direct_child(node, "label")
                .map(|value| inline(value, &[]))
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "Supplementary material".into());
            push(markdown, &format!("\n**{}**\n\n", safe_text(&label)))?;
            collect_href(node, base, document, Kind::Supplement, true);
            if let Some(caption) = direct_child(node, "caption") {
                let value = inline(caption, &[]);
                if !value.is_empty() {
                    push(markdown, &format!("{value}\n\n"))?;
                }
            }
        }
        "title" | "label" | "head" | "section-title" | "alt-text" => {}
        _ => {
            if node.children().any(|child| child.is_element()) {
                walk_children(node, markdown, document, base, floats, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn emit_figure<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    document: &mut Document,
    base: &str,
) -> Result<(), String> {
    document.figures = document.figures.saturating_add(1);
    let label = direct_child(node, "label")
        .map(raw_text)
        .map(|value| clean(&value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Figure".into());
    let caption = direct_child(node, "caption")
        .map(|value| inline(value, &[]))
        .unwrap_or_default();
    let source = descendants(node)
        .find(|child| {
            matches!(
                local(*child),
                "link" | "media" | "graphic" | "inline-graphic"
            )
        })
        .and_then(|child| {
            if local(child) == "link" {
                child.attribute("locator").or_else(|| href(child))
            } else {
                href(child)
            }
        })
        .unwrap_or("");
    let mut line = format!("\n> **[{} — image not included]**", safe_text(&label));
    if !caption.is_empty() {
        write!(line, " {caption}").ok();
    }
    if !source.is_empty() {
        write!(line, " (source file: `{}`)", code_text(source)).ok();
    }
    push(markdown, &format!("{line}\n\n"))?;
    for child in descendants(node)
        .filter(|child| matches!(local(*child), "media" | "graphic" | "inline-graphic"))
    {
        collect_href(child, base, document, Kind::Figure, false);
    }
    Ok(())
}

fn emit_table<'a, 'input>(
    node: Node<'a, 'input>,
    markdown: &mut String,
    document: &mut Document,
    _depth: usize,
) -> Result<(), String> {
    if document.tables >= MAX_TABLES {
        return Err("XML contains too many tables".into());
    }
    let table = if local(node) == "table" {
        node
    } else {
        descendants(node)
            .find(|child| local(*child) == "table")
            .ok_or("Elsevier table has no table body")?
    };
    let label = direct_child(node, "label")
        .map(raw_text)
        .map(|value| clean(&value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Table".into());
    let caption = direct_child(node, "caption")
        .map(|value| inline(value, &[]))
        .unwrap_or_default();
    let html = cals_table(table)?;
    if html.is_empty() {
        return Err("Elsevier table has no readable rows".into());
    }
    let mut block = format!("\n**{}.** {}\n\n{}\n", safe_text(&label), caption, html);
    let mut notes = Vec::new();
    for note in descendants(node).filter(|child| {
        matches!(
            local(*child),
            "table-footnote" | "table-wrap-foot" | "legend" | "fn"
        )
    }) {
        let value = inline(note, &["label"]);
        if !value.is_empty() && !notes.iter().any(|seen| seen == &value) {
            notes.push(value);
        }
    }
    if !notes.is_empty() {
        block.push_str("\n*Table footnotes:*\n");
        for note in notes {
            writeln!(block, "- {note}").ok();
        }
    }
    block.push('\n');
    push(markdown, &block)?;
    document.tables += 1;
    Ok(())
}

fn cals_table<'a, 'input>(table: Node<'a, 'input>) -> Result<String, String> {
    let groups: Vec<_> = table
        .children()
        .filter(|node| node.is_element() && local(*node) == "tgroup")
        .collect();
    let groups = if groups.is_empty() {
        vec![table]
    } else {
        groups
    };
    let mut output = String::from("<table>");
    let mut cells_seen = 0usize;
    for group in groups {
        let colnames: Vec<&str> = group
            .children()
            .filter(|node| node.is_element() && local(*node) == "colspec")
            .filter_map(|node| node.attribute("colname"))
            .take(MAX_TABLE_COLS)
            .collect();
        let sections: Vec<_> = group
            .children()
            .filter(|node| node.is_element() && matches!(local(*node), "thead" | "tbody" | "tfoot"))
            .collect();
        let sections = if sections.is_empty() {
            vec![group]
        } else {
            sections
        };
        let mut covered = vec![0usize; MAX_TABLE_COLS];
        let mut row_no = 0usize;
        for section in sections {
            let header = local(section) == "thead";
            for row in section
                .children()
                .filter(|node| node.is_element() && local(*node) == "row")
            {
                if row_no >= MAX_TABLE_ROWS {
                    return Err("Elsevier table has too many rows".into());
                }
                let mut row_html = String::from("<tr>");
                let mut cursor = 0usize;
                for entry in row
                    .children()
                    .filter(|node| node.is_element() && local(*node) == "entry")
                {
                    cells_seen += 1;
                    if cells_seen > MAX_TABLE_CELLS {
                        return Err("Elsevier table has too many cells".into());
                    }
                    let named = entry
                        .attribute("namest")
                        .or_else(|| entry.attribute("colname"));
                    let mut start = named
                        .and_then(|name| colnames.iter().position(|candidate| *candidate == name))
                        .unwrap_or_else(|| next_free(&covered, cursor, row_no));
                    start = next_free(&covered, start, row_no);
                    if start >= MAX_TABLE_COLS {
                        return Err("Elsevier table has too many columns".into());
                    }
                    while cursor < start {
                        if cursor < MAX_TABLE_COLS && covered[cursor] <= row_no {
                            write!(
                                row_html,
                                "<{}></{}>",
                                cell_tag(header, row),
                                cell_tag(header, row)
                            )
                            .ok();
                        }
                        cursor += 1;
                    }
                    let mut colspan = 1usize;
                    if let Some(end_name) = entry.attribute("nameend") {
                        if let (Some(end), Some(_)) = (
                            colnames.iter().position(|candidate| *candidate == end_name),
                            named,
                        ) {
                            if end >= start {
                                colspan = (end - start + 1).min(MAX_TABLE_COLS - start);
                            }
                        }
                    }
                    let more = entry
                        .attribute("morerows")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0)
                        .min(MAX_TABLE_ROWS - 1);
                    let rowspan = more + 1;
                    let tag = cell_tag(header, row);
                    let attrs = format!(
                        "{}{}",
                        if colspan > 1 {
                            format!(" colspan=\"{colspan}\"")
                        } else {
                            String::new()
                        },
                        if rowspan > 1 {
                            format!(" rowspan=\"{rowspan}\"")
                        } else {
                            String::new()
                        }
                    );
                    let value = html_escape(&cell_text(entry));
                    write!(row_html, "<{tag}{attrs}>{value}</{tag}>").ok();
                    for slot in covered.iter_mut().skip(start).take(colspan) {
                        *slot = row_no.saturating_add(more);
                    }
                    cursor = start.saturating_add(colspan);
                }
                row_html.push_str("</tr>");
                if row_html != "<tr></tr>" {
                    output.push_str(&row_html);
                }
                row_no += 1;
            }
        }
    }
    output.push_str("</table>");
    Ok(output)
}

fn cell_tag(header: bool, row: Node<'_, '_>) -> &'static str {
    if header || row.attribute("role") == Some("label") || row.attribute("role") == Some("header") {
        "th"
    } else {
        "td"
    }
}

fn next_free(covered: &[usize], mut column: usize, row: usize) -> usize {
    while column < covered.len() && covered[column] > row {
        column += 1;
    }
    column
}

fn cell_text<'a, 'input>(node: Node<'a, 'input>) -> String {
    let mut output = String::new();
    cell_walk(node, &mut output);
    clean(&output)
}

fn cell_walk<'a, 'input>(node: Node<'a, 'input>, output: &mut String) {
    for child_node in node.children() {
        if child_node.is_text() {
            output.push_str(child_node.text().unwrap_or(""));
            continue;
        }
        if !child_node.is_element() {
            continue;
        }
        let tag = local(child_node);
        if matches!(
            tag,
            "break" | "br" | "hsp" | "vsp" | "label" | "para" | "simple-para"
        ) {
            output.push(' ');
        }
        if tag == "sup" {
            let inner = cell_text(child_node);
            if !inner.is_empty() {
                write!(output, "[{inner}]").ok();
            }
        } else {
            cell_walk(child_node, output);
        }
    }
}

fn inline<'a, 'input>(node: Node<'a, 'input>, skip: &[&str]) -> String {
    let mut output = String::new();
    inline_walk(node, skip, &mut output, 0);
    clean(&output)
}

fn inline_walk<'a, 'input>(
    node: Node<'a, 'input>,
    skip: &[&str],
    output: &mut String,
    depth: usize,
) {
    if depth > 32 {
        output.push_str(&safe_text(&raw_text(node)));
        return;
    }
    for child_node in node.children() {
        if child_node.is_text() {
            output.push_str(&safe_text(child_node.text().unwrap_or("")));
            continue;
        }
        if !child_node.is_element() {
            continue;
        }
        let tag = local(child_node);
        if skip.contains(&tag) {
            continue;
        }
        let mut inner = String::new();
        inline_walk(child_node, skip, &mut inner, depth + 1);
        let inner = clean(&inner);
        match tag {
            "italic" | "em" => {
                if !inner.is_empty() {
                    write!(output, "*{inner}*").ok();
                }
            }
            "bold" | "strong" => {
                if !inner.is_empty() {
                    write!(output, "**{inner}**").ok();
                }
            }
            "sup" => {
                if !inner.is_empty() {
                    write!(output, "[{inner}]").ok();
                }
            }
            "sub" => {
                if !inner.is_empty() {
                    write!(output, "~{inner}~").ok();
                }
            }
            "break" | "br" | "hsp" | "vsp" => output.push(' '),
            "cross-ref" | "xref" => output.push_str(&inner),
            "ext-link" | "uri" => {
                if let Some(raw) = href(child_node).and_then(|value| resolve_https(value, "")) {
                    if inner.is_empty() {
                        write!(output, "<{raw}>").ok();
                    } else {
                        write!(output, "[{inner}](<{raw}>)").ok();
                    }
                } else {
                    output.push_str(&inner);
                }
            }
            "math" | "mml" | "tex-math" => output.push_str(&inner),
            "footnote" => {}
            _ => output.push_str(&inner),
        }
    }
}

fn collect_links<'a, 'input>(body: Node<'a, 'input>, base: &str, document: &mut Document) {
    for node in descendants(body) {
        let tag = local(node);
        if !matches!(tag, "ext-link" | "uri" | "link" | "media" | "graphic") {
            continue;
        }
        let Some(raw) = href(node).or_else(|| node.attribute("url")) else {
            continue;
        };
        let Some(url) = resolve_https(raw, base) else {
            continue;
        };
        let context = format!("{} {}", raw, raw_text(node)).to_ascii_lowercase();
        let kind = if context_has(
            &context,
            &["supplement", "supporting", "supp info", "esm", "mmc"],
        ) {
            Some(Kind::Supplement)
        } else if is_dataset(&context) {
            Some(Kind::Dataset)
        } else if matches!(tag, "media" | "graphic") {
            Some(Kind::Figure)
        } else {
            None
        };
        if let Some(kind) = kind {
            add_link(document, kind, url);
        }
    }
}

fn collect_href<'a, 'input>(
    node: Node<'a, 'input>,
    base: &str,
    document: &mut Document,
    kind: Kind,
    allow_relative: bool,
) {
    let Some(raw) = href(node).or_else(|| node.attribute("url")) else {
        return;
    };
    let url = if allow_relative {
        resolve_https(raw, base)
    } else {
        resolve_https(raw, "")
    };
    if let Some(url) = url {
        add_link(document, kind, url);
    }
}

fn add_link(document: &mut Document, kind: Kind, url: String) {
    if document.links.len() >= MAX_LINKS || document.links.iter().any(|link| link.url == url) {
        return;
    }
    document.links.push(Candidate::new(kind, "elsevier", url));
}

fn declared_doi<'a, 'input>(
    root: Node<'a, 'input>,
    article: Node<'a, 'input>,
) -> Result<Option<String>, String> {
    let source = root
        .descendants()
        .find(|node| {
            node.is_element()
                && node.tag_name().namespace() == Some(DC)
                && local(*node) == "identifier"
                && doi_candidate(&raw_text(*node))
        })
        .or_else(|| {
            article.descendants().find(|node| {
                node.is_element()
                    && (local(*node) == "doi"
                        || (local(*node) == "article-id"
                            && node
                                .attribute("pub-id-type")
                                .is_some_and(|kind| kind.eq_ignore_ascii_case("doi"))))
            })
        });
    let Some(node) = source else { return Ok(None) };
    let value = clean(&raw_text(node));
    let value = value
        .strip_prefix("doi:")
        .or_else(|| value.strip_prefix("DOI:"))
        .unwrap_or(&value)
        .trim();
    if value.is_empty() {
        return Ok(None);
    }
    if !valid_doi(value) {
        return Err("XML declares an invalid DOI".into());
    }
    Ok(Some(value.to_ascii_lowercase()))
}

fn doi_candidate(value: &str) -> bool {
    let value = clean(value);
    let value = value
        .strip_prefix("doi:")
        .or_else(|| value.strip_prefix("DOI:"))
        .unwrap_or(&value)
        .trim();
    valid_doi(value)
}

fn valid_doi(value: &str) -> bool {
    let Some((prefix, suffix)) = value.split_once('/') else {
        return false;
    };
    let digits = prefix.strip_prefix("10.").unwrap_or("");
    (4..=9).contains(&digits.len())
        && digits.chars().all(|c| c.is_ascii_digit())
        && !suffix.is_empty()
        && suffix.len() <= 1024
        && !suffix.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '#' | '%' | '\\')
        })
}

fn same_doi(left: &str, right: &str) -> bool {
    fn norm(value: &str) -> String {
        value
            .trim()
            .trim_start_matches("doi:")
            .trim_start_matches("DOI:")
            .trim_start_matches("https://doi.org/")
            .trim_start_matches("http://doi.org/")
            .to_ascii_lowercase()
    }
    norm(left) == norm(right)
}

fn resolve_https(raw: &str, base: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_URL || value.chars().any(|c| c.is_control()) {
        return None;
    }
    let doi = value
        .strip_prefix("doi:")
        .or_else(|| value.strip_prefix("DOI:"))
        .unwrap_or(value);
    if valid_doi(doi) {
        return Some(format!("https://doi.org/{doi}"));
    }
    let url = Url::parse(value)
        .ok()
        .or_else(|| Url::parse(base).ok()?.join(value).ok())?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(url.to_string())
}

fn href<'a, 'input>(node: Node<'a, 'input>) -> Option<&'a str> {
    node.attribute((XLINK, "href"))
        .or_else(|| node.attribute("href"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn is_elsevier_root(node: Node<'_, '_>) -> bool {
    let name = local(node);
    if name == "full-text-retrieval-response" {
        return node
            .tag_name()
            .namespace()
            .is_some_and(|ns| ns.contains("elsevier"));
    }
    name == "article" && is_elsevier_article(node)
}

fn is_elsevier_article(node: Node<'_, '_>) -> bool {
    node.tag_name()
        .namespace()
        .is_some_and(|ns| ns.contains("elsevier"))
        || descendants(node).any(|child| {
            child
                .tag_name()
                .namespace()
                .is_some_and(|ns| ns.contains("elsevier"))
                && matches!(local(child), "section" | "para" | "body")
        })
}

fn has_denial_text(root: Node<'_, '_>) -> bool {
    let value = raw_text(root).to_ascii_lowercase();
    [
        "access denied",
        "full text is not available",
        "does not allow downloading of the full text",
        "purchase pdf",
        "enable javascript and cookies",
        "sign in to continue",
    ]
    .iter()
    .any(|marker| value.contains(marker))
}

fn validate_tree(root: Node<'_, '_>) -> Result<(), String> {
    for (count, node) in root.descendants().enumerate() {
        if count >= MAX_NODES {
            return Err("XML has too many nodes".into());
        }
        if node.ancestors().count() > MAX_DEPTH + 2 {
            return Err("XML nesting is too deep".into());
        }
    }
    Ok(())
}

fn direct_child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && local(*child) == name)
}

fn descendants<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.descendants().filter(|child| child.is_element())
}

fn local<'a, 'input>(node: Node<'a, 'input>) -> &'input str {
    node.tag_name().name().rsplit(':').next().unwrap_or("")
}

fn raw_text<'a, 'input>(node: Node<'a, 'input>) -> String {
    node.descendants()
        .filter(|child| child.is_text())
        .filter_map(|child| child.text())
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn safe_text(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\\' | '*' | '_' | '`' | '[' | ']' | '~' => {
                output.push('\\');
                output.push(character);
            }
            _ => output.push(character),
        }
    }
    output
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn code_text(value: &str) -> String {
    value.replace('`', "'")
}

fn context_has(value: &str, markers: &[&str]) -> bool {
    markers.iter().any(|marker| value.contains(marker))
}

fn is_dataset(value: &str) -> bool {
    context_has(
        value,
        &[
            "dataset",
            "data set",
            "data-set",
            "data availability",
            "repository",
            "zenodo.org",
            "figshare.com",
            "datadryad.org",
            "dataverse",
            "osf.io",
            "dryad",
            "arrayexpress",
            "biostudies",
        ],
    )
}

fn formula<'a, 'input>(node: Node<'a, 'input>) -> String {
    node.attribute("alttext")
        .or_else(|| node.attribute("altText"))
        .map(str::to_owned)
        .unwrap_or_else(|| clean(&raw_text(node)))
}

fn push(output: &mut String, value: &str) -> Result<(), String> {
    if output.len().saturating_add(value.len()) > MAX_MARKDOWN {
        return Err("converted Elsevier XML is too large".into());
    }
    output.push_str(value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document as XmlDocument;

    fn parse_xml(xml: &str, record: &Record) -> Result<Document, String> {
        let xml = XmlDocument::parse(xml).map_err(|error| error.to_string())?;
        parse(
            xml.root_element(),
            record,
            "https://elsevier.example/article",
        )
    }

    fn record() -> Record {
        Record {
            doi: Some("10.1016/j.test.2018.04.007".into()),
            ..Record::default()
        }
    }

    #[test]
    fn converts_ce_prose_cals_table_and_float_anchor() {
        let xml = r#"<full-text-retrieval-response xmlns="http://www.elsevier.com/xml/svapi/article/dtd" xmlns:ce="http://www.elsevier.com/xml/common/dtd" xmlns:ja="http://www.elsevier.com/xml/ja/dtd" xmlns:cals="http://www.elsevier.com/xml/common/cals/dtd" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xlink="http://www.w3.org/1999/xlink"><coredata><dc:identifier>doi:10.1016/j.test.2018.04.007</dc:identifier><dc:title>A safe title</dc:title></coredata><originalText><ja:article><ce:floats><ce:table id="t1"><ce:label>Table 1</ce:label><ce:caption><ce:simple-para>Outcomes.</ce:simple-para></ce:caption><tgroup cols="3"><colspec colname="c1"/><colspec colname="c2"/><colspec colname="c3"/><thead><row><entry colname="c1" namest="c1" nameend="c2">Arm</entry><entry colname="c3">n</entry></row></thead><tbody><row><entry colname="c1">Drug</entry><entry colname="c3">12<sup>a</sup></entry></row></tbody></tgroup><ce:table-footnote><ce:note-para>a means analysed.</ce:note-para></ce:table-footnote></ce:table></ce:floats><body><ce:sections><ce:section><ce:section-title>Results</ce:section-title><ce:para>Long results prose explains the study outcome and keeps text around <ce:cross-ref refid="t1">Table 1</ce:cross-ref><ce:float-anchor refid="t1"/> after the anchor. The measured association remained stable across the planned analysis, and the reported values provide enough context for interpretation of the result.</ce:para></ce:section></ce:sections></body></ja:article></originalText></full-text-retrieval-response>"#;
        let document = parse_xml(xml, &record()).unwrap();
        assert!(document.markdown.starts_with("# A safe title"));
        assert!(document.markdown.contains("## Results"));
        assert!(document.markdown.contains("<th colspan=\"2\">Arm</th>"));
        assert!(document
            .markdown
            .contains("<td>Drug</td><td></td><td>12[a]</td>"));
        assert!(document.markdown.contains("a means analysed"));
        assert_eq!(document.tables, 1);
    }

    #[test]
    fn collects_only_safe_supplements_and_datasets() {
        let xml = r#"<article xmlns:ce="http://www.elsevier.com/xml/common/dtd" xmlns:dc="http://purl.org/dc/elements/1.1/"><ce:head><ce:title>Title</ce:title></ce:head><body><ce:para>This is a sufficiently long structured article paragraph with a repository link and supporting information for the paper.</ce:para><ce:para>More results are reported here so this is not an abstract-only response.</ce:para><ce:ext-link href="https://data.example.org/dataset/1">dataset</ce:ext-link><ce:ext-link href="javascript:bad">supplement</ce:ext-link><ce:ext-link href="https://data.example.org/supplement.xlsx">supplement</ce:ext-link></body></article>"#;
        let document = parse_xml(xml, &Record::default()).unwrap();
        assert!(document.links.iter().any(|link| link.kind == Kind::Dataset));
        assert!(document
            .links
            .iter()
            .any(|link| link.kind == Kind::Supplement));
        assert!(!document
            .links
            .iter()
            .any(|link| link.url.starts_with("javascript:")));
    }

    #[test]
    fn rejects_rawtext_denial_and_wrong_doi() {
        let raw = r#"<full-text-retrieval-response xmlns="http://www.elsevier.com/xml/svapi/article/dtd" xmlns:dc="http://purl.org/dc/elements/1.1/"><coredata><dc:title>Only a title</dc:title></coredata><originalText><xocs:rawtext xmlns:xocs="http://www.elsevier.com/xml/xocs/dtd">Scanned text</xocs:rawtext></originalText></full-text-retrieval-response>"#;
        assert!(parse_xml(raw, &Record::default()).is_err());
        let denied = r#"<article xmlns:ce="http://www.elsevier.com/xml/common/dtd"><body><ce:para>Access denied</ce:para></body></article>"#;
        assert!(parse_xml(denied, &Record::default()).is_err());
        let wrong = r#"<full-text-retrieval-response xmlns="http://www.elsevier.com/xml/svapi/article/dtd" xmlns:dc="http://purl.org/dc/elements/1.1/"><coredata><dc:identifier>doi:10.1016/j.other.1</dc:identifier></coredata><originalText><article xmlns="http://www.elsevier.com/xml/ja/dtd"><body><para>Long structured article text.</para></body></article></originalText></full-text-retrieval-response>"#;
        assert!(parse_xml(wrong, &record()).is_err());
    }
}
