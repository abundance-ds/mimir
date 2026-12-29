use crate::{Candidate, Document, Kind, Record};
use dom_query::{Document as HtmlDocument, NodeRef};
use regex::Regex;
use url::Url;

const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_NODES: usize = 100_000;
const MAX_LINKS: usize = 256;
const MAX_DEPTH: usize = 80;
const MAX_MARKDOWN_BYTES: usize = 16 * 1024 * 1024;
const MIN_BODY_CHARS: usize = 1_200;
const MIN_BODY_PARAGRAPHS: usize = 3;

/// Convert publisher HTML to bounded, local Markdown. This deliberately does not
/// fetch images or execute page JavaScript.
pub(crate) fn page(
    bytes: &[u8],
    record: &Record,
    base: &str,
    links: &mut Vec<Candidate>,
) -> Result<Document, String> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err("HTML is empty or too large".into());
    }
    let source = String::from_utf8_lossy(bytes);
    // Even an abstract or landing page can declare a full-text copy.
    let dom = HtmlDocument::from(source.as_ref());
    *links = crate::publisher::inspect(&dom, base, record)?;
    let lower = source.to_ascii_lowercase();
    for marker in [
        "just a moment",
        "enable javascript and cookies",
        "access denied",
        "checking your browser",
        "sign in to continue",
        "purchase pdf",
        "subscribe to view the full text",
        "your institution does not have access",
    ] {
        if lower.contains(marker) {
            return Err("HTML is a login or bot page".into());
        }
    }

    let title = record
        .title
        .clone()
        .or_else(|| metadata_title(&dom))
        .or_else(|| first_heading(&dom))
        .or_else(|| first_title_element(&dom))
        .filter(|value| !value.trim().is_empty() && value.len() <= 4096);

    strip_chrome(&dom);
    strip_references(&dom);

    let body = choose_body(&dom).ok_or_else(|| "missing article body".to_string())?;
    let tables = body
        .descendants()
        .into_iter()
        .filter(|node| node.has_name("table"))
        .collect::<Vec<_>>();
    if !tables.is_empty() && tables.iter().all(|table| readable_table_cells(table) == 0) {
        return Err("HTML contains empty JavaScript table containers".into());
    }
    validate_body(&body)?;

    let mut out = String::new();
    let mut state = RenderState::new(base, title.as_deref().unwrap_or(""));
    if let Some(title) = title
        .as_deref()
        .filter(|value| !clean_text(value).is_empty())
    {
        state.push(&mut out, "# ")?;
        state.push(&mut out, &plain(&clean_text(title)))?;
        state.push(&mut out, "\n\n")?;
    }
    for child in body.children() {
        render(&child, 0, &mut out, &mut state)?;
    }
    let markdown = tidy(&out);
    if markdown.len() < 200 {
        return Err("article body converted to empty text".into());
    }
    Ok(Document {
        version: None,
        license: None,
        markdown,
        title,
        links: state.links,
        tables: state.tables,
        figures: state.figures,
    })
}

fn metadata_title(dom: &HtmlDocument) -> Option<String> {
    dom.select("meta").nodes().iter().find_map(|node| {
        let key = node
            .attr("name")
            .or_else(|| node.attr("property"))?
            .to_ascii_lowercase();
        if !matches!(key.as_str(), "citation_title" | "dc.title" | "og:title") {
            return None;
        }
        let title = clean_text(&node.attr("content")?);
        (!title.is_empty()).then_some(title)
    })
}

struct RenderState<'a> {
    links: Vec<Candidate>,
    tables: usize,
    figures: usize,
    nodes: usize,
    base: &'a str,
    title: String,
}

impl<'a> RenderState<'a> {
    fn new(base: &'a str, title: &str) -> Self {
        Self {
            links: Vec::new(),
            tables: 0,
            figures: 0,
            nodes: 0,
            base,
            title: clean_text(title),
        }
    }

    fn push(&self, out: &mut String, text: &str) -> Result<(), String> {
        if out.len().saturating_add(text.len()) > MAX_MARKDOWN_BYTES {
            return Err("converted HTML is too large".into());
        }
        out.push_str(text);
        Ok(())
    }

    fn add_candidate(&mut self, candidate: Candidate) -> Result<(), String> {
        if self.links.iter().any(|item| item.url == candidate.url) {
            return Ok(());
        }
        if self.links.len() >= MAX_LINKS {
            return Err("HTML contains too many article links".into());
        }
        self.links.push(candidate);
        Ok(())
    }
}

fn choose_body<'a>(dom: &'a HtmlDocument) -> Option<NodeRef<'a>> {
    let selection = dom.select(
        ".main-article-body,.article-body,.article__body,.fulltext,.full-text,.content-body,article,main,[role=main],body",
    );
    selection
        .nodes()
        .iter()
        .max_by_key(|node| body_score(node))
        .copied()
}

fn body_score(node: &NodeRef<'_>) -> usize {
    let text = node.normalized_char_count();
    let mut paragraphs = 0;
    let mut headings = 0;
    for descendant in node.descendants() {
        if descendant.has_name("p") {
            paragraphs += 1;
        } else if is_heading(&descendant) {
            headings += 1;
        }
    }
    let marker = marker_text(node);
    let preferred = [
        "main-article-body",
        "article-body",
        "article__body",
        "fulltext",
        "full-text",
        "content-body",
    ]
    .iter()
    .any(|hint| marker.contains(hint));
    text.saturating_add(paragraphs * 2_000)
        .saturating_add(headings * 5_000)
        .saturating_add(if preferred { 100_000_000 } else { 0 })
}

fn validate_body(body: &NodeRef<'_>) -> Result<(), String> {
    let visible = clean_text(&body.text());
    if visible.chars().count() < MIN_BODY_CHARS {
        return Err("HTML article body is too short".into());
    }
    let paragraphs = body
        .descendants()
        .iter()
        .filter(|node| node.has_name("p") && clean_text(&node.text()).len() >= 40)
        .count();
    if paragraphs < MIN_BODY_PARAGRAPHS {
        return Err("HTML does not contain enough article paragraphs".into());
    }
    if section_groups(body) < 2 {
        return Err("HTML does not contain enough full-text sections".into());
    }
    Ok(())
}

fn section_groups(body: &NodeRef<'_>) -> usize {
    let mut groups = 0u8;
    for node in body.descendants() {
        if !is_heading(&node) && !is_section_title(&node) {
            continue;
        }
        let text = clean_text(&node.text()).to_ascii_lowercase();
        if text.is_empty() {
            continue;
        }
        if contains_any(&text, &["introduction", "background", "objective", "aim"]) {
            groups |= 1;
        }
        if contains_any(
            &text,
            &[
                "method",
                "materials",
                "experimental",
                "study design",
                "procedure",
            ],
        ) {
            groups |= 2;
        }
        if contains_any(&text, &["result", "finding", "analysis"]) {
            groups |= 4;
        }
        if contains_any(
            &text,
            &["discussion", "conclusion", "limitation", "implication"],
        ) {
            groups |= 8;
        }
    }
    groups.count_ones() as usize
}

fn render(
    node: &NodeRef<'_>,
    depth: usize,
    out: &mut String,
    state: &mut RenderState<'_>,
) -> Result<(), String> {
    state.nodes += 1;
    if state.nodes > MAX_NODES {
        return Err("HTML contains too many nodes".into());
    }
    if depth > MAX_DEPTH {
        return Err("HTML nesting is too deep".into());
    }
    if node.is_text() {
        state.push(out, &plain(&node.text()))?;
        return Ok(());
    }
    if !node.is_element() {
        return Ok(());
    }

    if node.has_name("script")
        || node.has_name("style")
        || node.has_name("noscript")
        || node.has_name("template")
        || node.has_name("nav")
        || node.has_name("footer")
        || node.has_name("aside")
        || node.has_name("form")
        || node.has_name("iframe")
        || node.has_name("canvas")
    {
        return Ok(());
    }

    if is_heading(node) {
        let text = clean_text(&node.text());
        if !text.is_empty() && !same_text(&text, &state.title) {
            let level = heading_level(node);
            state.push(out, &"#".repeat(level))?;
            state.push(out, " ")?;
            state.push(out, &plain(&text))?;
            state.push(out, "\n\n")?;
        }
        return Ok(());
    }

    if node.has_name("p") {
        render_children(node, depth, out, state)?;
        state.push(out, "\n\n")?;
    } else if node.has_name("br") {
        state.push(out, "\n")?;
    } else if node.has_name("li") {
        state.push(out, "- ")?;
        render_children(node, depth + 1, out, state)?;
        state.push(out, "\n")?;
    } else if node.has_name("ul") || node.has_name("ol") {
        render_children(node, depth + 1, out, state)?;
        state.push(out, "\n")?;
    } else if node.has_name("blockquote") {
        let text = clean_text(&node.text());
        if !text.is_empty() {
            state.push(out, "> ")?;
            state.push(out, &plain(&text))?;
            state.push(out, "\n\n")?;
        }
    } else if node.has_name("pre") {
        let text = node.text().to_string();
        if !text.trim().is_empty() {
            state.push(out, "```\n")?;
            state.push(out, text.trim())?;
            state.push(out, "\n```\n\n")?;
        }
    } else if node.has_name("table") {
        if let Some(table) = safe_table(node) {
            state.tables += 1;
            state.push(out, &table)?;
            state.push(out, "\n\n")?;
        }
    } else if node.has_name("figure") {
        state.figures += 1;
        let caption = clean_text(&node.text());
        capture_figure_links(node, state, &caption)?;
        state.push(out, "[Figure")?;
        if !caption.is_empty() {
            state.push(out, ": ")?;
            state.push(out, &plain(&caption))?;
        }
        state.push(out, "]\n\n")?;
    } else if node.has_name("a") {
        collect_link(node, state, false)?;
        render_children(node, depth + 1, out, state)?;
    } else if node.has_name("strong") || node.has_name("b") {
        let text = clean_text(&node.text());
        if !text.is_empty() {
            state.push(out, "**")?;
            state.push(out, &plain(&text))?;
            state.push(out, "**")?;
        }
    } else if node.has_name("em") || node.has_name("i") {
        let text = clean_text(&node.text());
        if !text.is_empty() {
            state.push(out, "*")?;
            state.push(out, &plain(&text))?;
            state.push(out, "*")?;
        }
    } else if node.has_name("img") {
        // Images are referenced from their enclosing figure only. Inline icons,
        // logos, and tracking pixels must not become article figures.
        return Ok(());
    } else {
        render_children(node, depth + 1, out, state)?;
    }
    Ok(())
}

fn render_children(
    node: &NodeRef<'_>,
    depth: usize,
    out: &mut String,
    state: &mut RenderState<'_>,
) -> Result<(), String> {
    for child in node.children() {
        render(&child, depth, out, state)?;
    }
    Ok(())
}

fn safe_table(node: &NodeRef<'_>) -> Option<String> {
    let rows = node
        .descendants()
        .into_iter()
        .filter(|row| row.has_name("tr"))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return None;
    }

    let mut html = String::from("<table>");
    if let Some(caption) = node
        .descendants()
        .into_iter()
        .find(|child| child.has_name("caption"))
        .map(|caption| clean_text(&caption.text()))
        .filter(|caption| !caption.is_empty())
    {
        html.push_str("<caption>");
        html.push_str(&escape_html(&caption));
        html.push_str("</caption>");
    }
    let mut cells = 0;
    for row in rows {
        let row_cells = row
            .children()
            .into_iter()
            .filter(|cell| cell.has_name("td") || cell.has_name("th"))
            .collect::<Vec<_>>();
        if row_cells.is_empty() {
            continue;
        }
        html.push_str("<tr>");
        for cell in row_cells {
            let tag = if cell.has_name("th") { "th" } else { "td" };
            let colspan = valid_span(cell.attr("colspan").as_deref());
            let rowspan = valid_span(cell.attr("rowspan").as_deref());
            html.push('<');
            html.push_str(tag);
            if let Some(value) = colspan {
                html.push_str(" colspan=\"");
                html.push_str(&value.to_string());
                html.push('"');
            }
            if let Some(value) = rowspan {
                html.push_str(" rowspan=\"");
                html.push_str(&value.to_string());
                html.push('"');
            }
            html.push('>');
            html.push_str(&escape_html(&clean_text(&cell.text())));
            html.push_str("</");
            html.push_str(tag);
            html.push('>');
            cells += 1;
        }
        html.push_str("</tr>");
    }
    if cells == 0 {
        return None;
    }
    html.push_str("</table>");
    Some(html)
}

fn readable_table_cells(node: &NodeRef<'_>) -> usize {
    node.descendants()
        .iter()
        .filter(|cell| {
            (cell.has_name("td") || cell.has_name("th")) && !clean_text(&cell.text()).is_empty()
        })
        .count()
}

fn valid_span(value: Option<&str>) -> Option<usize> {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| (1..=100).contains(value))
}

fn collect_link(
    node: &NodeRef<'_>,
    state: &mut RenderState<'_>,
    in_figure: bool,
) -> Result<(), String> {
    let Some(raw) = node.attr("href").map(|value| value.to_string()) else {
        return Ok(());
    };
    let text = clean_text(&node.text());
    let Some(url) = resolve_url(state.base, &raw) else {
        return Ok(());
    };
    let lower_text = text.to_ascii_lowercase();
    let lower_url = url.as_str().to_ascii_lowercase();
    let kind = if in_figure {
        Some(Kind::Figure)
    } else if is_data_repository(&lower_url)
        || contains_any(
            &lower_text,
            &["dataset", "data set", "data repository", "code repository"],
        )
    {
        Some(Kind::Dataset)
    } else if contains_any(
        &lower_text,
        &[
            "supplement",
            "supporting information",
            "supporting material",
            "esm",
        ],
    ) || contains_any(&lower_url, &["supplement", "/esm", "/mmc"])
    {
        Some(Kind::Supplement)
    } else if crate::datasets::direct_file(&url) {
        Some(Kind::Dataset)
    } else {
        None
    };
    let Some(kind) = kind else { return Ok(()) };
    let mut candidate = Candidate::new(kind, "publisher_html", url);
    if !text.is_empty() {
        candidate.label = Some(text);
    }
    state.add_candidate(candidate)
}

fn capture_figure_links(
    figure: &NodeRef<'_>,
    state: &mut RenderState<'_>,
    caption: &str,
) -> Result<(), String> {
    for node in figure.descendants() {
        if node.has_name("a") {
            collect_link(&node, state, true)?;
        } else if node.has_name("img") {
            for attribute in ["src", "data-src"] {
                if let Some(raw) = node.attr(attribute).map(|value| value.to_string()) {
                    add_url_candidate(state, &raw, Kind::Figure, caption)?;
                }
            }
            if let Some(srcset) = node.attr("srcset").map(|value| value.to_string()) {
                if let Some(raw) = srcset
                    .split(',')
                    .next()
                    .and_then(|item| item.split_whitespace().next())
                {
                    add_url_candidate(state, raw, Kind::Figure, caption)?;
                }
            }
        }
    }
    Ok(())
}

fn add_url_candidate(
    state: &mut RenderState<'_>,
    raw: &str,
    kind: Kind,
    label: &str,
) -> Result<(), String> {
    let Some(url) = resolve_url(state.base, raw) else {
        return Ok(());
    };
    let mut candidate = Candidate::new(kind, "publisher_html", url);
    if !label.is_empty() {
        candidate.label = Some(label.to_string());
    }
    state.add_candidate(candidate)
}

fn is_data_repository(url: &str) -> bool {
    [
        "osf.io/",
        "zenodo.org/",
        "dryad.",
        "dataverse.",
        "figshare.com/",
        "data.mendeley.com/",
        "doi.org/10.5281/zenodo.",
        "doi.org/10.6084/m9.figshare.",
    ]
    .iter()
    .any(|marker| url.contains(marker))
}

fn resolve_url(base: &str, raw: &str) -> Option<String> {
    let base = Url::parse(base).ok()?;
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    let url = base.join(raw).ok()?;
    crate::http::check(&url).ok()?;
    Some(url.to_string())
}

fn strip_chrome(dom: &HtmlDocument) {
    dom.select("script,style,noscript,template,nav,footer,aside,form,dialog,iframe,canvas")
        .remove();
    let nodes = dom.root().descendants();
    for node in nodes {
        if node.is_element() && unwanted_marker(&node) {
            node.remove_from_parent();
        }
    }
}

fn strip_references(dom: &HtmlDocument) {
    dom.select(
        ".references,.reference-list,.bibliography,.ref-list,[id*=reference],[id*=bibliograph]",
    )
    .remove();
    let nodes = dom.root().descendants();
    for node in nodes {
        if !is_heading(&node) || !is_reference_heading(&node.text()) {
            continue;
        }
        let mut section = None;
        for ancestor in node.ancestors(None) {
            if ancestor.has_name("section") {
                section = Some(ancestor);
                break;
            }
        }
        if let Some(section) = section {
            section.remove_from_parent();
            continue;
        }
        if let Some(parent) = node.parent() {
            let children = parent.children();
            if let Some(index) = children.iter().position(|child| child.id == node.id) {
                for sibling in children.into_iter().skip(index) {
                    sibling.remove_from_parent();
                }
            }
        }
    }
}

fn unwanted_marker(node: &NodeRef<'_>) -> bool {
    let marker = marker_text(node);
    contains_any(
        &marker,
        &[
            "cookie",
            "consent",
            "paywall",
            "login",
            "signin",
            "breadcrumb",
            "related",
            "recommend",
            "share",
            "social",
            "toolbar",
            "newsletter",
            "advert",
            "navigation",
            "pagination",
            "menu",
            "sidebar",
            "comments",
            "comment-section",
            "abstract",
            "bibliograph",
            "reference-list",
            "ref-list",
            "citation-list",
        ],
    )
}

fn marker_text(node: &NodeRef<'_>) -> String {
    [node.attr("id"), node.attr("class"), node.attr("role")]
        .into_iter()
        .flatten()
        .map(|value| value.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn first_heading(dom: &HtmlDocument) -> Option<String> {
    dom.select("h1,h2").nodes().iter().find_map(|node| {
        let text = clean_text(&node.text());
        (!text.is_empty()).then_some(text)
    })
}

fn first_title_element(dom: &HtmlDocument) -> Option<String> {
    dom.select("title").nodes().iter().find_map(|node| {
        let text = clean_text(&node.text());
        (!text.is_empty()).then_some(text)
    })
}

fn is_heading(node: &NodeRef<'_>) -> bool {
    node.has_name("h1")
        || node.has_name("h2")
        || node.has_name("h3")
        || node.has_name("h4")
        || node.has_name("h5")
        || node.has_name("h6")
}

fn heading_level(node: &NodeRef<'_>) -> usize {
    for (name, level) in [
        ("h1", 1),
        ("h2", 2),
        ("h3", 3),
        ("h4", 4),
        ("h5", 5),
        ("h6", 6),
    ] {
        if node.has_name(name) {
            return level;
        }
    }
    2
}

fn is_section_title(node: &NodeRef<'_>) -> bool {
    if !node.has_name("div") && !node.has_name("span") && !node.has_name("p") {
        return false;
    }
    let marker = marker_text(node);
    marker.contains("section-title") || marker.contains("section_heading")
}

fn is_reference_heading(value: &str) -> bool {
    let value = clean_text(value);
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(
        r"(?i)^(?:\d{0,2}[.)]?\s*)?(references|bibliography|works cited|literature cited|reference list)\s*:?[.]?$",
    )
    .unwrap()
    });
    RE.is_match(&value)
}

fn same_text(left: &str, right: &str) -> bool {
    clean_text(left)
        .trim_matches(|character: char| !character.is_alphanumeric())
        .eq_ignore_ascii_case(
            clean_text(right).trim_matches(|character: char| !character.is_alphanumeric()),
        )
}

fn contains_any(value: &str, markers: &[&str]) -> bool {
    markers.iter().any(|marker| value.contains(marker))
}

fn clean_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn plain(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '&' => output.push_str("&amp;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '#' => {
                output.push('\\');
                output.push(character);
            }
            _ => output.push(character),
        }
    }
    output
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn tidy(value: &str) -> String {
    value
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .split("\n\n\n")
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(bytes: &[u8], record: &Record, base: &str) -> Result<Document, String> {
        page(bytes, record, base, &mut Vec::new())
    }

    fn record() -> Record {
        Record {
            doi: Some("10.1234/example".into()),
            ..Default::default()
        }
    }

    fn article(extra: &str) -> Vec<u8> {
        let paragraph = "The study used a preregistered observational design with careful sampling and independent validation. These details preserve the scientific context and explain how measurements were collected and analysed. ".repeat(2);
        format!(
            "<html><head><meta name='citation_doi' content='10.1234/example'><meta name='citation_title' content='A scientific title'></head><body><article><h1>A scientific title</h1><section><h2>Introduction</h2><p>{paragraph}</p></section><section><h2>Methods</h2><p>{paragraph}</p><p>{paragraph}</p></section><section><h2>Results</h2><p>{paragraph}</p>{extra}</section><section><h2>Discussion</h2><p>{paragraph}</p></section><section class='references'><h2>References</h2><p><a href='https://osf.io/badref'>Dataset</a></p></section></article></body></html>",
            paragraph = paragraph,
            extra = extra,
        )
        .into_bytes()
    }

    #[test]
    fn converts_actual_size_article_and_strict_table() {
        let html = article("<table onclick='bad' style='color:red'><tr><th colspan='2' onclick='bad'>Group</th></tr><tr><td>α ≤ 0.05</td><td>H₂O</td></tr></table><figure><img src='https://cdn.example/figure-1.png' onerror='bad'><figcaption>Observed values</figcaption></figure><p>Data are available at <a href='https://osf.io/abcde'>OSF repository</a>.</p>");
        let doc = parse(&html, &record(), "https://publisher.example/article").unwrap();
        assert_eq!(doc.title.as_deref(), Some("A scientific title"));
        assert_eq!(doc.markdown.matches("# A scientific title").count(), 1);
        assert!(doc.markdown.contains("colspan=\"2\""));
        assert!(!doc.markdown.contains("onclick"));
        assert!(!doc.markdown.contains("style="));
        assert!(doc.markdown.contains("α"));
        assert!(doc.markdown.contains("H₂O"));
        assert!(doc
            .links
            .iter()
            .any(|link| link.kind == Kind::Figure && link.url.ends_with("figure-1.png")));
        assert!(doc
            .links
            .iter()
            .any(|link| link.kind == Kind::Dataset && link.url == "https://osf.io/abcde"));
        assert_eq!(doc.figures, 1);
    }

    #[test]
    fn rejects_landing_pages_long_abstracts_and_short_inputs() {
        let long_abstract = "<article><section class='abstract'><h2>Introduction</h2><p>".to_string()
            + &"A long abstract with methods and results mentioned in passing. ".repeat(80)
            + "</p></section><section class='references'><h2>References</h2><p>Discussion and conclusion in a cited paper.</p></section></article>";
        assert!(parse(
            long_abstract.as_bytes(),
            &Record::default(),
            "https://x.example/"
        )
        .is_err());
        assert!(parse(
            b"<article><p>Methods Results Discussion</p></article>",
            &record(),
            "https://x.example/"
        )
        .is_err());
        assert!(parse(
            b"<html><body>Sign in to continue</body></html>",
            &record(),
            "https://x.example/"
        )
        .is_err());
    }

    #[test]
    fn rejects_wrong_doi_and_malicious_links_without_leaking_bibliography() {
        let mut html = article("<p><a href='javascript:alert(1)'>Dataset</a><a href='https://evil.example/x'>ordinary link</a></p>");
        let wrong = br"<meta name='citation_doi' content='10.9/no'><article><p>long</p></article>";
        assert!(parse(wrong, &record(), "https://x.example/").is_err());
        let doc = parse(&html, &record(), "https://publisher.example/article").unwrap();
        assert!(!doc.markdown.contains("badref"));
        assert!(!doc
            .links
            .iter()
            .any(|link| link.url.starts_with("javascript:")));
        html.extend_from_slice(b"<script>window.evil()</script>");
        let doc = parse(&html, &record(), "https://publisher.example/article").unwrap();
        assert!(!doc.markdown.contains("window.evil"));
    }

    #[test]
    fn depth_and_size_limits_are_errors_not_truncation() {
        let nested = (0..(MAX_DEPTH + 3)).fold(String::new(), |mut value, _| {
            value.push_str("<div>");
            value
        }) + &"</div>".repeat(MAX_DEPTH + 3);
        let html = format!(
            "<article><h2>Methods</h2><p>{}</p><h2>Results</h2><p>{}</p>{}</article>",
            "long scientific text ".repeat(100),
            "long scientific text ".repeat(100),
            nested,
        );
        assert!(parse(html.as_bytes(), &Record::default(), "https://x.example/").is_err());
    }
}
