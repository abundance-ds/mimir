//! DOI-bound supplement listings, separate from the data-repository graph.
use super::{push, Candidate, HashSet, Kind, Record, Session, Url, Value};
use crate::http::MIB;
use dom_query::Document;

pub(crate) async fn related(http: &mut Session, record: &Record, out: &mut Vec<Candidate>) {
    let Some(doi) = record.doi.as_deref() else {
        return;
    };
    let mut seen = out.iter().map(|item| item.url.clone()).collect();
    if let Some(number) = doi.strip_prefix("10.1172/jci").filter(|s| digits(s)) {
        jci(http, doi, number, out, &mut seen).await;
    }
    let url = format!(
        "https://api.crossref.org/works?filter=relation.object%3A{}&rows=100",
        crate::encode(doi)
    );
    if let Ok(work) = http.json("crossref-components", &url).await {
        for item in work["message"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(100)
        {
            if let Some(file) = component(item, doi) {
                push(out, &mut seen, file);
            }
        }
    }
    // Keep the all-in-one archive behind individual supplement files.
    out.sort_by_key(|file| file.source == "europepmc_supplements");
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.len() <= 12 && value.bytes().all(|c| c.is_ascii_digit())
}

fn component(item: &Value, doi: &str) -> Option<Candidate> {
    if item["type"] != "component" {
        return None;
    }
    let id = crate::parse_identifier(item["DOI"].as_str()?).ok()?.doi?;
    let suffix = id.strip_prefix(doi)?.strip_prefix('.')?;
    // Crossref returns figure and table components alongside supplements.
    if !suffix.strip_prefix('s').is_some_and(digits) && !suffix.starts_with("supp") {
        return None;
    }
    let url = item["resource"]["primary"]["URL"].as_str()?;
    let mut file = Candidate::new(Kind::Supplement, "crossref-components", url);
    file.label = Some(id);
    Some(file)
}

fn article_listings(bytes: &[u8], base: &Url, doi: &str, number: &str) -> Vec<Url> {
    let doc = Document::from(String::from_utf8_lossy(bytes).as_ref());
    if !doc
        .select("meta[name='citation_doi']")
        .nodes()
        .iter()
        .any(|node| {
            node.attr("content")
                .is_some_and(|id| id.trim().eq_ignore_ascii_case(doi))
        })
    {
        return vec![];
    }
    let prefix = format!("/articles/view/{number}/sd/");
    let mut seen = HashSet::new();
    doc.select("a[href]")
        .nodes()
        .iter()
        .filter_map(|node| base.join(&node.attr("href")?).ok())
        .filter(|url| {
            url.origin() == base.origin()
                && url.path().strip_prefix(&prefix).is_some_and(digits)
                && seen.insert(url.path().to_owned())
        })
        .take(6)
        .collect()
}

fn jci_file(file: &Url, number: &str) -> bool {
    let fields = file.path().split('/').collect::<Vec<_>>();
    match (file.host_str(), fields.as_slice()) {
        (Some("www.jci.org"), ["", "articles", "view", id, "sd", ext, "render", n]) => {
            *id == number
                && digits(n)
                && !ext.is_empty()
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        }
        (Some("dm5migu4zj3pb.cloudfront.net"), ["", "manuscripts", folder, id, name]) => {
            *id == number
                && digits(folder)
                && name
                    .to_ascii_lowercase()
                    .starts_with(&format!("jci{number}.sd"))
                && name.matches('.').count() >= 2
        }
        _ => false,
    }
}

async fn jci(
    http: &mut Session,
    doi: &str,
    number: &str,
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
) {
    let Ok(base) = Url::parse(&format!("https://www.jci.org/articles/view/{number}")) else {
        return;
    };
    let Ok(page) = http.get("jci", base.as_str(), "text/html", 6 * MIB).await else {
        return;
    };
    for listing in article_listings(&page.bytes, &base, doi, number) {
        let Ok(page) = http
            .get("jci", listing.as_str(), "text/html", 2 * MIB)
            .await
        else {
            continue;
        };
        for href in super::hrefs(&page.bytes) {
            if let Ok(file) = listing.join(&href) {
                if jci_file(&file, number) {
                    push(out, seen, Candidate::new(Kind::Supplement, "jci", file));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_article_owned_jci_files_and_supplement_components() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            match url.path(){
            "/articles/view/123"=>(200,"text/html", br#"<meta name="citation_doi" content="10.1172/JCI123"><a href="/articles/view/123/sd/1">Data</a><a href="/articles/view/456/sd/2">Other</a>"#),
            "/articles/view/123/sd/1"=>(200,"text/html",br#"<a href="/articles/view/123/sd/pdf/render/5">PDF</a><a href="https://dm5migu4zj3pb.cloudfront.net/manuscripts/100/123/JCI123.sd1.xlsx">Data</a><a href="https://dm5migu4zj3pb.cloudfront.net/manuscripts/100/123/JCI456.sd1.tsv">Wrong file</a>"#),
            "/works"=>(200,"application/json",br#"{"message":{"items":[{"type":"component","DOI":"10.1172/jci123.s001","resource":{"primary":{"URL":"https://example.org/data.csv"}}},{"type":"component","DOI":"10.1172/jci123.t001","resource":{"primary":{"URL":"https://example.org/table.png"}}},{"type":"component","DOI":"10.1172/jci456.s001","resource":{"primary":{"URL":"https://example.org/other.csv"}}}]}}"#),
            _=>panic!("unexpected request {url}")
        }
        });
        let mut out = vec![];
        let record = crate::parse_identifier("10.1172/JCI123").unwrap();
        related(&mut http, &record, &mut out).await;
        assert_eq!(out.len(), 3);
        assert!(out[0].url.ends_with("/render/5"));
        assert!(out[1].url.ends_with(".sd1.xlsx"));
        assert!(out[2].url.ends_with("data.csv"));
    }
}
