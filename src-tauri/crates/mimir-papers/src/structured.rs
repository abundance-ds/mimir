//! Versioned structured sources adapted from fetchpdf's preprint and
//! epmc_repo sources. Neither a repository revision nor a preprint version
//! number is evidence of a published version of record.
use crate::{Candidate, Kind, Record, Session};
use serde_json::Value;
use url::Url;

pub(crate) struct Preprint {
    pub server: &'static str,
    pub version: u32,
    pub links: Vec<Candidate>,
}

fn version(value: &Value) -> Option<u32> {
    let v = value.as_f64().or_else(|| value.as_str()?.parse().ok())?;
    (v.fract() == 0.0 && (1.0..=999.0).contains(&v)).then_some(v as u32)
}

pub(crate) async fn preprint(http: &mut Session, record: &Record) -> Option<Preprint> {
    let doi = record
        .doi
        .as_deref()
        .filter(|d| d.starts_with("10.1101/"))?;
    for server in ["biorxiv", "medrxiv"] {
        let url = format!("https://api.biorxiv.org/details/{server}/{doi}");
        let Ok(payload) = http.json("preprint_metadata", &url).await else {
            continue;
        };
        let Some((version, row)) = payload["collection"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["doi"]
                    .as_str()
                    .is_some_and(|id| id.eq_ignore_ascii_case(doi))
            })
            .filter_map(|row| Some((version(&row["version"])?, row)))
            .max_by_key(|(v, _)| *v)
        else {
            continue;
        };
        let host = format!("www.{server}.org");
        let stem = format!("https://{host}/content/{doi}v{version}");
        let mut links = vec![];
        if let Some(mut xml) = row["jatsxml"].as_str().and_then(|s| Url::parse(s).ok()) {
            if xml.scheme() == "http" {
                let _ = xml.set_scheme("https");
            }
            if xml.domain() == Some(&host) && crate::http::check(&xml).is_ok() {
                links.push(Candidate::new(Kind::Xml, server, xml));
            }
        }
        links.push(Candidate::new(Kind::Html, server, format!("{stem}.full")));
        links.push(Candidate::new(
            Kind::Pdf,
            server,
            format!("{stem}.full.pdf"),
        ));
        for link in &mut links {
            link.version = Some("submittedVersion".into());
            link.label = Some(format!("{server} v{version}"));
            link.license = row["license"]
                .as_str()
                .filter(|s| s.len() <= 1024)
                .map(str::to_owned);
        }
        return Some(Preprint {
            server,
            version,
            links,
        });
    }
    None
}

pub(crate) async fn europe_pmc(http: &mut Session, pmcid: &str) -> Vec<Candidate> {
    let base = format!("https://europepmc.org/api/fulltextRepo?pmcId={pmcid}");
    let Ok(data) = http
        .json("epmc-repo", &format!("{base}&type=METADATA"))
        .await
    else {
        return vec![];
    };
    if data["pmcId"]
        .as_str()
        .is_some_and(|id| !id.eq_ignore_ascii_case(pmcid))
    {
        return vec![];
    }
    let revision = version(&data["version"]).unwrap_or(1);
    let mut names = data["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "xml")
        .filter_map(|item| item["filename"].as_str())
        .filter(|name| {
            name.len() <= 256
                && name.ends_with(".xml")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        })
        .take(128)
        .collect::<Vec<_>>();
    names.sort_by_key(|name| {
        if name.ends_with(".ssnex.xml") {
            0
        } else if name.ends_with(".ssnexlite.xml") {
            1
        } else {
            2
        }
    });
    names
        .into_iter()
        .take(3)
        .map(|name| {
            let url = format!(
                "{base}&type=FILE&fileName={name}&mimeType=application%2Fxml&version={revision}"
            );
            let mut link = Candidate::new(Kind::Xml, "epmc-repo", url);
            link.label = Some(format!("{pmcid} revision {revision}: {name}"));
            link
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn uses_the_latest_matching_preprint_on_the_correct_server() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            match url.path(){
            "/details/biorxiv/10.1101/1234"=>(200,"application/json",br#"{"collection":[{"doi":"10.1101/5678","version":9}]}"#),
            "/details/medrxiv/10.1101/1234"=>(200,"application/json",br#"{"collection":[{"doi":"10.1101/1234","version":"2","jatsxml":"http://www.medrxiv.org/content/10.1101/1234v2.xml","license":"cc-by"},{"doi":"10.1101/1234","version":1}]}"#),
            _=>panic!("unexpected request {url}")
        }
        });
        let record = crate::parse_identifier("10.1101/1234").unwrap();
        let result = preprint(&mut http, &record).await.unwrap();
        assert_eq!((result.server, result.version), ("medrxiv", 2));
        assert_eq!(
            result.links[0].url,
            "https://www.medrxiv.org/content/10.1101/1234v2.xml"
        );
        assert_eq!(result.links[0].license.as_deref(), Some("cc-by"));
        assert!(result
            .links
            .iter()
            .all(|c| c.version.as_deref() == Some("submittedVersion")));
    }

    #[tokio::test]
    async fn manifest_order_version_and_filenames() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|_| {
            (200,"application/json",br#"{"version":"3.0","files":[{"type":"xml","filename":"../bad.xml"},{"type":"xml","filename":"lite.ssnexlite.xml"},{"type":"xml","filename":"paper.ssnex.xml"}]}"#)
        });
        let links = europe_pmc(&mut http, "PMC12345").await;
        assert_eq!(links.len(), 2);
        assert!(links[0].url.contains("fileName=paper.ssnex.xml"));
        assert!(links[0].url.ends_with("version=3"));
        assert!(links[0].version.is_none());
    }
}
