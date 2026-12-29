use super::presentation::{self, CONTEXT_CHARS, PRIVATE_WARNING};
use super::{GraphNode, GraphNodeSummary, GraphQuery, GraphRelation, GraphRuntime, GraphScopeKind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashSet, VecDeque};

const DEFAULT_CONTEXT_NODES: usize = 12;
const MAX_CONTEXT_NODES: usize = 40;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphContextRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_id: Option<String>,
    #[serde(default)]
    pub scope_ids: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_nodes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphContextPack {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus_id: Option<String>,
    pub scope_ids: Vec<String>,
    pub nodes: Vec<GraphContextNode>,
    pub markdown: String,
    pub total_visible_nodes: usize,
    pub omitted_nodes: usize,
    pub sensitive_nodes_redacted: usize,
    pub truncated_bodies: usize,
    /// Original size lets Pi weight several independently bounded snapshots.
    #[serde(default)]
    pub untruncated_chars: usize,
    pub graph_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphContextNode {
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default, alias = "summary")]
    pub description: String,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    pub scope_id: String,
    pub scope_kind: GraphScopeKind,
    pub source_path: String,
    pub source_revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_excerpt: Option<String>,
    #[serde(default)]
    pub relations: Vec<GraphRelation>,
    #[serde(default)]
    pub properties: Map<String, Value>,
    pub redacted: bool,
}

impl GraphRuntime {
    pub fn context(&self, request: GraphContextRequest) -> Result<GraphContextPack, String> {
        let max_nodes = request
            .max_nodes
            .unwrap_or(DEFAULT_CONTEXT_NODES)
            .clamp(1, MAX_CONTEXT_NODES);
        let catalog = self.query(&GraphQuery {
            scope_ids: request.scope_ids.clone(),
            limit: 500,
            ..GraphQuery::default()
        })?;
        // Membership is not bounded by the first list page. The context body
        // budget remains small even when its focus is an older graph entry.
        let visible_ids = self
            .visible_ids(&request.scope_ids)?
            .into_iter()
            .collect::<HashSet<_>>();
        let selected = select_context_nodes(
            self,
            request.focus_id.as_deref(),
            &request.scope_ids,
            &catalog.items,
            &visible_ids,
            max_nodes,
        )?;

        let mut nodes: Vec<GraphContextNode> = Vec::new();
        let mut headings = Vec::new();
        let focused = request
            .focus_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty());
        for id in selected {
            let Some(mut node) = self.get(&id)? else {
                continue;
            };
            if !request.scope_ids.is_empty()
                && !request.scope_ids.contains(&node.provenance.scope_id)
            {
                return Err("Graph entry moved outside the selected scopes.".into());
            }
            let related = focused && !nodes.is_empty();
            let hidden = sensitive(&node);
            let mut body = String::new();
            let mut heading = if hidden {
                "[Sensitive Graph entry redacted.]".into()
            } else if related {
                let listing =
                    presentation::listing(&node.title, &node.id, &node.kind, &node.description);
                let relation = nodes[0]
                    .relations
                    .iter()
                    .find(|edge| edge.target == id && edge.relation != "references");
                match relation {
                    Some(edge) => format!("{listing} ({})", edge.relation.replace('_', " ")),
                    None => listing,
                }
            } else {
                body = presentation::body(&node);
                presentation::heading(self, &node, &body, max_nodes == 1 || !focused)?
            };
            if related && nodes.len() == 1 {
                heading = format!("## Related\n\n{heading}");
            }
            headings.push(heading);
            // Keep the effective edges in the structured result, not a second
            // list of body-derived IDs in the Markdown.
            if !hidden {
                node.relations = self.effective_relations(&id)?;
            }
            nodes.push(context_node(node, &visible_ids, body, hidden));
        }
        let status = self.open_result()?;
        let sensitive_nodes_redacted = nodes.iter().filter(|n| n.redacted).count();
        let (markdown, truncated_bodies, untruncated_chars) =
            render_context_markdown(&mut nodes, headings);
        Ok(GraphContextPack {
            focus_id: request.focus_id,
            scope_ids: request.scope_ids.into_iter().collect(),
            omitted_nodes: catalog.total.saturating_sub(nodes.len()),
            total_visible_nodes: catalog.total,
            sensitive_nodes_redacted,
            truncated_bodies,
            untruncated_chars,
            graph_revision: status.graph_revision,
            nodes,
            markdown,
        })
    }
}

fn select_context_nodes(
    runtime: &GraphRuntime,
    focus_id: Option<&str>,
    scope_ids: &BTreeSet<String>,
    catalog: &[GraphNodeSummary],
    visible_ids: &HashSet<String>,
    limit: usize,
) -> Result<Vec<String>, String> {
    let Some(focus_id) = focus_id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(catalog
            .iter()
            .take(limit)
            .map(|node| node.id.clone())
            .collect());
    };
    if !visible_ids.contains(focus_id) {
        return Err(format!(
            "Graph context focus is missing or outside the selected scopes: {focus_id}"
        ));
    }

    let mut selected = Vec::new();
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([focus_id.to_string()]);
    while let Some(id) = queue.pop_front() {
        if !visited.insert(id.clone()) {
            continue;
        }
        selected.push(id.clone());
        if selected.len() >= limit {
            break;
        }
        for neighbor in runtime.neighbors(&id, scope_ids)? {
            if visible_ids.contains(&neighbor.node.id) && !visited.contains(&neighbor.node.id) {
                queue.push_back(neighbor.node.id);
            }
        }
    }
    Ok(selected)
}

pub(super) fn sensitive(node: &GraphNode) -> bool {
    node.kind == "record" || node.properties.get("sensitive").and_then(Value::as_bool) == Some(true)
}

fn context_node(
    node: GraphNode,
    visible_ids: &HashSet<String>,
    body: String,
    sensitive: bool,
) -> GraphContextNode {
    if sensitive {
        return GraphContextNode {
            id: node.id,
            kind: node.kind,
            title: "[sensitive record redacted]".into(),
            description: String::new(),
            tags: Vec::new(),
            status: None,
            priority: None,
            scope_id: node.provenance.scope_id,
            scope_kind: node.provenance.scope_kind,
            source_path: node.provenance.source_path,
            source_revision: node.provenance.source_revision,
            body_excerpt: None,
            relations: Vec::new(),
            properties: Map::new(),
            redacted: true,
        };
    }

    let body_excerpt = (!body.is_empty()).then_some(body);
    let status = node.status().map(str::to_string);
    let priority = node.priority().map(str::to_string);
    GraphContextNode {
        id: node.id,
        kind: node.kind,
        title: node.title,
        description: node.description,
        tags: node.tags,
        status,
        priority,
        scope_id: node.provenance.scope_id,
        scope_kind: node.provenance.scope_kind,
        source_path: node.provenance.source_path,
        source_revision: node.provenance.source_revision,
        body_excerpt,
        relations: node
            .relations
            .into_iter()
            .filter(|relation| visible_ids.contains(&relation.target))
            .collect(),
        properties: safe_properties(node.properties),
        redacted: false,
    }
}

fn safe_properties(properties: Map<String, Value>) -> Map<String, Value> {
    properties
        .into_iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "sensitive" | "secret" | "token" | "apiKey" | "home"
            )
        })
        .collect()
}

fn render_context_markdown(
    nodes: &mut [GraphContextNode],
    headings: Vec<String>,
) -> (String, usize, usize) {
    let warning = if nodes
        .iter()
        .any(|n| n.scope_kind == GraphScopeKind::Private)
    {
        format!("> {PRIVATE_WARNING}\n\n")
    } else {
        String::new()
    };
    let available = CONTEXT_CHARS - warning.chars().count() - nodes.len().saturating_sub(1) * 2;
    let lengths: Vec<_> = nodes
        .iter()
        .zip(&headings)
        .map(|(node, heading)| {
            heading.chars().count()
                + node
                    .body_excerpt
                    .as_ref()
                    .map_or(0, |s| s.chars().count() + 2)
        })
        .collect();
    let budgets = presentation::shares(&lengths, available);
    let mut sections = Vec::new();
    let mut truncated = 0;
    for (i, (node, mut heading)) in nodes.iter_mut().zip(headings).enumerate() {
        let shortened = lengths[i] > budgets[i];
        let notice = if shortened {
            truncated += 1;
            format!(
                "\n\n[Truncated. Read the full entry with graph_get: {}.]",
                node.id
            )
        } else {
            String::new()
        };
        let limit = budgets[i].saturating_sub(notice.chars().count());
        if shortened {
            let body_limit = limit.saturating_sub(heading.chars().count() + 2);
            heading = presentation::excerpt(&heading, limit).to_string();
            node.body_excerpt = node.body_excerpt.take().and_then(|body| {
                let text = presentation::excerpt(&body, body_limit);
                (!text.is_empty()).then(|| text.to_string())
            });
        }
        if let Some(body) = &node.body_excerpt {
            heading.push_str("\n\n");
            heading.push_str(body);
        }
        heading.push_str(&notice);
        sections.push(heading);
    }
    let untruncated_chars = lengths.iter().sum::<usize>() + CONTEXT_CHARS - available;
    (
        warning + &sections.join("\n\n"),
        truncated,
        untruncated_chars,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::business_graph::{GraphScopeKind, GraphSourceRoot};
    use std::path::PathBuf;

    fn golden_runtime() -> GraphRuntime {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("business-graph");
        GraphRuntime::from_roots(vec![GraphSourceRoot::new(
            "project:golden",
            GraphScopeKind::Project,
            root,
        )])
    }

    #[test]
    fn inclusion_budget_keeps_short_entries_and_shares_the_rest() {
        let lengths = [2_000, 30_000, 60_000];
        assert_eq!(
            presentation::shares(&lengths, 72_000),
            [2_000, 23_333, 46_667]
        );
        assert_eq!(presentation::shares(&[60_000], 72_000), [60_000]);
        assert_eq!(
            presentation::shares(&[4_000, 50_000], 72_000),
            [4_000, 50_000]
        );
    }

    #[test]
    fn builds_bounded_traversal_context_with_provenance() {
        let context = golden_runtime()
            .context(GraphContextRequest {
                focus_id: Some("project-atlas".into()),
                max_nodes: Some(4),
                ..GraphContextRequest::default()
            })
            .unwrap();
        assert_eq!(context.nodes[0].id, "project-atlas");
        assert_eq!(context.nodes.len(), 4);
        assert_eq!(context.nodes[0].scope_id, "project:golden");
        assert!(context.markdown.starts_with("# "));
        assert!(context.markdown.contains("## Related"));
        assert!(context.omitted_nodes > 0);
    }

    #[test]
    fn redacts_sensitive_records_from_agent_ready_context() {
        let context = golden_runtime()
            .context(GraphContextRequest {
                focus_id: Some("record-contract".into()),
                max_nodes: Some(3),
                ..GraphContextRequest::default()
            })
            .unwrap();
        let record = context
            .nodes
            .iter()
            .find(|node| node.id == "record-contract")
            .unwrap();
        assert!(record.redacted);
        assert_eq!(record.title, "[sensitive record redacted]");
        assert!(record.body_excerpt.is_none());
        assert!(record.properties.is_empty());
        assert_eq!(context.sensitive_nodes_redacted, 1);
        assert!(!context.markdown.contains("administrative record"));
    }

    #[test]
    fn rejects_focus_nodes_outside_selected_physical_scopes() {
        let error = golden_runtime()
            .context(GraphContextRequest {
                focus_id: Some("project-atlas".into()),
                scope_ids: BTreeSet::from(["team:main".into()]),
                max_nodes: None,
            })
            .unwrap_err();
        assert!(error.contains("outside the selected scopes"));
    }
}
