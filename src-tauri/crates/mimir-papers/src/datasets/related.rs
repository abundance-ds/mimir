//! Forward links adapted from fetchpdf's supplement_graph. An index can
//! report citations as well as an article's own data. Do not equate the two.
use super::{
    claims_article, deposit_key, normalize_doi, repository_deposit, Deposit, Record, Session,
};
use serde_json::Value;
use std::collections::HashSet;

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn id(value: &Value) -> Option<String> {
    if !value["IDScheme"].as_str()?.eq_ignore_ascii_case("doi") {
        return None;
    }
    normalize_doi(value["ID"].as_str()?)
}

fn index_target(link: &Value, article: &str) -> Option<(String, bool)> {
    let mut sources = items(&link["source"]["Identifier"]).filter_map(id);
    if sources.next().is_some_and(|s| s != article) {
        return None;
    }
    let doi = items(&link["target"]["Identifier"]).find_map(id)?;
    let rel = &link["RelationshipType"];
    let relation = rel["SubType"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| rel["Name"].as_str())
        .unwrap_or_default();
    let owned = matches!(
        relation.to_ascii_lowercase().as_str(),
        "issupplementto" | "issupplementedby" | "haspart" | "ispartof"
    );
    Some((doi, owned))
}

pub(super) async fn extend(
    http: &mut Session,
    record: &Record,
    article: &str,
    deposits: &mut Vec<(Deposit, String)>,
) {
    let mut targets = Vec::new();
    for kind in ["dataset", "software"] {
        let url = format!(
            "https://api.scholexplorer.openaire.eu/v3/Links?sourcePid={}&targetType={kind}",
            crate::encode(article)
        );
        if let Ok(payload) = http.json("scholexplorer", &url).await {
            targets.extend(
                items(&payload["result"])
                    .take(100)
                    .filter_map(|link| index_target(link, article))
                    .map(|(doi, owned)| (doi, owned, "scholexplorer")),
            );
        }
    }
    if let Some(pmid) = &record.pmid {
        let url = format!(
            "https://www.ebi.ac.uk/europepmc/webservices/rest/MED/{pmid}/datalinks?format=json"
        );
        if let Ok(payload) = http.json("europe-pmc-datalinks", &url).await {
            let links = items(&payload["dataLinkList"]["Category"])
                .flat_map(|category| items(&category["Section"]))
                .flat_map(|section| items(&section["Linklist"]["Link"]));
            targets.extend(
                links
                    .take(200)
                    .filter_map(|link| id(&link["Target"]["Identifier"]))
                    .map(|doi| (doi, false, "europe-pmc-datalinks")),
            );
        }
    }
    // Prefer explicit supplement relationships. Bound extra metadata checks
    // so a long list of cited datasets cannot use the entire download quota.
    targets.sort_by_key(|(_, owned, _)| !owned);
    let mut seen: HashSet<_> = deposits.iter().map(|(d, _)| deposit_key(d)).collect();
    let mut checks = 0;
    for (doi, owned, source) in targets {
        if deposits.len() >= super::MAX_LINKS {
            break;
        }
        let Some(deposit) = repository_deposit(&doi) else {
            continue;
        };
        if doi == article || !seen.insert(deposit_key(&deposit)) {
            continue;
        }
        if !owned {
            if checks >= 4 {
                break;
            }
            checks += 1;
            let url = format!("https://api.datacite.org/dois/{}", crate::encode(&doi));
            let Ok(work) = http.json("datacite-ownership", &url).await else {
                continue;
            };
            let attributes = &work["data"]["attributes"];
            if attributes["doi"]
                .as_str()
                .and_then(normalize_doi)
                .as_deref()
                != Some(&doi)
                || !claims_article(attributes, article)
            {
                continue;
            }
        }
        deposits.push((deposit, source.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn deduplicates_deposits_and_checks_citations_against_the_owning_article() {
        let mut http = Session::new().unwrap();
        http.replay = Some(|url| {
            match url.path(){
            "/v3/Links" => (200,"application/json",br#"{"result":[{"target":{"Identifier":[{"IDScheme":"doi","ID":"10.5281/zenodo.10001"}]},"RelationshipType":{"SubType":"IsSupplementedBy"}},{"target":{"Identifier":[{"IDScheme":"doi","ID":"10.5281/zenodo.10002"}]},"RelationshipType":{"Name":"Cites"}}]}"#),
            "/europepmc/webservices/rest/MED/123/datalinks" =>(200,"application/json",br#"{"dataLinkList":{"Category":[{"Section":[{"Linklist":{"Link":[{"Target":{"Identifier":{"IDScheme":"DOI","ID":"10.5281/zenodo.10003"}}}]}}]}]}}"#),
            "/dois/10.5281%2Fzenodo.10002"=>(200,"application/json",br#"{"data":{"attributes":{"doi":"10.5281/zenodo.10002","relatedIdentifiers":[{"relatedIdentifier":"10.1234/other","relationType":"IsSupplementTo"}]}}}"#),
            "/dois/10.5281%2Fzenodo.10003"=>(200,"application/json",br#"{"data":{"attributes":{"doi":"10.5281/zenodo.10003","relatedIdentifiers":[{"relatedIdentifier":"10.1234/this","relationType":"IsSupplementTo"}]}}}"#),
            _=>panic!("unexpected request {url}")
        }
        });
        let mut deposits = vec![];
        let record = Record {
            pmid: Some("123".into()),
            ..Default::default()
        };
        extend(&mut http, &record, "10.1234/this", &mut deposits).await;
        assert_eq!(
            deposits
                .iter()
                .map(|(d, _)| d.id.as_str())
                .collect::<Vec<_>>(),
            ["10001", "10003"]
        );
        assert_eq!(http.attempts.len(), 5);
    }
}
