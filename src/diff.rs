//! What changed from one version of a graph to the next.
//!
//! - **Nodes** are matched by id: a diff puts each node that is new or changed, whole, and drops
//!   the id of each one gone.
//! - **Edges** have no id, so they are matched whole, by their canonical bytes: a diff puts each
//!   new edge and drops each one gone, and a changed edge is one dropped and one put.
//!
//! The store keeps a version whose parent it holds as just this (see [`crate::store`]), and
//! `import` and `log` say in a line what changed. A version is still named by SHA-512 of its whole
//! canonical bytes, so how it is kept never changes what it is.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::graph::{Edge, EdgeKind, Node, Version};
use crate::{Result, bail, canon};

/// What one version puts and drops to become the next.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diff {
    /// Nodes that are new or changed, whole, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub put_nodes: Vec<Node>,
    /// The ids of nodes that are gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop_nodes: Vec<String>,
    /// Edges that are new.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub put_edges: Vec<Edge>,
    /// Edges that are gone, as they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop_edges: Vec<Edge>,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.put_nodes.is_empty()
            && self.drop_nodes.is_empty()
            && self.put_edges.is_empty()
            && self.drop_edges.is_empty()
    }
}

/// A version's nodes, by id, and its edges: what a diff is taken between and applied to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: BTreeMap<String, Node>,
    pub edges: Vec<Edge>,
}

/// A node as its version's canonical bytes hold it: tags sorted, each once.
fn tidy(mut n: Node) -> Node {
    n.tags.sort();
    n.tags.dedup();
    n
}

impl Graph {
    /// A version's nodes and edges.
    pub fn of(v: Version) -> Graph {
        Graph {
            nodes: v
                .nodes
                .into_iter()
                .map(|n| (n.id.clone(), tidy(n)))
                .collect(),
            edges: v.edges,
        }
    }

    /// The version this graph is, under the given header.
    pub fn into_version(
        self,
        format: String,
        parent: Option<String>,
        created: String,
        source: Value,
    ) -> Version {
        Version {
            format,
            parent,
            created,
            source,
            nodes: self.nodes.into_values().collect(),
            edges: self.edges,
        }
    }

    /// What this graph puts and drops to become `new`.
    pub fn diff(&self, new: &Graph) -> Result<Diff> {
        let mut d = Diff::default();
        for (id, n) in &new.nodes {
            let same = match self.nodes.get(id) {
                // Bytes, not `==`: a number read as 38.0 and one read as 38 are the same number.
                Some(old) => canon::to_vec(old)? == canon::to_vec(n)?,
                None => false,
            };
            if !same {
                d.put_nodes.push(n.clone());
            }
        }
        d.drop_nodes = self
            .nodes
            .keys()
            .filter(|id| !new.nodes.contains_key(*id))
            .cloned()
            .collect();
        // Edges as a multiset of their canonical bytes, so twins are counted, not merged.
        let mut had: BTreeMap<Vec<u8>, Vec<&Edge>> = BTreeMap::new();
        for e in &self.edges {
            had.entry(canon::to_vec(e)?).or_default().push(e);
        }
        let mut put = Vec::new();
        for e in &new.edges {
            let bytes = canon::to_vec(e)?;
            if had.get_mut(&bytes).and_then(Vec::pop).is_none() {
                put.push((bytes, e));
            }
        }
        put.sort_by(|a, b| a.0.cmp(&b.0));
        d.put_edges = put.into_iter().map(|(_, e)| e.clone()).collect();
        d.drop_edges = had.into_values().flatten().cloned().collect();
        Ok(d)
    }

    /// Makes this graph the one `d` leads to. A diff that drops what isn't here is refused, and
    /// the graph is then left part-changed: throw it away.
    pub fn apply(&mut self, d: &Diff) -> Result<()> {
        for id in &d.drop_nodes {
            if self.nodes.remove(id).is_none() {
                bail!("it drops the node {id:?}, which isn't there");
            }
        }
        for n in &d.put_nodes {
            self.nodes.insert(n.id.clone(), tidy(n.clone()));
        }
        for gone in &d.drop_edges {
            let want = canon::to_vec(gone)?;
            let mut at = None;
            for (i, e) in self.edges.iter().enumerate() {
                if e.from == gone.from
                    && e.to == gone.to
                    && e.kind == gone.kind
                    && canon::to_vec(e)? == want
                {
                    at = Some(i);
                    break;
                }
            }
            match at {
                // The order of edges doesn't matter: a version's canonical bytes sort them.
                Some(i) => drop(self.edges.swap_remove(i)),
                None => bail!(
                    "it drops an edge {} → {} that isn't there",
                    gone.from,
                    gone.to
                ),
            }
        }
        self.edges.extend(d.put_edges.iter().cloned());
        Ok(())
    }

    /// How many nodes and edges `d` adds, changes and removes, said of this graph before it.
    pub fn count(&self, d: &Diff) -> Counts {
        let nodes_changed = d
            .put_nodes
            .iter()
            .filter(|n| self.nodes.contains_key(&n.id))
            .count();
        // An edge dropped and one put with the same ends, kind, relation and label is one changed.
        let mut dropped: BTreeMap<EdgeKey, usize> = BTreeMap::new();
        for e in &d.drop_edges {
            *dropped.entry(edge_key(e)).or_default() += 1;
        }
        let mut edges_changed = 0;
        for e in &d.put_edges {
            if let Some(n) = dropped.get_mut(&edge_key(e))
                && *n > 0
            {
                *n -= 1;
                edges_changed += 1;
            }
        }
        Counts {
            nodes_added: d.put_nodes.len() - nodes_changed,
            nodes_changed,
            nodes_removed: d.drop_nodes.len(),
            edges_added: d.put_edges.len() - edges_changed,
            edges_changed,
            edges_removed: d.drop_edges.len() - edges_changed,
        }
    }
}

/// What an edge is apart from its metadata: its ends, kind, relation and label.
type EdgeKey<'a> = (&'a str, &'a str, EdgeKind, Option<&'a str>, Option<&'a str>);

fn edge_key(e: &Edge) -> EdgeKey<'_> {
    (
        &e.from,
        &e.to,
        e.kind,
        e.relation.as_deref(),
        e.label.as_deref(),
    )
}

/// How many nodes and edges one version adds, changes and removes from the one before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub nodes_added: usize,
    pub nodes_changed: usize,
    pub nodes_removed: usize,
    pub edges_added: usize,
    pub edges_changed: usize,
    pub edges_removed: usize,
}

impl Counts {
    /// The same nodes and edges: only the version's source, such as its title, changed.
    pub fn is_empty(&self) -> bool {
        *self == Counts::default()
    }
}

/// `3 nodes added, 1 changed; 4 edges added`, or `the same nodes and edges`.
impl fmt::Display for Counts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let say = |noun: &str, counts: [(usize, &str); 3]| {
            let mut words = Vec::new();
            for (n, what) in counts.into_iter().filter(|(n, _)| *n > 0) {
                words.push(if words.is_empty() {
                    let s = if n == 1 { "" } else { "s" };
                    format!("{n} {noun}{s} {what}")
                } else {
                    format!("{n} {what}")
                });
            }
            (!words.is_empty()).then(|| words.join(", "))
        };
        let parts: Vec<String> = [
            say(
                "node",
                [
                    (self.nodes_added, "added"),
                    (self.nodes_changed, "changed"),
                    (self.nodes_removed, "removed"),
                ],
            ),
            say(
                "edge",
                [
                    (self.edges_added, "added"),
                    (self.edges_changed, "changed"),
                    (self.edges_removed, "removed"),
                ],
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() {
            f.write_str("the same nodes and edges")
        } else {
            f.write_str(&parts.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{FORMAT, Kind};
    use serde_json::json;

    /// Made up: a small orchard, nothing anyone owns.
    fn item(id: &str, label: &str, metadata: Value) -> Node {
        Node {
            id: id.into(),
            kind: Kind::Item,
            label: label.into(),
            balance: None,
            share: None,
            tags: Vec::new(),
            versions: Vec::new(),
            kept: None,
            settings: None,
            metadata: Some(metadata),
        }
    }

    fn link(from: &str, to: &str, relation: &str, metadata: Value) -> Edge {
        Edge {
            from: from.into(),
            to: to.into(),
            kind: EdgeKind::Link,
            count: None,
            total: None,
            first: None,
            last: None,
            steps: Vec::new(),
            relation: Some(relation.into()),
            label: None,
            metadata: Some(metadata),
        }
    }

    fn version(nodes: Vec<Node>, edges: Vec<Edge>) -> Version {
        Version {
            format: FORMAT.into(),
            parent: None,
            created: "2026-12-04T09:00:00Z".into(),
            source: json!({"kind": "jgf", "title": "Orchard"}),
            nodes,
            edges,
        }
    }

    fn orchard() -> Version {
        version(
            vec![
                item("apple", "Apple", json!({"height_m": 4.25})),
                item("pear", "Pear", json!({"height_m": 3})),
                item("north", "North field", json!({})),
            ],
            vec![
                link("apple", "north", "grows-in", json!({"since": 2019})),
                link("pear", "north", "grows-in", json!({"since": 2021})),
                // Twins: the same edge twice, which a JSON Graph file may hold.
                link("pear", "apple", "grafted-onto", json!({})),
                link("pear", "apple", "grafted-onto", json!({})),
            ],
        )
    }

    /// The next season: a quince planted, the pear taller, one graft gone, the apple's tie re-dated.
    fn next_season() -> Version {
        let mut v = orchard();
        v.nodes[1].metadata = Some(json!({"height_m": 3.5}));
        v.nodes
            .push(item("quince", "Quince", json!({"planted": 2026})));
        v.edges[0].metadata = Some(json!({"since": 2018}));
        v.edges.remove(3);
        v.edges
            .push(link("quince", "north", "grows-in", json!({"since": 2026})));
        v
    }

    #[test]
    fn a_diff_leads_from_one_version_to_the_next() {
        let (old, new) = (orchard(), next_season());
        let g = Graph::of(old.clone());
        let d = g.diff(&Graph::of(new.clone())).unwrap();
        assert_eq!(
            d.put_nodes
                .iter()
                .map(|n| n.id.as_str())
                .collect::<Vec<_>>(),
            ["pear", "quince"]
        );
        assert!(d.drop_nodes.is_empty());
        assert_eq!((d.put_edges.len(), d.drop_edges.len()), (2, 2));
        let mut rebuilt = g.clone();
        rebuilt.apply(&d).unwrap();
        let v = rebuilt.into_version(
            new.format.clone(),
            new.parent.clone(),
            new.created.clone(),
            new.source.clone(),
        );
        assert_eq!(v.canonical().unwrap(), new.canonical().unwrap());
        assert_eq!(
            g.count(&d),
            Counts {
                nodes_added: 1,
                nodes_changed: 1,
                edges_added: 1,
                edges_changed: 1,
                edges_removed: 1,
                ..Counts::default()
            }
        );
        assert_eq!(
            g.count(&d).to_string(),
            "1 node added, 1 changed; 1 edge added, 1 changed, 1 removed"
        );

        // And back again: what was put is dropped, and the other way round.
        let back = Graph::of(new.clone())
            .diff(&Graph::of(old.clone()))
            .unwrap();
        assert_eq!(back.drop_nodes, ["quince"]);
        let mut there = Graph::of(new);
        there.apply(&back).unwrap();
        let v = there.into_version(
            old.format.clone(),
            None,
            old.created.clone(),
            old.source.clone(),
        );
        assert_eq!(v.canonical().unwrap(), old.canonical().unwrap());
    }

    #[test]
    fn the_same_graph_is_an_empty_diff_whatever_its_order_or_numbers() {
        let a = orchard();
        let mut b = orchard();
        b.nodes.reverse();
        b.edges.reverse();
        // 3.0 and 3 are one number, and tags are a set kept in order.
        b.nodes[1].metadata = Some(json!({"height_m": 3.0}));
        let mut c = a.clone();
        c.nodes[0].tags = vec!["b".into(), "a".into(), "b".into()];
        let mut d = a.clone();
        d.nodes[0].tags = vec!["a".into(), "b".into()];
        assert!(Graph::of(a.clone()).diff(&Graph::of(b)).unwrap().is_empty());
        assert!(Graph::of(c).diff(&Graph::of(d)).unwrap().is_empty());
        let g = Graph::of(a.clone());
        let none = g.diff(&Graph::of(a)).unwrap();
        assert_eq!(g.count(&none).to_string(), "the same nodes and edges");
    }

    #[test]
    fn a_diff_that_drops_what_isnt_there_is_refused() {
        let mut g = Graph::of(orchard());
        let gone = Diff {
            drop_nodes: vec!["plum".into()],
            ..Diff::default()
        };
        assert!(g.apply(&gone).unwrap_err().to_string().contains("\"plum\""));
        let mut g = Graph::of(orchard());
        let gone = Diff {
            drop_edges: vec![link("apple", "north", "grows-in", json!({"since": 1999}))],
            ..Diff::default()
        };
        assert!(
            g.apply(&gone)
                .unwrap_err()
                .to_string()
                .contains("apple → north that isn't there")
        );
        // One twin can go, then the other, then no more.
        let twin = Diff {
            drop_edges: vec![link("pear", "apple", "grafted-onto", json!({}))],
            ..Diff::default()
        };
        let mut g = Graph::of(orchard());
        g.apply(&twin).unwrap();
        g.apply(&twin).unwrap();
        assert!(g.apply(&twin).is_err());
        assert_eq!(g.edges.len(), 2);
    }

    #[test]
    fn counts_read_as_a_line() {
        let c = |a, ch, r, ea, ec, er| Counts {
            nodes_added: a,
            nodes_changed: ch,
            nodes_removed: r,
            edges_added: ea,
            edges_changed: ec,
            edges_removed: er,
        };
        assert_eq!(
            c(3, 1, 0, 4, 0, 0).to_string(),
            "3 nodes added, 1 changed; 4 edges added"
        );
        assert_eq!(c(0, 1, 0, 0, 0, 0).to_string(), "1 node changed");
        assert_eq!(
            c(0, 0, 2, 0, 0, 1).to_string(),
            "2 nodes removed; 1 edge removed"
        );
        assert_eq!(c(0, 0, 0, 0, 0, 0).to_string(), "the same nodes and edges");
        assert!(c(0, 0, 0, 0, 0, 0).is_empty() && !c(0, 0, 0, 0, 0, 1).is_empty());
    }

    #[test]
    fn a_diff_is_kept_as_json_and_read_back() {
        let g = Graph::of(orchard());
        let d = g.diff(&Graph::of(next_season())).unwrap();
        let bytes = canon::to_vec(&d).unwrap();
        let back: Diff = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(canon::to_vec(&back).unwrap(), bytes);
        assert_eq!(canon::to_vec(&Diff::default()).unwrap(), b"{}");
        assert!(serde_json::from_slice::<Diff>(br#"{"put_nodes": [], "other": 1}"#).is_err());
    }
}
