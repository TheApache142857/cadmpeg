// SPDX-License-Identifier: Apache-2.0
//! The occurrence placement that the relation of a `Component Insert` names,
//! read by the version of its base type.

use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{
    lp_ascii_strict, lp_utf16_bounded_view, take_reference, Reference, Utf16Controls,
};
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

use super::{same_external_document, take_legacy_occurrence_reference, LegacyOccurrenceTarget};

/// Base type of an occurrence placement. Its version selects the members.
pub(crate) const OCCURRENCE_BASE_TYPE_GUID: &str = "D4CBC599-0FFB-4D32-BF14-A7F0AFA25013";

/// The versions of the occurrence base type with a stated member list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OccurrenceBaseVersion {
    V5,
    V6,
    V11,
}

impl OccurrenceBaseVersion {
    pub(crate) fn of(version: u32) -> Option<Self> {
        match version {
            5 => Some(Self::V5),
            6 => Some(Self::V6),
            11 => Some(Self::V11),
            _ => None,
        }
    }

    fn members(self) -> Members {
        match self {
            Self::V5 => Members::Bare,
            Self::V6 => Members::Separated,
            Self::V11 => Members::Qualified,
        }
    }
}

const PATH_ELEMENTS_MAX: usize = 256;
const ROLE_UNITS_MAX: usize = 256;

/// The members that a version of the base type adds to an occurrence placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Members {
    /// None.
    Bare,
    /// A zero byte before the repeated target.
    Separated,
    /// One flag before the ordinal, and the zero byte.
    Flagged,
    /// Two flags, a metadata reference, and the zero byte.
    Attributed,
    /// The members of `Attributed`, and the placement at the insertion.
    Qualified,
}

impl Members {
    const ALL: [Self; 5] = [
        Self::Bare,
        Self::Separated,
        Self::Flagged,
        Self::Attributed,
        Self::Qualified,
    ];

    fn flags(self) -> usize {
        match self {
            Self::Bare | Self::Separated => 0,
            Self::Flagged => 1,
            Self::Attributed | Self::Qualified => 2,
        }
    }

    fn names_metadata(self) -> bool {
        matches!(self, Self::Attributed | Self::Qualified)
    }
}

/// An occurrence placement as a `Component Insert` uses it.
pub(crate) struct InsertCarrier {
    pub(crate) role: String,
    pub(crate) role_offset: usize,
    pub(crate) occurrence_key: Located<DesignRelaxedGuidText>,
    pub(crate) placement: Placement,
    /// Whether a document of the corpus shows this form for this version of
    /// the base type.
    pub(crate) is_proven: bool,
}

/// The occurrence placement `record_index` at `at`, up to the next indexed
/// header, by the members of `version`, else by the one other member list that
/// fits.
pub(crate) fn insert_carrier(
    bytes: &[u8],
    at: usize,
    record_index: u64,
    version: Option<OccurrenceBaseVersion>,
) -> Option<InsertCarrier> {
    let stated = version.map(OccurrenceBaseVersion::members);
    let read = |members| read(bytes, at, record_index, members);
    if let Some(carrier) = stated.and_then(read) {
        let is_proven = carrier.is_proven && version == Some(OccurrenceBaseVersion::V11);
        return Some(InsertCarrier {
            is_proven,
            ..carrier
        });
    }
    let others = Members::ALL.into_iter().filter(|it| Some(*it) != stated);
    let carrier = sole(others.filter_map(read))?;
    Some(InsertCarrier {
        is_proven: false,
        ..carrier
    })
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
            (Self::Document(left), Self::Document(right)) => same_external_document(left, right),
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
    let mut end = *at;
    let reference = take_reference(bytes, &mut end)?;
    matches!(reference, Reference::CrossDocument { .. }).then(|| {
        *at = end;
        Target::Document(reference.into_owned())
    })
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
#[derive(Clone, Copy)]
pub(crate) enum Placement {
    /// The identity, with the offset of its flag.
    Identity(u64),
    Matrix(Located<SketchPlacementMatrix>),
}

impl Placement {
    pub(crate) fn matrix(self) -> Option<Located<SketchPlacementMatrix>> {
        match self {
            Self::Identity(_) => None,
            Self::Matrix(matrix) => Some(matrix),
        }
    }

    /// The matrix, or the identity at the offset of its flag.
    pub(crate) fn located(self) -> Located<SketchPlacementMatrix> {
        match self {
            Self::Identity(offset) => Located {
                value: SketchPlacementMatrix::IDENTITY,
                offset,
            },
            Self::Matrix(matrix) => matrix,
        }
    }
}

pub(crate) fn placement(bytes: &[u8], at: &mut usize) -> Option<Placement> {
    let flag_at = u64_from_index(*at);
    if flag(bytes, at)? {
        return Some(Placement::Identity(flag_at));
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

/// The instance name of the record `record_index` at `at`, and the offset after
/// it.
fn instance_name(bytes: &[u8], at: usize, record_index: u64) -> Option<(&str, usize)> {
    let (tag, at) = lp_ascii_strict(bytes, at, 3..=3)?;
    if !tag.bytes().all(|byte| byte.is_ascii_digit()) || View::u64_le_at(bytes, at)? != record_index
    {
        return None;
    }
    lp_ascii_strict(bytes, at.checked_add(8)?, 0..=256)
}

/// The link name of the source document that the path of the record
/// `record_index` at `at` ends with, and its offset.
pub(crate) fn source_link_name(
    bytes: &[u8],
    at: usize,
    record_index: u64,
) -> Option<(String, usize)> {
    let (_, mut at) = instance_name(bytes, at, record_index)?;
    let at = &mut at;
    if !flag(bytes, at)? {
        return None;
    }
    let count = usize::try_from(word(bytes, at)?).ok()?;
    if !(1..=PATH_ELEMENTS_MAX).contains(&count) {
        return None;
    }
    for _ in 1..count {
        if bytes.get(*at) == Some(&0) {
            *at += 1;
        } else {
            target(bytes, at)?;
        }
        word(bytes, at)?;
    }
    let start = *at;
    let Target::Document(reference) = target(bytes, at)? else {
        return None;
    };
    let name = reference.link_name()?;
    let name_at = (start..*at).rev().find(|&at| {
        lp_utf16_bounded_view(bytes, at, 1..=ROLE_UNITS_MAX, Utf16Controls::Allow)
            .is_some_and(|(text, _)| text.eq_str(name))
    })?;
    Some((name.to_owned(), name_at.checked_add(4)?))
}

fn read(bytes: &[u8], at: usize, record_index: u64, members: Members) -> Option<InsertCarrier> {
    let (name, mut at) = instance_name(bytes, at, record_index)?;
    let at = &mut at;
    let mut placed = None;
    let mut elements = 0;
    if flag(bytes, at)? {
        let count = usize::try_from(word(bytes, at)?).ok()?;
        if !(1..=PATH_ELEMENTS_MAX).contains(&count) {
            return None;
        }
        elements = count;
        for element in 1..=count {
            if bytes.get(*at) == Some(&0) {
                *at += 1;
                placed = None;
            } else if let Some(target) = target(bytes, at) {
                placed = Some(target);
            } else if element < count {
                take_reference(bytes, at)?;
            } else {
                return None;
            }
            word(bytes, at)?;
        }
    }
    let has_block = bytes.get(*at) == Some(&1);
    *at = PropertyBlock::read(bytes, *at)?.end();
    let mut last_flag = false;
    for _ in 0..members.flags() {
        last_flag = flag(bytes, at)?;
    }
    if word(bytes, at)? == 0 {
        return None;
    }
    if members == Members::Qualified {
        placement(bytes, at)?;
    }
    guid(bytes, at)?;
    let occurrence_key = guid(bytes, at)?;
    let mut has_plain_metadata = true;
    if members.names_metadata() {
        let Reference::CrossSegment {
            target,
            inline_type_guid,
            ..
        } = take_reference(bytes, at)?
        else {
            return None;
        };
        has_plain_metadata = target != 0 && inline_type_guid.is_none();
    }
    if members != Members::Bare && flag(bytes, at)? {
        return None;
    }
    let has_proven_path = elements == 1 && placed.is_some();
    let repeated = target(bytes, at)?;
    if placed.is_some_and(|placed| !placed.same(&repeated)) {
        return None;
    }
    let placement = placement(bytes, at)?;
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
    let (owner, owner_type) = take_reference(bytes, at)?.into_local()?;
    let ends_at_header = crate::metastream::indexed_record_header_at(bytes, *at).is_some();
    (owner != 0 && ends_at_header).then(|| InsertCarrier {
        role: role.to_string(),
        role_offset,
        occurrence_key,
        placement,
        is_proven: matches!(repeated, Target::Occurrence(_))
            && repeated.names_component()
            && has_proven_path
            && name.is_empty()
            && has_block
            && !last_flag
            && has_plain_metadata
            && owner_type.is_none(),
    })
}
