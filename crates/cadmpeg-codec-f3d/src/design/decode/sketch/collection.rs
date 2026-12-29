// SPDX-License-Identifier: Apache-2.0
//! The type rows of the ordinal collections that list the sketches.

use super::SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID;
use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;

pub(in crate::design::decode) const SKETCH_COLLECTION_TYPE_GUID: &str =
    "5275CBA4-3D7D-40DC-A651-1DFF3FC8AFBF";

/// The type versions of a sketch collection whose member list the decoder
/// reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchCollectionVersion {
    V3,
    V4,
}

impl SketchCollectionVersion {
    pub(in crate::design::decode) fn new(version: u32) -> Option<Self> {
        match version {
            3 => Some(Self::V3),
            4 => Some(Self::V4),
            _ => None,
        }
    }

    /// The version that `row` registers for a sketch collection.
    pub(crate) fn of(row: &SegmentTypeData) -> Option<Self> {
        (row.is_type(SKETCH_COLLECTION_TYPE_GUID)
            && row.module == "Geometry"
            && row.has_base(SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID))
        .then(|| Self::new(row.version))
        .flatten()
    }
}
