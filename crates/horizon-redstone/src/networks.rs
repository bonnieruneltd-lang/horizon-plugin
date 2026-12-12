use crate::block::Block;
use horizon_core::{BlockPos, Direction};
use std::collections::{BTreeMap, BTreeSet};

/// Union-find over loaded dust positions. Net ids are dense `u32`s assigned in
/// sorted position order; the structure is rebuilt only when topology changes.
#[derive(Debug, Default)]
pub struct WireNets {
    net_of: BTreeMap<BlockPos, u32>,
    nets: Vec<Vec<BlockPos>>,
    topology_dirty: bool,
    rebuilds: u64,
    regions_x: Option<u32>,
}

impl WireNets {
    pub fn new() -> Self {
        Self {
            topology_dirty: true,
            ..Self::default()
        }
    }

    pub fn mark_topology_dirty(&mut self) {
        self.topology_dirty = true;
    }

    /// Splits networks at region boundaries so boundary policy can defer or
    /// deny cross-region wire updates.
    pub fn set_regions(&mut self, regions_x: u32) {
        self.regions_x = Some(regions_x);
        self.topology_dirty = true;
    }

    pub fn rebuilds(&self) -> u64 {
        self.rebuilds
    }

    pub fn net_count(&self) -> usize {
        self.nets.len()
    }

    pub fn net_for(&self, pos: BlockPos) -> Option<u32> {
        self.net_of.get(&pos).copied()
    }

    pub fn positions(&self, net: u32) -> &[BlockPos] {
        self.nets.get(net as usize).map_or(&[], Vec::as_slice)
    }

    pub fn ensure(&mut self, blocks: &BTreeMap<BlockPos, Block>) {
        if self.topology_dirty {
            self.rebuild(blocks);
        }
    }

    fn rebuild(&mut self, blocks: &BTreeMap<BlockPos, Block>) {
        let dust: Vec<BlockPos> = blocks
            .iter()
            .filter(|(_, block)| block.is_dust())
            .map(|(pos, _)| *pos)
            .collect();
        let mut parent: BTreeMap<BlockPos, BlockPos> =
            dust.iter().map(|pos| (*pos, *pos)).collect();
        let mut rank: BTreeMap<BlockPos, u8> = dust.iter().map(|pos| (*pos, 0)).collect();
        for pos in &dust {
            for direction in Direction::EXPANSION_ORDER {
                let neighbour = pos.offset(direction);
                if !parent.contains_key(&neighbour) {
                    continue;
                }
                if let Some(regions_x) = self.regions_x {
                    if horizon_core::region_of_block(pos.x, pos.z, regions_x)
                        != horizon_core::region_of_block(neighbour.x, neighbour.z, regions_x)
                    {
                        continue;
                    }
                }
                union(&mut parent, &mut rank, *pos, neighbour);
            }
        }
        let mut net_ids: BTreeMap<BlockPos, u32> = BTreeMap::new();
        let mut nets: Vec<Vec<BlockPos>> = Vec::new();
        for pos in &dust {
            let root = find(&mut parent, *pos);
            let id = *net_ids.entry(root).or_insert_with(|| {
                nets.push(Vec::new());
                (nets.len() - 1) as u32
            });
            nets[id as usize].push(*pos);
        }
        self.net_of = dust
            .into_iter()
            .map(|pos| {
                let root = find(&mut parent, pos);
                (pos, net_ids[&root])
            })
            .collect();
        self.nets = nets;
        self.topology_dirty = false;
        self.rebuilds += 1;
    }

    /// Nets touched by changed positions (the positions themselves if dust, or
    /// adjacent dust nets for devices/solids).
    pub fn nets_for(
        &self,
        changed: impl IntoIterator<Item = BlockPos>,
        blocks: &BTreeMap<BlockPos, Block>,
    ) -> BTreeSet<u32> {
        let mut nets = BTreeSet::new();
        for pos in changed {
            if let Some(net) = self.net_of.get(&pos) {
                nets.insert(*net);
            }
            for direction in Direction::EXPANSION_ORDER {
                let neighbour = pos.offset(direction);
                if blocks.get(&neighbour).is_some_and(Block::is_dust) {
                    if let Some(net) = self.net_of.get(&neighbour) {
                        nets.insert(*net);
                    }
                }
            }
        }
        nets
    }
}

fn find(parent: &mut BTreeMap<BlockPos, BlockPos>, mut pos: BlockPos) -> BlockPos {
    while parent[&pos] != pos {
        let next = parent[&pos];
        let next_next = parent[&next];
        parent.insert(pos, next_next);
        pos = next_next;
    }
    pos
}

fn union(
    parent: &mut BTreeMap<BlockPos, BlockPos>,
    rank: &mut BTreeMap<BlockPos, u8>,
    a: BlockPos,
    b: BlockPos,
) {
    let (mut root_a, mut root_b) = (find(parent, a), find(parent, b));
    if root_a == root_b {
        return;
    }
    if rank[&root_a] < rank[&root_b] {
        std::mem::swap(&mut root_a, &mut root_b);
    }
    parent.insert(root_b, root_a);
    if rank[&root_a] == rank[&root_b] {
        let value = rank[&root_a] + 1;
        rank.insert(root_a, value);
    }
}
