//! Agent-facing Markdown. Source identity, revisions and edit data stay in structured results.
use super::{GraphNode, GraphNodeSummary, GraphRuntime, GraphScopeKind};
use serde_json::{Map, Value};

pub(super) const CONTEXT_CHARS: usize = 72_000;
pub(super) const PRIVATE_WARNING: &str =
    "Private scope: do not put this data in another scope unless the user asked.";

fn inline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn link(title: &str, id: &str) -> String {
    let title = inline(title)
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    format!("[{title}](mimir://graph/{id})")
}

pub(super) fn listing(title: &str, id: &str, kind: &str, description: &str) -> String {
    let mut line = format!("- {} · {}", link(title, id), inline(kind));
    if !description.trim().is_empty() {
        line.push_str(" — ");
        line.push_str(&inline(description));
    }
    line
}

pub(super) fn search_results(items: &[GraphNodeSummary], offset: usize, total: usize) -> String {
    let mut rows: Vec<_> = items
        .iter()
        .map(|n| listing(&n.title, &n.id, &n.kind, &n.description))
        .collect();
    if rows.is_empty() {
        return "No matching Graph entries.".into();
    }
    if items.len() < total {
        rows.push(format!(
            "\nShowing {}–{} of {total}.",
            offset + 1,
            offset + items.len()
        ));
    }
    rows.join("\n")
}

fn body(node: &GraphNode) -> String {
    let canvas = super::project_home::canvas(node);
    if canvas.is_empty() {
        node.body.clone()
    } else {
        format!(
            "## Team canvas\n\n{canvas}\n\n## Project context\n\n{}",
            node.body
        )
    }
}

// Apply the same projection to Markdown and structured context, never to
// stored entries or the explicit graph_get JSON used for edits.
pub(super) fn redact_properties(properties: &mut Map<String, Value>) {
    fn visible(value: &mut Value) -> bool {
        match value {
            Value::Object(fields) => {
                if fields.get("sensitive").and_then(Value::as_bool) == Some(true) {
                    return false;
                }
                redact_properties(fields);
            }
            Value::Array(rows) => rows.retain_mut(visible),
            _ => {}
        }
        true
    }
    properties.retain(|key, value| {
        !matches!(
            key.as_str(),
            "sensitive" | "secret" | "token" | "apiKey" | "home"
        ) && visible(value)
    });
}

// Keep user-authored fields (including resource paths and time rows), not
// application bookkeeping. Never open a linked document to render a field.
fn field(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Object(map) => map
            .iter()
            .filter_map(|(key, value)| {
                let text = field(value);
                (!text.is_empty()).then(|| format!("{key}: {text}"))
            })
            .collect::<Vec<_>>()
            .join(" · "),
        Value::Array(values) => values.iter().map(field).collect::<Vec<_>>().join("; "),
        _ => value.to_string(),
    }
}

// Use a disposable node. Extract the Project canvas before removing the
// internal home object, then render only the properties safe for context.
pub(super) fn entry(
    runtime: &GraphRuntime,
    node: &mut GraphNode,
    include_links: bool,
) -> Result<(String, String), String> {
    let body = body(node);
    redact_properties(&mut node.properties);
    let scope = match node.provenance.scope_kind {
        GraphScopeKind::Private => "Private",
        GraphScopeKind::Team => "Team",
        GraphScopeKind::Project => "Workspace",
    };
    let mut parts = vec![format!(
        "# {} · {} · {scope}",
        inline(&node.title),
        inline(&node.kind)
    )];
    let description = node.description.trim();
    // Scribe uses the opening bullet as its description. Keep the original text once.
    let opening = body
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with('#'))
        .unwrap_or_default()
        .trim_start_matches(['-', '*', '•', ' ']);
    if !description.is_empty()
        && !opening.starts_with(description)
        && !body.trim_start().starts_with(description)
    {
        parts.push(description.to_owned());
    }
    let mut fields = Vec::new();
    if !node.tags.is_empty() {
        fields.push(format!("- Tags: {}", node.tags.join(", ")));
    }
    for (key, value) in &node.properties {
        if matches!(
            key.as_str(),
            "labels"
                | "rank"
                | "sourceMeetingId"
                | "sourceSummaryHash"
                | "sourcePath"
                | "sourceRevision"
                | "graphRevision"
                | "scribeId"
                | "teamMember"
        ) {
            continue;
        }
        if key == "legacyProject"
            && node.relations.iter().any(|edge| {
                edge.relation == "part_of" && Some(edge.target.as_str()) == value.as_str()
            })
        {
            continue;
        }
        let key = match key.as_str() {
            "legacyProject" => "Project",
            "legacyAssignee" => "Assignee",
            "dueDate" => "Due date",
            "projectStatus" => "Project status",
            "waitingFor" => "Waiting for",
            "projectType" => "Project type",
            "projectCategory" => "Project category",
            other => other,
        };
        if let Some(rows) = value.as_array().filter(|v| v.iter().any(Value::is_object)) {
            for text in rows.iter().map(field).filter(|text| !text.is_empty()) {
                fields.push(format!("- {key}: {text}"));
            }
        } else {
            let text = field(value);
            if !text.is_empty() {
                fields.push(format!("- {key}: {text}"));
            }
        }
    }
    if include_links {
        fields.extend(runtime.relation_labels(node)?);
    }
    if !fields.is_empty() {
        parts.push(fields.join("\n"));
    }
    Ok((parts.join("\n\n"), body))
}

// Same policy as Pi's inclusion allocator: protect entries that fit an equal
// share, then divide the remainder in proportion to the longer entries.
pub(super) fn shares(lengths: &[usize], limit: usize) -> Vec<usize> {
    let total: usize = lengths.iter().sum();
    if total <= limit {
        return lengths.to_vec();
    }
    let equal = limit / lengths.len();
    let short: usize = lengths.iter().filter(|&&n| n <= equal).sum();
    let mut weight = total - short;
    let mut remaining = limit - short;
    // Even an outlier must leave room for every other truncation notice.
    let minimum = equal.min(256);
    let mut large = lengths.iter().filter(|&&n| n > equal).count();
    lengths
        .iter()
        .map(|&len| {
            if len <= equal {
                return len;
            }
            let share = (remaining as u128 * len as u128 / weight as u128) as usize;
            large -= 1;
            let share = share.clamp(minimum, remaining - large * minimum);
            weight -= len;
            remaining -= share;
            share
        })
        .collect()
}

pub(super) fn excerpt(text: &str, limit: usize) -> &str {
    let Some((end, _)) = text.char_indices().nth(limit) else {
        return text;
    };
    let prefix = &text[..end];
    let tail = prefix
        .char_indices()
        .rev()
        .nth((limit / 5).min(1000))
        .map_or(0, |(index, _)| index);
    let last = &prefix[tail..];
    let cut = last
        .rfind("\n\n")
        .or_else(|| last.rfind(". ").map(|index| index + 1))
        .or_else(|| last.rfind(char::is_whitespace))
        .unwrap_or(last.len());
    prefix[..tail + cut].trim_end()
}
