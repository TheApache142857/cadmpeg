// SPDX-License-Identifier: Apache-2.0
//! The occurrence placement that the relation of a `Component Insert` names,
//! read by the version of its base type.

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{
    lp_ascii_strict, lp_utf16_bounded_view, take_reference, Reference, Utf16Controls,
};
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

use super::{same_external_target, take_legacy_occurrence_reference, LegacyOccurrenceTarget};

/// Base type of an occurrence placement. Its version selects the members.
pub(crate) const OCCURRENCE_BASE_TYPE_GUID: &str = "D4CBC599-0FFB-4D32-BF14-A7F0AFA25013";
/// Base type version whose members a document of the corpus shows.
pub(crate) const QUALIFIED_BASE_VERSION: u32 = 11;

const PATH_ELEMENTS_MAX: usize = 256;
const ROLE_UNITS_MAX: usize = 256;

/// The members that a version of the base type adds to an occurrence placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Members {
    /// Version 5: none.
    Bare,
    /// Version 6: a zero byte before the repeated target.
    Separated,
    /// One flag before the ordinal, and the zero byte. No type version is known
    /// to have this form.
    Flagged,
    /// Version 11: two flags, the placement at the insertion, a metadata
    /// reference, and the zero byte.
    Qualified,
}

impl Members {
    fn of(version: Option<u32>) -> &'static [Self] {
        match version {
            Some(5) => &[Self::Bare],
            Some(6) => &[Self::Separated],
            Some(QUALIFIED_BASE_VERSION) => &[Self::Qualified],
            _ => &[Self::Bare, Self::Separated, Self::Flagged, Self::Qualified],
        }
    }

    fn flags(self) -> usize {
        match self {
            Self::Bare | Self::Separated => 0,
            Self::Flagged => 1,
            Self::Qualified => 2,
        }
    }
}

/// An occurrence placement as a `Component Insert` uses it.
pub(crate) struct InsertCarrier {
    pub(crate) role: String,
    pub(crate) role_offset: usize,
    pub(crate) occurrence_key: Located<DesignRelaxedGuidText>,
    /// The current placement; absent for the identity.
    pub(crate) matrix: Option<Located<SketchPlacementMatrix>>,
}

/// The occurrence placement `record_index` at `at`, up to the next indexed
/// header, by the members of `base_version`. An unknown version needs one
/// member list that fits.
pub(crate) fn insert_carrier(
    bytes: &[u8],
    at: usize,
    record_index: u64,
    base_version: Option<u32>,
) -> Option<InsertCarrier> {
    let mut readings = Members::of(base_version)
        .iter()
        .filter_map(|members| read(bytes, at, record_index, *members));
    let carrier = readings.next()?;
    readings.next().is_none().then_some(carrier)
}

enum Target<'a> {
    /// A reference that states the identity of the source occurrence.
    Occurrence(LegacyOccurrenceTarget<'a>),
    /// A cross-document reference that states the occurrence role.
    Document(Reference<String, String>),
}

impl Target<'_> {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Occurrence(left), Self::Occurrence(right)) => left.names_same(right),
            (Self::Document(left), Self::Document(right)) => same_external_target(left, right),
            _ => false,
        }
    }

    fn names_component(&self) -> bool {
        match self {
            Self::Occurrence(target) => target.type_guid.eq_ignore_ascii_case(COMPONENT_GUID),
            Self::Document(target) => target
                .document_type()
                .is_some_and(|guid| guid.eq_ignore_ascii_case(COMPONENT_GUID)),
        }
    }
}

fn target<'a>(bytes: &'a [u8], at: &mut usize) -> Option<Target<'a>> {
    let mut end = *at;
    if let Some(occurrence) = take_legacy_occurrence_reference(bytes, &mut end) {
        *at = end;
        return Some(Target::Occurrence(occurrence));
    }
    match take_reference(bytes, at)? {
        reference @ Reference::CrossDocument { .. } => {
            Some(Target::Document(reference.into_owned()))
        }
        _ => None,
    }
}

fn flag(bytes: &[u8], at: &mut usize) -> Option<bool> {
    let value = match bytes.get(*at)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    *at += 1;
    Some(value)
}

fn word(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let value = View::u32_le_at(bytes, *at)?;
    *at += 4;
    Some(value)
}

/// An identity flag, and the matrix that follows a clear one.
pub(crate) enum Placement {
    Identity,
    Matrix(Located<SketchPlacementMatrix>),
}

impl Placement {
    pub(crate) fn matrix(self) -> Option<Located<SketchPlacementMatrix>> {
        match self {
            Self::Identity => None,
            Self::Matrix(matrix) => Some(matrix),
        }
    }
}

pub(crate) fn placement(bytes: &[u8], at: &mut usize) -> Option<Placement> {
    if flag(bytes, at)? {
        return Some(Placement::Identity);
    }
    let offset = *at;
    let value = cadmpeg_f3d_native::bytes::matrix_rows_at(bytes, offset)?
        .try_into()
        .ok()?;
    *at += 16 * 8;
    Some(Placement::Matrix(Located {
        value,
        offset: u64_from_index(offset),
    }))
}

fn guid(bytes: &[u8], at: &mut usize) -> Option<Located<DesignRelaxedGuidText>> {
    let offset = u64_from_index(at.checked_add(4)?);
    let (text, end) = lp_utf16_bounded_view(bytes, *at, 36..=36, Utf16Controls::Allow)?;
    *at = end;
    Some(Located {
        value: text.to_string().try_into().ok()?,
        offset,
    })
}

fn read(bytes: &[u8], at: usize, record_index: u64, members: Members) -> Option<InsertCarrier> {
    let (tag, mut at) = lp_ascii_strict(bytes, at, 3..=3)?;
    if !tag.bytes().all(|byte| byte.is_ascii_digit()) || View::u64_le_at(bytes, at)? != record_index
    {
        return None;
    }
    at += 8;
    let (_, mut at) = lp_ascii_strict(bytes, at, 0..=256)?;
    let at = &mut at;
    let mut placed = None;
    if flag(bytes, at)? {
        let count = usize::try_from(word(bytes, at)?).ok()?;
        if !(1..=PATH_ELEMENTS_MAX).contains(&count) {
            return None;
        }
        for _ in 0..count {
            placed = if bytes.get(*at) == Some(&0) {
                *at += 1;
                None
            } else {
                Some(target(bytes, at)?)
            };
            word(bytes, at)?;
        }
    }
    *at = PropertyBlock::read(bytes, *at)?.end();
    for _ in 0..members.flags() {
        flag(bytes, at)?;
    }
    if word(bytes, at)? == 0 {
        return None;
    }
    if members == Members::Qualified {
        placement(bytes, at)?;
    }
    guid(bytes, at)?;
    let occurrence_key = guid(bytes, at)?;
    if members == Members::Qualified {
        let Reference::CrossSegment { .. } = take_reference(bytes, at)? else {
            return None;
        };
    }
    if members != Members::Bare && flag(bytes, at)? {
        return None;
    }
    let repeated = target(bytes, at)?;
    if !repeated.names_component() || placed.is_some_and(|placed| !placed.same(&repeated)) {
        return None;
    }
    let matrix = placement(bytes, at)?.matrix();
    if word(bytes, at)? != 0 {
        return None;
    }
    let role_offset = at.checked_add(4)?;
    let (role, end) = lp_utf16_bounded_view(bytes, *at, 1..=ROLE_UNITS_MAX, Utf16Controls::Allow)?;
    *at = end;
    if let Target::Document(reference) = &repeated {
        if !reference.link_name().is_some_and(|name| role.eq_str(name)) {
            return None;
        }
    }
    if flag(bytes, at)? {
        return None;
    }
    let (owner, _) = take_reference(bytes, at)?.into_local()?;
    let ends_at_header = crate::metastream::indexed_record_header_at(bytes, *at).is_some();
    (owner != 0 && ends_at_header).then(|| InsertCarrier {
        role: role.to_string(),
        role_offset,
        occurrence_key,
        matrix,
    })
}
