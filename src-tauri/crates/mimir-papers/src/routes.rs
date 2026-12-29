//! Fixed publisher routes shared by the public downloader and the opt-in
//! browser flow. No article-supplied link can become a browser destination.
pub struct PublisherRoutes {
    pub host: &'static str,
    pub article: String,
    pub pdf: String,
}

pub fn publisher_routes(doi: &str) -> Option<PublisherRoutes> {
    let (prefix, suffix) = doi.split_once('/')?;
    if doi.len() > 512
        || !suffix
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.;():/".contains(&c))
        || suffix
            .split('/')
            .any(|value| matches!(value, "" | "." | ".."))
    {
        return None;
    }
    let host = match prefix {
        "10.1038" => "www.nature.com",
        "10.1007" | "10.1057" | "10.1140" | "10.1245" | "10.1186" => "link.springer.com",
        "10.1002" | "10.1111" | "10.1096" => "onlinelibrary.wiley.com",
        "10.1080" => "www.tandfonline.com",
        "10.1177" => "journals.sagepub.com",
        "10.1098" => "royalsocietypublishing.org",
        "10.1027" => "econtent.hogrefe.com",
        "10.1287" => "pubsonline.informs.org",
        "10.1073" => "www.pnas.org",
        "10.1126" => "www.science.org",
        "10.1200" => "ascopubs.org",
        "10.1161" => "www.ahajournals.org",
        "10.1152" => "journals.physiology.org",
        "10.1128" => "journals.asm.org",
        "10.1021" => "pubs.acs.org",
        "10.1055" => "www.thieme-connect.de",
        _ => return None,
    };
    let (landing, file) = match host {
        "www.nature.com" if !suffix.contains('/') => (
            format!("articles/{suffix}"),
            format!("articles/{suffix}.pdf"),
        ),
        "www.nature.com" => return None,
        "link.springer.com" => (format!("article/{doi}"), format!("content/pdf/{doi}.pdf")),
        "onlinelibrary.wiley.com" => (
            format!("doi/{doi}"),
            format!("doi/pdfdirect/{doi}?download=true"),
        ),
        "www.tandfonline.com" => (
            format!("doi/full/{doi}"),
            format!("doi/pdf/{doi}?download=true"),
        ),
        "www.thieme-connect.de" => (
            format!("products/ejournals/abstract/{doi}"),
            format!("products/ejournals/pdf/{doi}.pdf"),
        ),
        _ => (format!("doi/{doi}"), format!("doi/pdf/{doi}")),
    };
    Some(PublisherRoutes {
        host,
        article: format!("https://{host}/{landing}"),
        pdf: format!("https://{host}/{file}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publisher_hosts_are_not_taken_from_input() {
        for invalid in [
            "https://example.org",
            "10.1038/../login",
            "10.1038//host",
            "10.1111/a#b",
            "10.1002/doi%3f",
            "10.1111/p?q",
            "10.1234/abc",
        ] {
            assert!(publisher_routes(invalid).is_none());
        }
        let n = publisher_routes("10.1038/nature12373").unwrap();
        assert_eq!(n.pdf, "https://www.nature.com/articles/nature12373.pdf");
        let a = publisher_routes("10.1021/acs.orglett.1234").unwrap();
        assert_eq!(
            a.article,
            "https://pubs.acs.org/doi/10.1021/acs.orglett.1234"
        );
    }
}
