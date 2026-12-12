// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use crate::bytes::local_reference_target;
use crate::layout::{
    joint_origin_direct_carrier_369 as short, joint_origin_direct_carrier_391 as long,
    joint_origin_direct_carrier_412 as extended, joint_origin_direct_carrier_v16 as counted,
    joint_origin_direct_carrier_v6_counted as counted_v6, joint_origin_scope_carrier_separation,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginTransform, DesignParameterScope,
};

const SCOPE_TYPE_GUID: &str = "02E8AA49-08B8-439C-A8C7-221BE20143D8";
const PLACEMENT_TYPE_GUID: &str = "7B6C3C2D-4096-4E6D-B225-699E8C2D9355";
/// One marked input reference is as wide as the marked scope backlink that
/// ends the carrier.
const INPUT_REFERENCE_LEN: usize = counted::LEN - counted::SCOPE_BACKLINK;
/// The input counts of a version-16 carrier whose frame the decoder reads.
const INPUT_COUNTS: std::ops::RangeInclusive<u32> = 1..=4;
/// The input counts of a counted version-6 carrier whose frame the decoder reads.
const VERSION_6_INPUT_COUNTS: std::ops::RangeInclusive<u32> = 1..=3;
/// The input counts of the 399- and 421-byte carriers, whose length and
/// registered type select the frame without a check of the input run.
const LENGTH_SELECTED_COUNTS: [u32; 2] = [2, 4];

/// The input count of a counted carrier of `length` bytes, one input per
/// 11 bytes beyond the one-input length `one_input`, when `counts` holds it.
fn implied_inputs(
    length: usize,
    one_input: usize,
    counts: std::ops::RangeInclusive<u32>,
) -> Option<u32> {
    let extra = length.checked_sub(one_input)?;
    if extra % INPUT_REFERENCE_LEN != 0 {
        return None;
    }
    let inputs = u32::try_from(extra / INPUT_REFERENCE_LEN + 1).ok()?;
    counts.contains(&inputs).then_some(inputs)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointOriginCarrierEvidence {
    pub(crate) frame_length: u64,
    pub(crate) prefix: NativeBytes,
    pub(crate) scope_backlink: NativeBytes<[u8; 11]>,
}

pub(crate) struct DirectJointOriginCarrier {
    pub(crate) record_index: u32,
    pub(crate) start: u64,
    pub(crate) length: usize,
    pub(crate) matrix: usize,
    pub(crate) scope_backlink: usize,
    pub(crate) construction_reference: usize,
    pub(crate) reference_suffix: &'static [u8],
    prefix_marker: Option<usize>,
    /// The input run that `admits_inputs` checks; `None` for a form whose
    /// input run is unchecked.
    inputs: Option<InputRun>,
    version: u32,
}

/// `count` marked input references from offset `first_at`, after the u32
/// count at offset `count_at`.
#[derive(Clone, Copy)]
struct InputRun {
    count: u32,
    count_at: usize,
    first_at: usize,
}

impl DirectJointOriginCarrier {
    /// The carrier forms of `length` bytes that the first reference of
    /// `scope` can name.
    pub(crate) fn for_scope(scope: &DesignParameterScope, length: usize) -> Vec<Self> {
        Self::forms(scope)
            .map(|forms| {
                forms
                    .into_iter()
                    .chain(Self::counted(scope, length))
                    .chain(Self::counted_version_6(scope, length))
                    .filter(|carrier| carrier.length == length)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The index and start of the carrier that the first reference of `scope`
    /// names.
    pub(crate) fn location(scope: &DesignParameterScope) -> Option<(u32, u64)> {
        if scope.kind() != DesignFeatureKind::JointOrigin {
            return None;
        }
        let record_index = scope.record_index.checked_add(1)?;
        if scope.reference_members().values().next() != Some(&record_index) {
            return None;
        }
        let start = scope
            .paired_byte_offset()
            .checked_add(u64_from_index(joint_origin_scope_carrier_separation::LEN))?;
        Some((record_index, start))
    }

    fn forms(scope: &DesignParameterScope) -> Option<[Self; 3]> {
        let (record_index, start) = Self::location(scope)?;
        let short = Self {
            record_index,
            start,
            length: short::LEN,
            matrix: short::MATRIX,
            scope_backlink: short::SCOPE_BACKLINK,
            construction_reference: short::CONSTRUCTION_REFERENCE,
            reference_suffix: &short::ZERO_AFTER_REFERENCE_VALUE,
            prefix_marker: None,
            inputs: None,
            version: 6,
        };
        let long = Self {
            length: long::LEN,
            matrix: long::MATRIX,
            scope_backlink: long::SCOPE_BACKLINK,
            ..short
        };
        let extended = Self {
            record_index,
            start,
            length: extended::LEN,
            matrix: extended::MATRIX,
            scope_backlink: extended::SCOPE_BACKLINK,
            construction_reference: extended::CONSTRUCTION_REFERENCE,
            reference_suffix: &extended::REFERENCE_SUFFIX_VALUE,
            prefix_marker: None,
            inputs: None,
            version: 8,
        };
        Some([short, long, extended])
    }

    /// The version-16 carrier of `length` bytes, whose input run holds one
    /// reference per 11 bytes beyond the one-input form, for each count in `INPUT_COUNTS`.
    fn counted(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        let (record_index, start) = Self::location(scope)?;
        let inputs = implied_inputs(length, counted::LEN, INPUT_COUNTS)?;
        Some(Self {
            record_index,
            start,
            length,
            matrix: counted::MATRIX,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            construction_reference: counted::CONSTRUCTION_REFERENCE,
            reference_suffix: &counted::REFERENCE_SUFFIX_VALUE,
            prefix_marker: Some(counted::PREFIX_MARKER),
            inputs: (!LENGTH_SELECTED_COUNTS.contains(&inputs)).then_some(InputRun {
                count: inputs,
                count_at: counted::INPUT_COUNT,
                first_at: counted::FIRST_INPUT_REFERENCE,
            }),
            version: 16,
        })
    }

    /// The counted version-6 carrier of `length` bytes, whose input run holds
    /// one reference per 11 bytes beyond the one-input form, for each count in
    /// `VERSION_6_INPUT_COUNTS`.
    fn counted_version_6(scope: &DesignParameterScope, length: usize) -> Option<Self> {
        let (record_index, start) = Self::location(scope)?;
        let inputs = implied_inputs(length, counted_v6::LEN, VERSION_6_INPUT_COUNTS)?;
        Some(Self {
            record_index,
            start,
            length,
            matrix: counted_v6::MATRIX,
            scope_backlink: length.checked_sub(INPUT_REFERENCE_LEN)?,
            construction_reference: counted_v6::CONSTRUCTION_REFERENCE,
            reference_suffix: &counted_v6::ZERO_AFTER_REFERENCE_VALUE,
            prefix_marker: None,
            inputs: Some(InputRun {
                count: inputs,
                count_at: counted_v6::INPUT_COUNT,
                first_at: counted_v6::FIRST_INPUT_REFERENCE,
            }),
            version: 6,
        })
    }

    /// Whether `frame` stores the input count that the length of this form
    /// implies, followed by that many marked references to records, for a
    /// form whose input run is checked.
    pub(crate) fn admits_inputs(&self, frame: &[u8]) -> bool {
        self.inputs.is_none_or(|run| {
            cadmpeg_core::decode::View::u32_le_at(frame, run.count_at) == Some(run.count)
                && (0..run.count).all(|input| {
                    usize::try_from(input)
                        .ok()
                        .and_then(|input| input.checked_mul(INPUT_REFERENCE_LEN))
                        .and_then(|delta| run.first_at.checked_add(delta))
                        .and_then(|at| local_reference_target(frame, at, false))
                        .is_some_and(|index| index != 0)
                })
        })
    }

    pub(crate) fn has_registered_types(
        &self,
        scope: &DesignParameterScope,
        types: &HashMap<u64, (&str, u32)>,
    ) -> bool {
        let matches = |record_index, expected_guid: &str, expected_version| {
            types
                .get(&u64::from(record_index))
                .is_some_and(|(guid, version)| {
                    guid.eq_ignore_ascii_case(expected_guid) && *version == expected_version
                })
        };
        matches(scope.record_index, SCOPE_TYPE_GUID, 2)
            && matches(self.record_index, PLACEMENT_TYPE_GUID, self.version)
    }

    pub(crate) fn construction_index(
        &self,
        prefix: &[u8],
        scope_backlink: &[u8; 11],
        scope_record_index: u32,
    ) -> Option<u32> {
        let reference_offset = self.construction_reference - short::ZERO_PREFIX;
        let suffix_offset = reference_offset + scope_backlink.len();
        let marker = self.prefix_marker.map(|at| at - short::ZERO_PREFIX);
        if prefix
            .get(..reference_offset)?
            .iter()
            .enumerate()
            .any(|(at, byte)| *byte != u8::from(marker == Some(at)))
            || prefix.get(suffix_offset..)? != self.reference_suffix
            || local_reference_target(scope_backlink, 0, false) != Some(scope_record_index)
        {
            return None;
        }
        local_reference_target(prefix, reference_offset, false).filter(|index| *index != 0)
    }

    pub(crate) fn matches_offsets(&self, frame: &DesignJointOriginTransform) -> bool {
        self.start.checked_add(u64_from_index(self.matrix))
            == Some(frame.joint_origin_transform_offset)
            && frame.reference.as_ref().is_some_and(|reference| {
                reference.joint_origin_reference != 0
                    && self
                        .start
                        .checked_add(u64_from_index(self.construction_reference + 1))
                        == Some(reference.joint_origin_reference_offset)
            })
    }
}
