//! LuckPerms-compatible permissions and groups.
//!
//! Clean-room implementation of the documented semantics: wildcard nodes,
//! negation, weighted group inheritance with cycle protection, temporary
//! nodes, prefixes/suffixes, meta and group weight. Resolution is per query
//! and deterministic: specificity, then inheritance distance, then negation,
//! then key order.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type Millis = u64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionNode {
    pub key: String,
    pub value: bool,
    pub expiry_ms: Option<Millis>,
}

impl PermissionNode {
    pub fn allow(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: true,
            expiry_ms: None,
        }
    }

    pub fn deny(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: false,
            expiry_ms: None,
        }
    }

    pub fn temporary(key: impl Into<String>, value: bool, expiry_ms: Millis) -> Self {
        Self {
            key: key.into(),
            value,
            expiry_ms: Some(expiry_ms),
        }
    }

    pub fn is_expired(&self, now_ms: Millis) -> bool {
        self.expiry_ms.is_some_and(|expiry| expiry <= now_ms)
    }

    /// Node name without the negation marker.
    pub fn bare_key(&self) -> &str {
        self.key.strip_prefix('-').unwrap_or(&self.key)
    }

    /// A node is negated if either the stored value is false or the key uses
    /// the LuckPerms `-node` spelling (both are accepted).
    pub fn negated(&self) -> bool {
        !self.value || self.key.starts_with('-')
    }

    pub fn matches(&self, query: &str) -> bool {
        node_matches(self.bare_key(), query)
    }

    pub fn specificity(&self) -> usize {
        node_specificity(self.bare_key())
    }
}

fn node_matches(pattern: &str, query: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix(".*") {
        return query == prefix || query.starts_with(&format!("{prefix}."));
    }
    pattern == query
}

fn node_specificity(pattern: &str) -> usize {
    if pattern == "*" {
        return 0;
    }
    match pattern.strip_suffix(".*") {
        Some(prefix) => prefix.split('.').filter(|s| !s.is_empty()).count(),
        None => pattern.split('.').filter(|s| !s.is_empty()).count(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRef {
    pub name: String,
    pub expiry_ms: Option<Millis>,
}

impl GroupRef {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            expiry_ms: None,
        }
    }

    pub fn temporary(name: impl Into<String>, expiry_ms: Millis) -> Self {
        Self {
            name: name.into(),
            expiry_ms: Some(expiry_ms),
        }
    }

    fn is_expired(&self, now_ms: Millis) -> bool {
        self.expiry_ms.is_some_and(|expiry| expiry <= now_ms)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub weight: i32,
    pub parents: Vec<String>,
    pub nodes: Vec<PermissionNode>,
    pub display_name: Option<String>,
}

impl Group {
    pub fn new(name: impl Into<String>, weight: i32) -> Self {
        Self {
            name: name.into(),
            weight,
            parents: Vec::new(),
            nodes: Vec::new(),
            display_name: None,
        }
    }

    pub fn with_parent(mut self, parent: impl Into<String>) -> Self {
        self.parents.push(parent.into());
        self
    }

    pub fn with_nodes(mut self, nodes: impl IntoIterator<Item = PermissionNode>) -> Self {
        self.nodes.extend(nodes);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub primary_group: Option<String>,
    pub groups: Vec<GroupRef>,
    pub nodes: Vec<PermissionNode>,
}

impl User {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            primary_group: None,
            groups: Vec::new(),
            nodes: Vec::new(),
        }
    }

    pub fn in_group(mut self, group: impl Into<String>) -> Self {
        self.groups.push(GroupRef::new(group));
        self
    }

    pub fn with_nodes(mut self, nodes: impl IntoIterator<Item = PermissionNode>) -> Self {
        self.nodes.extend(nodes);
        self
    }
}

/// One node that matched a query, with provenance for debugging and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeMatch {
    pub key: String,
    pub value: bool,
    pub specificity: usize,
    pub distance: usize,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionStore {
    groups: BTreeMap<String, Group>,
    users: BTreeMap<String, User>,
    default_group: Option<String>,
    max_inheritance_depth: usize,
}

impl PermissionStore {
    pub fn new(default_group: impl Into<String>, max_inheritance_depth: usize) -> Self {
        Self {
            groups: BTreeMap::new(),
            users: BTreeMap::new(),
            default_group: Some(default_group.into()),
            max_inheritance_depth: max_inheritance_depth.max(1),
        }
    }

    pub fn add_group(&mut self, group: Group) {
        self.groups.insert(group.name.clone(), group);
    }

    pub fn add_user(&mut self, user: User) {
        self.users.insert(user.id.clone(), user);
    }

    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups.get(name)
    }

    pub fn group_mut(&mut self, name: &str) -> Option<&mut Group> {
        self.groups.get_mut(name)
    }

    pub fn user(&self, id: &str) -> Option<&User> {
        self.users.get(id)
    }

    pub fn user_mut(&mut self, id: &str) -> Option<&mut User> {
        self.users.get_mut(id)
    }

    pub fn groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.values()
    }

    pub fn default_group(&self) -> Option<&str> {
        self.default_group.as_deref()
    }

    /// Group names visible to a user (including inherited), ordered by weight
    /// descending then name, as used for chat formatting.
    pub fn groups_of(&self, user_id: &str, now_ms: Millis) -> Vec<(String, i32)> {
        let mut out: Vec<(String, i32)> = self
            .inheritance_chain(user_id, now_ms)
            .into_iter()
            .map(|(name, _)| {
                let weight = self.groups.get(&name).map_or(0, |g| g.weight);
                (name, weight)
            })
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// Resolves a permission for a user at `now_ms`. Default deny.
    pub fn resolve(&self, user_id: &str, permission: &str, now_ms: Millis) -> bool {
        self.resolve_node(user_id, permission, now_ms)
            .is_some_and(|m| m.value)
    }

    pub fn has_permission(&self, user_id: &str, permission: &str, now_ms: Millis) -> bool {
        self.resolve(user_id, permission, now_ms)
    }

    /// The best matching node, if any. Used by `/lp verbose` style debugging.
    pub fn resolve_node(
        &self,
        user_id: &str,
        permission: &str,
        now_ms: Millis,
    ) -> Option<NodeMatch> {
        let user = self.users.get(user_id);
        let mut candidates: Vec<NodeMatch> = Vec::new();

        if let Some(user) = user {
            collect_matches(
                &user.nodes,
                permission,
                now_ms,
                0,
                &format!("user:{user_id}"),
                &mut candidates,
            );
        }

        for (group_name, distance) in self.inheritance_chain(user_id, now_ms) {
            if let Some(group) = self.groups.get(&group_name) {
                collect_matches(
                    &group.nodes,
                    permission,
                    now_ms,
                    distance,
                    &format!("group:{group_name}"),
                    &mut candidates,
                );
            }
        }

        candidates.into_iter().min_by(compare_matches)
    }

    /// Inheritance order: (group, distance), closest first. The default group
    /// is the implicit fallback for a user with no explicit group membership.
    /// Cycles and unknown groups are skipped.
    pub fn inheritance_chain(&self, user_id: &str, now_ms: Millis) -> Vec<(String, usize)> {
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut out = Vec::new();
        let mut has_explicit = false;

        if let Some(user) = self.users.get(user_id) {
            for group in &user.groups {
                if group.is_expired(now_ms) || !self.groups.contains_key(&group.name) {
                    continue;
                }
                has_explicit = true;
                if seen.insert(group.name.clone()) {
                    queue.push_back((group.name.clone(), 1));
                }
            }
            if let Some(primary) = &user.primary_group {
                if self.groups.contains_key(primary) {
                    has_explicit = true;
                    if seen.insert(primary.clone()) {
                        queue.push_back((primary.clone(), 1));
                    }
                }
            }
        }
        if !has_explicit {
            if let Some(default) = &self.default_group {
                if seen.insert(default.clone()) {
                    queue.push_back((default.clone(), 1));
                }
            }
        }

        while let Some((name, distance)) = queue.pop_front() {
            if distance > self.max_inheritance_depth {
                continue;
            }
            let Some(group) = self.groups.get(&name) else {
                continue;
            };
            out.push((name.clone(), distance));
            for parent in &group.parents {
                if seen.insert(parent.clone()) {
                    queue.push_back((parent.clone(), distance + 1));
                }
            }
        }
        out
    }

    /// Prefixes visible to the user, best first. Format is
    /// `prefix.<priority>.<value>` as in LuckPerms.
    pub fn prefixes(&self, user_id: &str, now_ms: Millis) -> Vec<ResolvedOption> {
        self.options(user_id, now_ms, "prefix")
    }

    pub fn suffixes(&self, user_id: &str, now_ms: Millis) -> Vec<ResolvedOption> {
        self.options(user_id, now_ms, "suffix")
    }

    pub fn prefix(&self, user_id: &str, now_ms: Millis) -> Option<String> {
        self.prefixes(user_id, now_ms)
            .into_iter()
            .next()
            .map(|o| o.value)
    }

    /// Meta value lookup: `meta.<key>.<value>`; highest priority wins.
    pub fn meta(&self, user_id: &str, key: &str, now_ms: Millis) -> Option<String> {
        let prefix = format!("meta.{key}.");
        let mut found: Vec<ResolvedOption> = Vec::new();
        self.for_each_node(user_id, now_ms, |node, distance, source| {
            if node.negated() {
                return;
            }
            if let Some(value) = node.bare_key().strip_prefix(&prefix) {
                found.push(ResolvedOption {
                    priority: 0,
                    distance,
                    source: source.to_string(),
                    value: value.to_string(),
                });
            }
        });
        found.sort_by(compare_options);
        found.into_iter().next().map(|o| o.value)
    }

    /// Highest weight among visible groups.
    pub fn user_weight(&self, user_id: &str) -> i32 {
        self.groups_of(user_id, 0)
            .into_iter()
            .map(|(_, weight)| weight)
            .max()
            .unwrap_or(0)
    }

    fn options(&self, user_id: &str, now_ms: Millis, kind: &str) -> Vec<ResolvedOption> {
        let marker = format!("{kind}.");
        let mut out = Vec::new();
        self.for_each_node(user_id, now_ms, |node, distance, source| {
            if node.negated() {
                return;
            }
            let Some(rest) = node.bare_key().strip_prefix(&marker) else {
                return;
            };
            let Some((priority, value)) = rest.split_once('.') else {
                return;
            };
            let Ok(priority) = priority.parse::<i32>() else {
                return;
            };
            out.push(ResolvedOption {
                priority,
                distance,
                source: source.to_string(),
                value: value.to_string(),
            });
        });
        out.sort_by(compare_options);
        out
    }

    fn for_each_node(
        &self,
        user_id: &str,
        now_ms: Millis,
        mut visit: impl FnMut(&PermissionNode, usize, &str),
    ) {
        if let Some(user) = self.users.get(user_id) {
            for node in &user.nodes {
                if !node.is_expired(now_ms) {
                    visit(node, 0, &format!("user:{user_id}"));
                }
            }
        }
        for (group_name, distance) in self.inheritance_chain(user_id, now_ms) {
            if let Some(group) = self.groups.get(&group_name) {
                for node in &group.nodes {
                    if !node.is_expired(now_ms) {
                        visit(node, distance, &format!("group:{group_name}"));
                    }
                }
            }
        }
    }
}

fn collect_matches(
    nodes: &[PermissionNode],
    permission: &str,
    now_ms: Millis,
    distance: usize,
    source: &str,
    out: &mut Vec<NodeMatch>,
) {
    for node in nodes {
        if node.is_expired(now_ms) || !node.matches(permission) {
            continue;
        }
        out.push(NodeMatch {
            key: node.bare_key().to_string(),
            value: !node.negated(),
            specificity: node.specificity(),
            distance,
            source: source.to_string(),
        });
    }
}

/// Higher specificity first, then lower inheritance distance, then denial,
/// then key order. This matches the documented LuckPerms precedence.
fn compare_matches(a: &NodeMatch, b: &NodeMatch) -> std::cmp::Ordering {
    b.specificity
        .cmp(&a.specificity)
        .then_with(|| a.distance.cmp(&b.distance))
        .then_with(|| a.value.cmp(&b.value))
        .then_with(|| a.key.cmp(&b.key))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedOption {
    pub priority: i32,
    pub distance: usize,
    pub source: String,
    pub value: String,
}

fn compare_options(a: &ResolvedOption, b: &ResolvedOption) -> std::cmp::Ordering {
    b.priority
        .cmp(&a.priority)
        .then_with(|| a.distance.cmp(&b.distance))
        .then_with(|| a.source.cmp(&b.source))
        .then_with(|| a.value.cmp(&b.value))
}
