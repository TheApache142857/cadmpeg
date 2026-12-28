// SPDX-License-Identifier: Apache-2.0
//! The Geometry member that follows the entity header of a sketch container.

use super::{member_run_at, SKETCH_FRAME_TYPE_GUID};
use crate::layout::sketch_container_visibility_member_prefix as prefix;
use crate::layout::sketch_item_geometry_member_run_head as run_head;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::utf16::Utf16View;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded_view, take_reference, Reference, Utf16Controls};
use cadmpeg_f3d_native::records::identity::Located;
use std::num::{NonZeroU32, NonZeroU64};

/// The member layout that the version of the member type selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GeometryMemberLayout {
    /// Version 3: the display name follows the visibility flag. The member
    /// names no container; the container that lists the sketch gives it.
    Listed,
    /// Version 4: a direct-container reference precedes the display name.
    Contained,
}

impl GeometryMemberLayout {
    pub(super) fn new(version: u32) -> Option<Self> {
        match version {
            3 => Some(Self::Listed),
            4 => Some(Self::Contained),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(super) struct GeometryMember<'a> {
    pub(super) ordinal: NonZeroU32,
    pub(super) ordinal_offset: usize,
    pub(super) sketch_flag: bool,
    pub(super) visible: bool,
    pub(super) container: Option<NonZeroU64>,
    name: Option<Utf16View<'a>>,
    member_count_at: Option<usize>,
    typed_references: bool,
}

impl<'a> GeometryMember<'a> {
    pub(super) fn read(
        bytes: &'a [u8],
        at: usize,
        entity_suffix: u64,
        layout: GeometryMemberLayout,
    ) -> Option<Self> {
        if View::u64_le_at(bytes, at + prefix::ENTITY_SUFFIX)? != entity_suffix
            || bytes.get(at + prefix::ZERO_RUN..at + prefix::OWNER_REFERENCE)? != [0; 4]
        {
            return None;
        }
        let mut cursor = at + prefix::OWNER_REFERENCE;
        let owner = take_reference(bytes, &mut cursor)?;
        let (owner, owner_type) = owner.local()?;
        let owner_type_fits = owner_type.is_none_or(|guid| {
            layout == GeometryMemberLayout::Listed
                && guid.eq_ignore_ascii_case(SKETCH_FRAME_TYPE_GUID)
        });
        if owner == 0 || !owner_type_fits {
            return None;
        }
        let typed_references = owner_type.is_some();
        let ordinal_offset = cursor;
        let state = |field: usize| match bytes.get(ordinal_offset + field - prefix::STREAM_ORDINAL)
        {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        };
        let ordinal = NonZeroU32::new(View::u32_le_at(bytes, ordinal_offset)?)?;
        let sketch_flag = state(prefix::SKETCH_FLAG)?;
        let visible = state(prefix::VISIBLE)?;
        let mut cursor = ordinal_offset + prefix::TAIL_MARKER - prefix::STREAM_ORDINAL;
        let zero_byte_after = |name_end: usize| {
            bytes.get(name_end + run_head::ZERO_BYTE) == Some(&run_head::ZERO_BYTE_VALUE)
        };
        let (container, name) = match layout {
            GeometryMemberLayout::Listed => {
                let name = lp_utf16_bounded_view(
                    bytes,
                    cursor,
                    0..=bytes.len() / 2,
                    Utf16Controls::Allow,
                )?;
                if !zero_byte_after(name.1) {
                    return None;
                }
                (None, Some(name))
            }
            GeometryMemberLayout::Contained => {
                let container = match take_reference(bytes, &mut cursor)? {
                    Reference::Null => None,
                    reference => {
                        let (target, None) = reference.local()? else {
                            return None;
                        };
                        Some(NonZeroU64::new(target)?)
                    }
                };
                let name = lp_utf16_bounded_view(bytes, cursor, 0..=256, Utf16Controls::Allow);
                (container, name)
            }
        };
        let member_count_at = name
            .as_ref()
            .filter(|(_, end)| zero_byte_after(*end))
            .map(|(_, end)| end + run_head::MEMBER_COUNT);
        Some(Self {
            ordinal,
            ordinal_offset,
            sketch_flag,
            visible,
            container,
            name: name.map(|(name, _)| name),
            member_count_at,
            typed_references,
        })
    }

    /// The records that the member lists.
    pub(super) fn records(&self, bytes: &[u8]) -> Option<Vec<Located<u32>>> {
        member_run_at(bytes, self.member_count_at?, self.typed_references)
    }

    /// The stored name, when it is not blank and has no control character.
    pub(super) fn display_name(&self) -> Option<String> {
        let name = self.name.as_ref()?.to_string();
        (!name.trim().is_empty() && !name.chars().any(char::is_control)).then_some(name)
    }
}
