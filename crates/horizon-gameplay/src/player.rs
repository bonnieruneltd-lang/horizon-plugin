use horizon_core::RegionId;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkinTexture {
    pub value: String,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub id: String,
    pub durability: u32,
}

/// Per-player state. Sessions are owned by the player's region; no feature
/// reads or writes another player's session.
#[derive(Debug, Clone)]
pub struct PlayerSession {
    pub id: String,
    pub region: RegionId,
    pub permissions: BTreeSet<String>,
    pub vein_miner_enabled: bool,
    pub tool: Option<Tool>,
    pub skin: Option<SkinTexture>,
}

impl PlayerSession {
    pub fn new(id: impl Into<String>, region: RegionId) -> Self {
        Self {
            id: id.into(),
            region,
            permissions: BTreeSet::new(),
            vein_miner_enabled: true,
            tool: None,
            skin: None,
        }
    }

    pub fn with_permission(mut self, node: impl Into<String>) -> Self {
        self.permissions.insert(node.into());
        self
    }

    pub fn with_tool(mut self, id: impl Into<String>, durability: u32) -> Self {
        self.tool = Some(Tool {
            id: id.into(),
            durability,
        });
        self
    }

    pub fn with_skin(mut self, texture: SkinTexture) -> Self {
        self.skin = Some(texture);
        self
    }

    pub fn has_permission(&self, node: &str) -> bool {
        if node.is_empty() {
            return true;
        }
        self.permissions.iter().any(|granted| {
            granted == "*"
                || granted == node
                || granted
                    .strip_suffix(".*")
                    .is_some_and(|prefix| node.starts_with(&format!("{prefix}.")))
        })
    }

    /// Remaining tool durability, or `None` when the player has no tool.
    pub fn durability(&self) -> Option<u32> {
        self.tool.as_ref().map(|tool| tool.durability)
    }

    pub fn consume_durability(&mut self, amount: u32) {
        if let Some(tool) = &mut self.tool {
            tool.durability = tool.durability.saturating_sub(amount);
        }
    }
}
