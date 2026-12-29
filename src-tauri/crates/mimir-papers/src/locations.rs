//! Secondary work locations. A lookup result is not proof of identity.
use crate::resolve::{add_candidate, kind_for_url, matches_doi, public_input};
use crate::{http, Candidate, Kind, Record, Session};
use serde_json::Value;

/// The contact belongs to the local operator. Do not accept it from an
/// agent, invent a contact, or put it in a request manifest or a candidate.
pub(crate) async fn unpaywall(http: &mut Session, record: &Record) -> Vec<Candidate> {
    #[cfg(test)]
    if http.replay.is_some() {
        return vec![];
    }
    let (Some(doi), Ok(contact)) = (
        record.doi.as_deref(),
        std::env::var("MIMIR_UNPAYWALL_EMAIL"),
    ) else {
        return vec![];
    };
    if contact.len() > 254
        || !contact.split_once('@').is_some_and(|(user, domain)| {
            !user.is_empty() && domain.contains('.') && !domain.contains('@')
        })
        || contact.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return vec![];
    }
    let url = format!(
        "https://api.unpaywall.org/v2/{doi}?email={}",
        crate::encode(&contact)
    );
    let Ok(reply) = http.lookup("unpaywall-metadata", &url, 4 * http::MIB).await else {
        return vec![];
    };
    let Ok(data) = serde_json::from_slice::<Value>(&reply.bytes) else {
        return vec![];
    };
    if !matches_doi(&data, doi) || data["is_oa"] != true {
        return vec![];
    }
    oa_locations(&data)
}

fn oa_locations(data: &Value) -> Vec<Candidate> {
    let mut links = vec![];
    for loc in std::iter::once(&data["best_oa_location"])
        .chain(data["oa_locations"].as_array().into_iter().flatten())
        .take(32)
    {
        let version = loc["version"].as_str().filter(|v| {
            matches!(
                *v,
                "publishedVersion" | "acceptedVersion" | "submittedVersion"
            )
        });
        for field in ["url_for_pdf", "url_for_landing_page", "url"] {
            let Some(url) = loc[field].as_str() else {
                continue;
            };
            let kind = if field == "url_for_pdf" {
                Kind::Pdf
            } else {
                kind_for_url(url)
            };
            let mut link = Candidate::new(kind, "unpaywall", url);
            link.version = version.map(str::to_owned);
            link.license = loc["license"]
                .as_str()
                .filter(|s| s.len() <= 256)
                .map(str::to_owned);
            add_candidate(&mut links, link);
        }
    }
    links.sort_by_key(|l| match l.version.as_deref() {
        Some("publishedVersion") => 0,
        Some("acceptedVersion") => 1,
        Some("submittedVersion") => 3,
        _ => 2,
    });
    links
}

/// CORE can return several papers for a DOI search. Require an explicit
/// match. Do not use the flattened fullText field as tabular evidence.
pub(crate) async fn core(http: &mut Session, record: &Record) -> Vec<Candidate> {
    let Some(doi) = record.doi.as_deref() else {
        return vec![];
    };
    let query = crate::encode(&format!("doi:\"{doi}\""));
    let url = format!("https://api.core.ac.uk/v3/search/works/?q={query}&limit=3");
    let Ok(data) = http.json("core", &url).await else {
        return vec![];
    };
    data["results"]
        .as_array()
        .into_iter()
        .flatten()
        .take(3)
        .filter(|w| matches_doi(w, doi))
        .filter_map(|work| {
            let url = public_input(work["downloadUrl"].as_str()?)?;
            Some(Candidate::new(Kind::Pdf, "core", url))
        })
        .collect()
}

/// Crossref supplies the PII in alternative-id even when link[] is empty.
/// Only use the fixed public API. The XML and PDF entitlements can differ.
pub(crate) fn elsevier(work: &Value) -> Vec<Candidate> {
    let Some(pii) = work["alternative-id"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|s| {
            s.len() == 17
                && s.starts_with('S')
                && s.as_bytes()[1..16].iter().all(u8::is_ascii_digit)
                && s.as_bytes()[16].is_ascii_alphanumeric()
        })
    else {
        return vec![];
    };
    let base = format!("https://api.elsevier.com/content/article/pii/{pii}");
    vec![
        Candidate::new(
            Kind::Xml,
            "elsevier-pii",
            format!("{base}?httpAccept=text%2Fxml"),
        ),
        Candidate::new(
            Kind::Pdf,
            "elsevier-pii",
            format!("{base}?httpAccept=application%2Fpdf"),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn publisher_and_repository_locations_remain_distinct_and_ranked() {
        let links = oa_locations(
            &json!({"best_oa_location":{"url":"https://arxiv.org/pdf/1706.03762.pdf","version":"submittedVersion"},"oa_locations":[{"url_for_pdf":"https://arxiv.org/pdf/1706.03762.pdf"},{"url_for_pdf":"https://publisher.example/a.pdf","version":"publishedVersion","url":"https://publisher.example/a.pdf","license":"cc-by"},{"url":"https://repository.example/a.xml","version":"acceptedVersion"},{"url":"https://localhost:9000/private"}]}),
        );
        assert_eq!(links.len(), 3);
        assert_eq!(links[0].license.as_deref(), Some("cc-by"));
        assert_eq!(links[1].kind, Kind::Xml);
        assert_eq!(links[2].version.as_deref(), Some("submittedVersion"));
    }
    #[tokio::test]
    async fn core_never_takes_an_unmatched_hit_or_flattened_text() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| {
            (200,"application/json",br#"{"results":[{"doi":"10.1234/other","downloadUrl":"https://example.org/other"},{"doi":"10.1234/requested","downloadUrl":"http://example.org/own"},{"doi":"10.1234/requested","fullText":"not a structured table"}]}"#)
        });
        let links = core(
            &mut http,
            &crate::parse_identifier("10.1234/requested").unwrap(),
        )
        .await;
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://example.org/own");
    }
    #[test]
    fn pii_never_becomes_a_host_or_query() {
        assert!(elsevier(&json!({"alternative-id":["S123456789012345/"]})).is_empty());
        assert_eq!(
            elsevier(&json!({"alternative-id":["S0048969719320820"]})).len(),
            2
        );
    }
}
