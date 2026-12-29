// SPDX-License-Identifier: Apache-2.0
//! Sketch containers of the type versions that store no entity name.

use super::{
    decode_sketch_member_display_name, decode_sketch_visibility_member, member_run_at,
    parse_sketch_member_run_with_offsets, SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID,
    SKETCH_CONTAINER_MEMBER_TYPE_GUID, SKETCH_CONTAINER_MEMBER_VERSION, SKETCH_CONTAINER_TYPE_GUID,
};
use crate::design::decode::meta::{DesignPrimaryFrame, PrimaryRecords};
use crate::layout::sketch_container_visibility_member_prefix as prefix;
use crate::layout::sketch_item_geometry_member_run_head as run_head;
use crate::metastream::{IndexedRecordOffsets, MetaStream};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded_view, take_reference, Utf16Controls};
use cadmpeg_f3d_native::ids::design_segment;
use cadmpeg_f3d_native::records::entity_header::{SegmentType, DESIGN_MODULE_SKETCH};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchVisibility;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

pub(super) const OLDER_CONTAINER_VERSIONS: std::ops::RangeInclusive<u32> = 9..=17;
pub(super) const SKETCH_FRAME_TYPE_GUID: &str = "F47A46FB-DA27-4AFA-8A72-1B38FA596E23";

/// Whether a sketch container of this type version stores no entity name.
pub(in crate::design::decode) fn is_older_container(version: u32) -> bool {
    OLDER_CONTAINER_VERSIONS.contains(&version)
}

/// The design segment and the entity of each older sketch container.
pub(crate) fn older_container_entities(types: &[SegmentType]) -> HashSet<(&str, u64)> {
    types
        .iter()
        .filter(|row| row.is_type(SKETCH_CONTAINER_TYPE_GUID) && is_older_container(row.version))
        .filter_map(|row| Some((design_segment(row.id())?, row)))
        .flat_map(|(segment, row)| row.entities.values().map(move |entity| (segment, *entity)))
        .collect()
}

/// The layout of a Geometry member.
enum MemberLayout {
    /// The container that lists the sketch gives it; the member names none.
    Listed,
    /// The member names its container before its display name.
    Contained,
}

impl MemberLayout {
    fn new(version: u32) -> Option<Self> {
        match version {
            3 => Some(Self::Listed),
            SKETCH_CONTAINER_MEMBER_VERSION => Some(Self::Contained),
            _ => None,
        }
    }
}

/// An older sketch container whose Geometry member frames.
#[derive(Debug)]
pub(super) struct OlderContainer {
    /// Offset of the primary record.
    pub(super) start: usize,
    pub(super) visibility: DesignSketchVisibility,
    pub(super) display_name: Option<String>,
    /// Whether the member has type version 3. It names no container; the
    /// container that lists the sketch gives it.
    pub(super) listed: bool,
    pub(super) records: Vec<Located<u32>>,
}

/// The older sketch containers of a stream that frame, by entity.
pub(super) fn older_containers(
    bytes: &[u8],
    metadata: &MetaStream,
    frames: &[DesignPrimaryFrame<'_>],
    offsets: &IndexedRecordOffsets,
) -> HashMap<u64, OlderContainer> {
    let older = frames
        .iter()
        .filter(|frame| {
            frame.design_type.is_type(SKETCH_CONTAINER_TYPE_GUID)
                && is_older_container(frame.design_type.version)
        })
        .map(|frame| (frame.entity_id, frame))
        .collect::<HashMap<_, _>>();
    if older.is_empty() {
        return HashMap::new();
    }
    PrimaryRecords::new(frames, metadata)
        .typed(SKETCH_CONTAINER_TYPE_GUID, "sketch-container")
        .frames
        .iter()
        .filter_map(|typed| {
            let container =
                OlderContainer::read(bytes, metadata, older.get(&typed.entity_id)?, offsets)?;
            Some((typed.entity_id, container))
        })
        .collect()
}

impl OlderContainer {
    /// Read the container of `frame`. The second record index of the entity
    /// gives its Geometry member, whose type version selects the layout.
    fn read(
        bytes: &[u8],
        metadata: &MetaStream,
        frame: &DesignPrimaryFrame<'_>,
        offsets: &IndexedRecordOffsets,
    ) -> Option<Self> {
        let container = frame.design_type;
        if container.module != DESIGN_MODULE_SKETCH
            || !container.has_base(SKETCH_CONTAINER_MEMBER_TYPE_GUID)
            || frame.member_end >= frame.end
        {
            return None;
        }
        let (at, entity) = (frame.member_end, frame.entity_id);
        let bytes = bytes.get(..frame.end)?;
        let (_, member) =
            metadata.tagged_type(offsets.header_at(at)?.design_class_tag()?.as_str())?;
        if !member.is_type(SKETCH_CONTAINER_MEMBER_TYPE_GUID)
            || member.module != "Geometry"
            || !member.has_base(SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID)
        {
            return None;
        }
        match MemberLayout::new(member.version)? {
            MemberLayout::Listed => read_listed(bytes, at, entity).map(|container| Self {
                start: frame.start,
                ..container
            }),
            MemberLayout::Contained => Some(Self {
                start: frame.start,
                visibility: decode_sketch_visibility_member(bytes, at, entity)?,
                display_name: decode_sketch_member_display_name(bytes, at),
                listed: false,
                records: parse_sketch_member_run_with_offsets(bytes, at, entity, Some(offsets)),
            }),
        }
    }
}

/// Read a member of type version 3: the display name and the member list
/// follow the visibility flag.
pub(super) fn read_listed(bytes: &[u8], at: usize, entity: u64) -> Option<OlderContainer> {
    if View::u64_le_at(bytes, at + prefix::ENTITY_SUFFIX)? != entity
        || bytes.get(at + prefix::ZERO_RUN..at + prefix::OWNER_REFERENCE)? != [0; 4]
    {
        return None;
    }
    let mut ordinal_at = at + prefix::OWNER_REFERENCE;
    let owner = take_reference(bytes, &mut ordinal_at)?;
    let (owner, owner_type) = owner.local()?;
    if owner == 0
        || owner_type.is_some_and(|guid| !guid.eq_ignore_ascii_case(SKETCH_FRAME_TYPE_GUID))
    {
        return None;
    }
    let state = |field: usize| match bytes.get(ordinal_at + field - prefix::STREAM_ORDINAL) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };
    let mut visibility = DesignSketchVisibility::new(
        NonZeroU32::new(View::u32_le_at(bytes, ordinal_at)?)?,
        u64_from_index(ordinal_at),
        state(prefix::VISIBLE)?,
    )
    .ok()?;
    visibility.sketch_flag = state(prefix::SKETCH_FLAG)?;
    let name_at = ordinal_at + prefix::TAIL_MARKER - prefix::STREAM_ORDINAL;
    let (name, name_end) = lp_utf16_bounded_view(bytes, name_at, 0..=256, Utf16Controls::Allow)?;
    if bytes.get(name_end + run_head::ZERO_BYTE) != Some(&run_head::ZERO_BYTE_VALUE) {
        return None;
    }
    let name = name.to_string();
    Some(OlderContainer {
        start: at,
        visibility,
        display_name: (!name.trim().is_empty() && !name.chars().any(char::is_control))
            .then_some(name),
        listed: true,
        records: member_run_at(
            bytes,
            name_end + run_head::MEMBER_COUNT,
            owner_type.is_some(),
        )
        .unwrap_or_default(),
    })
}
