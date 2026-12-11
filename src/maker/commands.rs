use glam::IVec3;

use super::block::{BlockKind, BlockShape};
use super::entity_data::{ContainedItem, EntityData, LevelEntityId};
use super::level::{BlockData, LevelDocument};
use super::mode::BlockBrush;
use super::track::{TrackData, TrackId, TrackMode};

#[derive(Clone, Debug)]
pub enum EditCommand {
    Batch(Vec<EditCommand>),
    Place {
        position: IVec3,
        data: BlockData,
        previous: Option<BlockData>,
    },
    Remove {
        position: IVec3,
        previous: BlockData,
    },
    PlaceEntity {
        entity: EntityData,
    },
    RemoveEntity {
        entity: EntityData,
    },
    CreateTrack {
        track: TrackData,
    },
    DeleteTrack {
        track: TrackData,
        /// Entity ids detached by the delete (`e.track` cleared on apply);
        /// restored on revert so undo re-links instead of orphaning.
        detached: Vec<LevelEntityId>,
    },
    AddTrackPoint {
        track_id: TrackId,
        index: usize,
        cell: [i32; 3],
    },
    RemoveTrackPoint {
        track_id: TrackId,
        index: usize,
        cell: [i32; 3],
    },
    SetTrackMode {
        track_id: TrackId,
        old: TrackMode,
        new: TrackMode,
    },
    SetTrackSpeed {
        track_id: TrackId,
        old: f32,
        new: f32,
    },
    SetEntityParam {
        id: LevelEntityId,
        old: f32,
        new: f32,
    },
    SetEntityYaw {
        id: LevelEntityId,
        old: f32,
        new: f32,
    },
    SetEntityTrack {
        id: LevelEntityId,
        old: Option<TrackId>,
        new: Option<TrackId>,
    },
    SetEntityLink {
        id: LevelEntityId,
        old: u32,
        new: u32,
    },
    SetEntityContents {
        id: LevelEntityId,
        old: ContainedItem,
        new: ContainedItem,
    },
    SetEntitySignText {
        id: LevelEntityId,
        old: String,
        new: String,
    },
    ReverseTrackPoints {
        track_id: TrackId,
    },
    BoxFill {
        cells: Vec<(IVec3, Option<BlockData>)>,
        data: BlockData,
    },
    PasteSelection {
        /// `(position, new_data, previous_data)`
        blocks: Vec<(IVec3, BlockData, Option<BlockData>)>,
        entities: Vec<EntityData>,
    },
    DeleteSelection {
        blocks: Vec<(IVec3, BlockData)>,
        entities: Vec<EntityData>,
    },
}

#[derive(Default)]
pub struct CommandHistory {
    pub undo: Vec<EditCommand>,
    pub redo: Vec<EditCommand>,
}

/// Any edit invalidates the author clear: a change means the level may no
/// longer be beatable exactly as previously proven.
pub fn invalidate_verification(level: &mut LevelDocument) {
    level.data.is_verified = false;
    level.data.author_time = None;
    level.data.author_deaths = 0;
    level.data.record_ms = None;
}

impl CommandHistory {
    pub fn apply(&mut self, level: &mut LevelDocument, cmd: EditCommand) {
        apply_command(level, &cmd);
        self.undo.push(cmd);
        self.redo.clear();
    }

    pub fn apply_many(&mut self, level: &mut LevelDocument, cmds: Vec<EditCommand>) {
        if cmds.is_empty() {
            return;
        }
        let cmd = if cmds.len() == 1 {
            cmds.into_iter().next().expect("len==1 verified above")
        } else {
            EditCommand::Batch(cmds)
        };
        apply_command(level, &cmd);
        self.undo.push(cmd);
        self.redo.clear();
    }

    pub fn undo(&mut self, level: &mut LevelDocument) {
        let Some(cmd) = self.undo.pop() else {
            return;
        };
        revert_command(level, &cmd);
        self.redo.push(cmd);
    }

    pub fn redo(&mut self, level: &mut LevelDocument) {
        let Some(cmd) = self.redo.pop() else {
            return;
        };
        apply_command(level, &cmd);
        self.undo.push(cmd);
    }
}

fn retarget_cannon(e: &mut EntityData) {
    if e.kind == rustbox_format::entity::EntityKind::Cannon {
        let yaw = e.yaw_deg.to_radians();
        let dir = IVec3::new(
            (yaw.sin() * 4.0).round() as i32,
            0,
            (yaw.cos() * 4.0).round() as i32,
        );
        e.cell_b = Some((IVec3::from(e.cell) + dir).to_array());
    }
}

fn apply_command_inner(level: &mut LevelDocument, cmd: &EditCommand) {
    match cmd {
        EditCommand::Batch(cmds) => {
            for c in cmds {
                apply_command_inner(level, c);
            }
        }
        EditCommand::Place { position, data, .. } => level.set_block(*position, Some(data.clone())),
        EditCommand::Remove { position, .. } => level.set_block(*position, None),
        EditCommand::PlaceEntity { entity } => {
            let mut e = entity.clone();
            if e.id == 0 {
                e.id = level.alloc_id();
            } else {
                level.next_entity_id = level.next_entity_id.max(e.id + 1);
            }
            level.add_entity(e);
        }
        EditCommand::RemoveEntity { entity } => {
            level.remove_entity(entity.id);
        }
        EditCommand::CreateTrack { track } => {
            level.add_track(track.clone());
        }
        EditCommand::DeleteTrack { track, detached } => {
            debug_assert!(
                detached.iter().all(|id| level
                    .data
                    .entities
                    .iter()
                    .any(|e| e.id == *id && e.track == Some(track.id))),
                "DeleteTrack applied with stale detached list"
            );
            for e in level.data.entities.iter_mut() {
                if e.track == Some(track.id) {
                    e.track = None;
                }
            }
            level.entities_dirty = true;
            level.remove_track(track.id);
        }
        EditCommand::AddTrackPoint {
            track_id,
            index,
            cell,
        } => {
            if let Some(t) = level.track_mut(*track_id) {
                let index = (*index).min(t.points.len());
                t.points.insert(index, *cell);
            }
        }
        EditCommand::RemoveTrackPoint {
            track_id, index, ..
        } => {
            if let Some(t) = level.track_mut(*track_id)
                && *index < t.points.len()
            {
                t.points.remove(*index);
            }
        }
        EditCommand::SetTrackMode { track_id, new, .. } => {
            if let Some(t) = level.track_mut(*track_id) {
                t.mode = *new;
            }
        }
        EditCommand::SetTrackSpeed { track_id, new, .. } => {
            if let Some(t) = level.track_mut(*track_id) {
                t.speed = *new;
            }
        }
        EditCommand::SetEntityParam { id, new, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.param = *new;
            }
        }
        EditCommand::SetEntityYaw { id, new, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.yaw_deg = *new;
                retarget_cannon(e);
            }
        }
        EditCommand::SetEntityTrack { id, new, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.track = *new;
            }
        }
        EditCommand::SetEntityLink { id, new, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.link = *new;
            }
        }
        EditCommand::SetEntityContents { id, new, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.contents = *new;
            }
        }
        EditCommand::SetEntitySignText { id, new, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.sign_text = new.clone();
            }
            level.entities_dirty = true;
        }
        EditCommand::ReverseTrackPoints { track_id } => {
            if let Some(t) = level.track_mut(*track_id) {
                t.points.reverse();
            }
        }
        EditCommand::BoxFill { cells, data } => {
            for (pos, _) in cells {
                let mut d = data.clone();
                d.position = pos.to_array();
                level.set_block(*pos, Some(d));
            }
        }
        EditCommand::PasteSelection { blocks, entities } => {
            for (pos, data, _) in blocks {
                let mut d = data.clone();
                d.position = pos.to_array();
                level.set_block(*pos, Some(d));
            }

            for entity in entities {
                let mut e = entity.clone();
                if e.id == 0 {
                    e.id = level.alloc_id();
                } else {
                    level.next_entity_id = level.next_entity_id.max(e.id + 1);
                }
                level.add_entity(e);
            }
        }
        EditCommand::DeleteSelection { blocks, entities } => {
            for (pos, _) in blocks {
                level.set_block(*pos, None);
            }

            for entity in entities {
                level.remove_entity(entity.id);
            }
        }
    }
}

fn revert_command_inner(level: &mut LevelDocument, cmd: &EditCommand) {
    match cmd {
        EditCommand::Batch(cmds) => {
            for c in cmds.iter().rev() {
                revert_command_inner(level, c);
            }
        }
        EditCommand::Place {
            position, previous, ..
        } => level.set_block(*position, previous.clone()),
        EditCommand::Remove {
            position, previous, ..
        } => level.set_block(*position, Some(previous.clone())),
        EditCommand::PlaceEntity { entity } => {
            level.remove_entity(entity.id);
        }
        EditCommand::RemoveEntity { entity } => {
            let mut e = entity.clone();
            if e.id == 0 {
                e.id = level.alloc_id();
            } else {
                level.next_entity_id = level.next_entity_id.max(e.id + 1);
            }
            level.add_entity(e);
        }
        EditCommand::CreateTrack { .. } => {
            level.remove_track(cmd_track_id(cmd));
        }
        EditCommand::DeleteTrack { track, detached } => {
            level.add_track(track.clone());
            for id in detached.iter() {
                if let Some(e) = level.data.entities.iter_mut().find(|e| e.id == *id) {
                    e.track = Some(track.id);
                }
            }
            level.entities_dirty = true;
        }
        EditCommand::AddTrackPoint {
            track_id, index, ..
        } => {
            if let Some(t) = level.track_mut(*track_id)
                && *index < t.points.len()
            {
                t.points.remove(*index);
            }
        }
        EditCommand::RemoveTrackPoint {
            track_id,
            index,
            cell,
        } => {
            if let Some(t) = level.track_mut(*track_id) {
                let index = (*index).min(t.points.len());
                t.points.insert(index, *cell);
            }
        }
        EditCommand::SetTrackMode { track_id, old, .. } => {
            if let Some(t) = level.track_mut(*track_id) {
                t.mode = *old;
            }
        }
        EditCommand::SetTrackSpeed { track_id, old, .. } => {
            if let Some(t) = level.track_mut(*track_id) {
                t.speed = *old;
            }
        }
        EditCommand::SetEntityParam { id, old, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.param = *old;
            }
        }
        EditCommand::SetEntityYaw { id, old, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.yaw_deg = *old;
                retarget_cannon(e);
            }
        }
        EditCommand::SetEntityTrack { id, old, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.track = *old;
            }
        }
        EditCommand::SetEntityLink { id, old, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.link = *old;
            }
        }
        EditCommand::SetEntityContents { id, old, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.contents = *old;
            }
        }
        EditCommand::SetEntitySignText { id, old, .. } => {
            if let Some(e) = level.entity_mut(*id) {
                e.sign_text = old.clone();
            }
            level.entities_dirty = true;
        }
        EditCommand::ReverseTrackPoints { track_id } => {
            if let Some(t) = level.track_mut(*track_id) {
                t.points.reverse();
            }
        }
        EditCommand::BoxFill { cells, .. } => {
            for (pos, prev) in cells {
                level.set_block(*pos, prev.clone());
            }
        }
        EditCommand::PasteSelection { blocks, entities } => {
            for (pos, _, previous) in blocks {
                level.set_block(*pos, previous.clone());
            }

            for entity in entities {
                level.remove_entity(entity.id);
            }
        }
        EditCommand::DeleteSelection { blocks, entities } => {
            for (pos, data) in blocks {
                let mut d = data.clone();
                d.position = pos.to_array();
                level.set_block(*pos, Some(d));
            }

            for entity in entities {
                let mut e = entity.clone();
                if e.id == 0 {
                    e.id = level.alloc_id();
                } else {
                    level.next_entity_id = level.next_entity_id.max(e.id + 1);
                }
                level.add_entity(e);
            }
        }
    }
}

pub fn apply_command(level: &mut LevelDocument, cmd: &EditCommand) {
    apply_command_inner(level, cmd);
    level.rebuild_blocks_vec();
    invalidate_verification(level);
}

/// Apply many commands with a single rebuild + invalidation (stroke fast path).
pub fn apply_commands_immediate(level: &mut LevelDocument, cmds: &[EditCommand]) {
    if cmds.is_empty() {
        return;
    }
    for cmd in cmds {
        apply_command_inner(level, cmd);
    }
    level.rebuild_blocks_vec();
    invalidate_verification(level);
}

pub fn revert_command(level: &mut LevelDocument, cmd: &EditCommand) {
    revert_command_inner(level, cmd);
    level.rebuild_blocks_vec();
    invalidate_verification(level);
}

/// Entity ids currently attached to `track_id` (for `DeleteTrack.detached`).
pub fn detached_for(level: &LevelDocument, track_id: TrackId) -> Vec<LevelEntityId> {
    level
        .data
        .entities
        .iter()
        .filter(|e| e.track == Some(track_id))
        .map(|e| e.id)
        .collect()
}

fn cmd_track_id(cmd: &EditCommand) -> TrackId {
    match cmd {
        EditCommand::CreateTrack { track } => track.id,
        _ => 0,
    }
}

pub fn build_block_data(
    kind: BlockKind,
    shape: BlockShape,
    rot: u8,
    waterlogged: bool,
    cell: IVec3,
) -> BlockData {
    // Water is always a full, unlogged cell fill.
    let shape = if kind == BlockKind::Water {
        BlockShape::Full
    } else if kind.is_thin() {
        BlockShape::Thin
    } else {
        shape
    };
    let waterlogged = if kind == BlockKind::Water {
        false
    } else {
        waterlogged
    };
    BlockData {
        position: cell.to_array(),
        kind,
        shape,
        rot,
        waterlogged,
    }
}

pub fn same_block(a: &BlockData, b: &BlockData) -> bool {
    (a.kind, a.shape, a.rot, a.waterlogged) == (b.kind, b.shape, b.rot, b.waterlogged)
}

pub fn place_cmd_for_cell(
    level: &LevelDocument,
    brush: &BlockBrush,
    cell: IVec3,
) -> Option<EditCommand> {
    place_cmd_for_cell_with_rot(level, brush, cell, brush.rot)
}

pub fn place_cmd_for_cell_with_rot(
    level: &LevelDocument,
    brush: &BlockBrush,
    cell: IVec3,
    rot: u8,
) -> Option<EditCommand> {
    if level.boundary_solid(cell) {
        return None;
    }

    let data = build_block_data(brush.kind, brush.shape, rot, brush.waterlogged, cell);
    let previous = level.get_block(cell).cloned();
    if previous.is_none() && level.entities_at_cell(cell).next().is_some() {
        return None;
    }

    if previous
        .as_ref()
        .is_some_and(|prev| same_block(prev, &data))
    {
        return None;
    }

    Some(EditCommand::Place {
        position: cell,
        data,
        previous,
    })
}

pub fn remove_cmd_for_cell(level: &LevelDocument, cell: IVec3) -> Option<EditCommand> {
    level
        .get_block(cell)
        .cloned()
        .map(|previous| EditCommand::Remove {
            position: cell,
            previous,
        })
}

/// Cells affected by a placement at `cell` under the given mirror mode
/// (bit 0 = X mirror, bit 1 = Z mirror).
pub fn mirror_cells(cell: IVec3, mode: u8) -> Vec<IVec3> {
    let mut out = vec![cell];
    if mode & 1 != 0 {
        out.push(IVec3::new(-cell.x, cell.y, cell.z));
    }
    if mode & 2 != 0 {
        out.push(IVec3::new(cell.x, cell.y, -cell.z));
    }
    if mode & 3 == 3 {
        out.push(IVec3::new(-cell.x, cell.y, -cell.z));
    }
    out.sort_by_key(|c| (c.x, c.y, c.z));
    out.dedup();
    out
}

/// Yaw for a mirrored copy: X-mirror flips 0<->2, Z-mirror flips 1<->3,
/// both adds 180°. Derived per-cell from origin vs mirrored position so
/// `Slope`/`Conveyor`/`Corner` keep facing the mirrored direction.
pub fn mirror_rot_for(origin: IVec3, mirrored: IVec3, rot: u8) -> u8 {
    let mx = mirrored.x != origin.x;
    let mz = mirrored.z != origin.z;
    match (mx, mz) {
        (true, false) => match rot % 4 {
            0 => 2,
            2 => 0,
            r => r,
        },
        (false, true) => match rot % 4 {
            1 => 3,
            3 => 1,
            r => r,
        },
        (true, true) => (rot + 2) % 4,
        _ => rot % 4,
    }
}
