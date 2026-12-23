// SPDX-License-Identifier: Apache-2.0
//! The members of the feature-scope base types, which end every parameter
//! scope (`f3d.md` §3.1, "Feature scope base block").

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{bounded_len, u64_from_index, View};

use crate::bytes::{lp_utf16_bounded, take_reference, Reference};
use crate::loss::F3dLossCode;
use crate::metastream::{primary_record_frames, MetaStream};
use crate::records::entity_header::{
    DesignFeatureTimeline, DesignTimelineItemHistory, SegmentTypeData, DESIGN_MODULE_FUSION,
};
use crate::records::feature::scope::DesignNamedScopeReferences;
use crate::records::identity::Located;
use cadmpeg_ir::report::loss::LossNote;

const SCOPE_BASE_TYPE_GUID: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
const EVALUATION_BASE_TYPE_GUID: &str = "E8BDB9D4-2E39-405C-B05E-E2206AD3F125";
const ITEM_BASE_TYPE_GUID: &str = "A0A15D26-1F3B-4120-A3F1-9CDDA189AB74";
/// Encoded length of a null reference, the least of all references.
const LEAST_REFERENCE: usize = 1;
const KEY_UNITS: usize = 36;
const KIND_UNITS: usize = 256;
const LABEL_UNITS: usize = 256;

/// The fields of the block that depend on the versions of the base types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::design::decode) struct ScopeBaseForm {
    /// Zero bytes between the occurrence key and the reference count.
    key_zeros: usize,
    /// The nullable reference after the tracked-results table.
    slot: bool,
    second_epoch: bool,
    /// The byte `01` before the no-result flag.
    marker: bool,
}

impl ScopeBaseForm {
    /// The specified forms.
    pub(in crate::design::decode) const ALL: [Self; 5] = [
        Self::new(1, false, false, false),
        Self::new(1, false, true, false),
        Self::new(3, false, true, false),
        Self::new(3, true, true, false),
        Self::new(3, true, true, true),
    ];

    const fn new(key_zeros: usize, slot: bool, second_epoch: bool, marker: bool) -> Self {
        Self {
            key_zeros,
            slot,
            second_epoch,
            marker,
        }
    }

    /// The form of the scopes of a stream with the base-type versions
    /// `scope`, `evaluation` and `item`.
    fn of_versions(scope: u32, evaluation: u32, item: u32) -> Option<Self> {
        let at = match (scope, evaluation, item) {
            (1, 2, 1) => 0,
            (1, 3, 1) => 1,
            (3, 3, 1) => 2,
            (4, 3, 1) => 3,
            (4, 3, 2) => 4,
            _ => return None,
        };
        Some(Self::ALL[at])
    }
}

/// What the type table of a stream states about the block of its scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::design::decode) enum StreamScopeForm {
    Stated(ScopeBaseForm),
    /// The table has no single row for each base type.
    Unstated,
    /// The versions of the scope, evaluation and item base types, for which
    /// no form is specified.
    Unspecified([u32; 3]),
}

impl StreamScopeForm {
    pub(in crate::design::decode) fn of<'a>(
        types: impl Iterator<Item = &'a SegmentTypeData> + Clone,
    ) -> Self {
        let version = |guid: &str| {
            sole(
                types
                    .clone()
                    .filter(|row| {
                        row.module == DESIGN_MODULE_FUSION
                            && row.type_guid.as_str().eq_ignore_ascii_case(guid)
                    })
                    .map(|row| row.version),
            )
        };
        let versions = (
            version(SCOPE_BASE_TYPE_GUID),
            version(EVALUATION_BASE_TYPE_GUID),
            version(ITEM_BASE_TYPE_GUID),
        );
        let (Some(scope), Some(evaluation), Some(item)) = versions else {
            return Self::Unstated;
        };
        ScopeBaseForm::of_versions(scope, evaluation, item)
            .map_or(Self::Unspecified([scope, evaluation, item]), Self::Stated)
    }

    /// The loss for a stream whose scopes are read without a specified form.
    pub(in crate::design::decode) fn version_loss(self, stream: &str) -> Option<LossNote> {
        let Self::Unspecified([scope, evaluation, item]) = self else {
            return None;
        };
        Some(F3dLossCode::FeatureScopeBaseVersionAssumed.note(format!(
            "Design scopes of {stream} have base type versions {scope}, {evaluation} and {item}, for which no member form is specified; the decoder reads each scope by the one specified form that ends at its paired header."
        )))
    }

    /// The loss for the scope at `start` whose members no admitted form reads.
    pub(in crate::design::decode) fn unread_loss(
        self,
        bytes: &[u8],
        stream: &str,
        start: usize,
        paired_at: usize,
    ) -> Option<LossNote> {
        (self != Self::Unstated && self.read(bytes, start, paired_at).is_none()).then(|| {
            F3dLossCode::FeatureScopeBaseUnread.note(format!(
                "Design scope at {start} in {stream} does not end at its paired header under the member form of its base type versions; the decoder states no feature for it."
            ))
        })
    }

    /// The block of the scope from `start` to its paired header `paired_at`.
    /// Without a stated form, the one specified form that closes gives it.
    pub(in crate::design::decode) fn read(
        self,
        bytes: &[u8],
        start: usize,
        paired_at: usize,
    ) -> Option<ScopeBaseBlock> {
        match self {
            Self::Stated(form) => ScopeBaseBlock::read(bytes, start, paired_at, form),
            Self::Unstated | Self::Unspecified(_) => sole(
                ScopeBaseForm::ALL
                    .into_iter()
                    .filter_map(|form| ScopeBaseBlock::read(bytes, start, paired_at, form)),
            ),
        }
    }
}

/// The blocks of the scope-class records of one Design stream.
pub(in crate::design::decode) struct ItemBlocks<'a> {
    bytes: &'a [u8],
    form: StreamScopeForm,
    /// The start and the member end of each record of a scope class.
    frames: HashMap<u64, (usize, usize)>,
}

impl<'a> ItemBlocks<'a> {
    /// No blocks where the primary index gives no record extents.
    pub(in crate::design::decode) fn new(meta: &MetaStream, bytes: &'a [u8]) -> Self {
        let items = meta
            .types
            .iter()
            .filter(|row| is_scope_class(row, meta.types.iter()))
            .flat_map(|row| row.entities.values().copied())
            .collect::<HashSet<_>>();
        let frames = if items.is_empty() {
            HashMap::new()
        } else {
            primary_record_frames(meta, bytes.len())
                .unwrap_or_default()
                .into_iter()
                .filter(|frame| items.contains(&frame.entity_id))
                .map(|frame| (frame.entity_id, (frame.start, frame.member_end)))
                .collect()
        };
        Self {
            bytes,
            form: StreamScopeForm::of(meta.types.iter()),
            frames,
        }
    }

    /// The history states of each item of `timeline` whose block is read. A
    /// state that the no-result flag of its item covers is not stated.
    pub(in crate::design::decode) fn histories(
        &self,
        timeline: &DesignFeatureTimeline,
    ) -> Vec<DesignTimelineItemHistory> {
        timeline
            .frame()
            .items()
            .iter()
            .filter_map(|item| {
                let (start, end) = *self.frames.get(&item.value)?;
                let block = self.form.read(self.bytes, start, end)?;
                let state = |at| {
                    let id = View::u32_le_at(self.bytes, at)?;
                    Some((id != u32::MAX).then_some(id))
                };
                let mut associated_records = Vec::new();
                for target in block.associated.iter().flatten().map(|entry| entry.target) {
                    if target != item.value && !associated_records.contains(&target) {
                        associated_records.push(target);
                    }
                }
                let history = DesignTimelineItemHistory {
                    record_index: item.value,
                    state: state(block.history_at)?,
                    associated_records,
                    previous_state: state(block.previous_history_at)?,
                };
                (history.state.is_none() || self.bytes.get(block.flags_at) == Some(&0))
                    .then_some(history)
            })
            .collect()
    }
}

/// Whether the base types of `row` in `types` include the scope base type.
pub(in crate::design::decode) fn is_scope_class<'a>(
    row: &'a SegmentTypeData,
    types: impl Iterator<Item = &'a SegmentTypeData> + Clone,
) -> bool {
    let mut row = row;
    for _ in 0..types.clone().count() {
        let Some(base) = row.base_type_guid.value() else {
            return false;
        };
        if base.as_str().eq_ignore_ascii_case(SCOPE_BASE_TYPE_GUID) {
            return true;
        }
        let Some(next) = types
            .clone()
            .find(|next| next.type_guid.as_str().eq_ignore_ascii_case(base.as_str()))
        else {
            return false;
        };
        row = next;
    }
    false
}

fn sole<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

/// A reference to a record of the same segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::design::decode) struct BlockReference {
    pub(in crate::design::decode) target: u32,
    /// Offset of the marker byte.
    pub(in crate::design::decode) at: usize,
    /// The reference stores the type GUID of its target.
    pub(in crate::design::decode) typed: bool,
}

/// The block of one scope. Each offset is an offset of the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::design::decode) struct ScopeBaseBlock {
    pub(in crate::design::decode) reference_count_at: usize,
    pub(in crate::design::decode) references: Vec<Option<BlockReference>>,
    pub(in crate::design::decode) history_at: usize,
    pub(in crate::design::decode) kind: String,
    /// Offset of the code-unit count of the family name.
    pub(in crate::design::decode) kind_at: usize,
    pub(in crate::design::decode) kind_end: usize,
    pub(in crate::design::decode) label: Option<String>,
    pub(in crate::design::decode) associated: Vec<Option<BlockReference>>,
    pub(in crate::design::decode) state_at: usize,
    pub(in crate::design::decode) results: BlockReference,
    pub(in crate::design::decode) slot: Option<BlockReference>,
    pub(in crate::design::decode) previous_history_at: usize,
    pub(in crate::design::decode) companion: BlockReference,
    /// Offset of the no-result flag; the rolled-back flag follows it.
    pub(in crate::design::decode) flags_at: usize,
    pub(in crate::design::decode) timestamps: BlockReference,
    pub(in crate::design::decode) closing: Option<BlockReference>,
}

impl ScopeBaseBlock {
    /// The references of the block store the type GUIDs of their targets.
    pub(in crate::design::decode) fn typed(&self) -> bool {
        self.references
            .iter()
            .flatten()
            .next()
            .unwrap_or(&self.results)
            .typed
    }

    /// The optional tail references, when each is a plain reference.
    pub(in crate::design::decode) fn plain_references(&self) -> Option<DesignNamedScopeReferences> {
        let plain = |reference: &BlockReference| {
            (!reference.typed).then(|| {
                Some(Located {
                    value: reference.target,
                    offset: u64_from_index(reference.at.checked_add(1)?),
                })
            })?
        };
        let nullable = |reference: &Option<BlockReference>| match reference {
            None => Some(None),
            Some(reference) => plain(reference).map(Some),
        };
        Some(DesignNamedScopeReferences {
            associated: self
                .associated
                .iter()
                .map(|reference| reference.as_ref().and_then(plain))
                .collect::<Option<_>>()?,
            middle: nullable(&self.slot)?,
            closing: nullable(&self.closing)?,
        })
    }

    fn read(bytes: &[u8], start: usize, paired_at: usize, form: ScopeBaseForm) -> Option<Self> {
        let bytes = bytes.get(..paired_at)?;
        let length = u32::try_from(KEY_UNITS).ok()?.to_le_bytes();
        sole(
            memchr::memmem::find_iter(bytes.get(start..)?, &length)
                .filter_map(|at| Self::read_at(bytes, start.checked_add(at)?, form)),
        )
    }

    /// The block whose occurrence key is at `key_at` and that fills `bytes`.
    fn read_at(bytes: &[u8], key_at: usize, form: ScopeBaseForm) -> Option<Self> {
        let (key, zeros_at) = lp_utf16_bounded(bytes, key_at, KEY_UNITS..=KEY_UNITS)?;
        if !crate::bytes::is_guid_hyphenated(&key) {
            return None;
        }
        let mut cursor = Cursor {
            bytes,
            at: zeros_at,
        };
        cursor.zeros(form.key_zeros)?;
        let reference_count_at = cursor.at;
        let references = cursor.references()?;
        let history_at = cursor.at;
        cursor.skip(4)?;
        let kind_at = cursor.at;
        let kind = cursor.text(KIND_UNITS)?;
        let kind_end = cursor.at;
        if cursor.word()? == 0 {
            return None;
        }
        cursor.zeros(4)?;
        let label = cursor.text(LABEL_UNITS)?;
        let associated = cursor.references()?;
        let state_at = cursor.at;
        cursor.skip(3)?;
        let results = cursor.reference()??;
        let slot = if form.slot { cursor.reference()? } else { None };
        let previous_history_at = cursor.at;
        cursor.skip(4)?;
        let EvaluationMembers {
            companion,
            flags_at,
            timestamps,
        } = cursor.evaluation(form)?;
        let flags = bytes.get(flags_at..flags_at + 2)?;
        let state = bytes.get(state_at..state_at + 3)?;
        if flags[0] == 0 && *state != [0; 3] {
            return None;
        }
        let closing = cursor.reference()?;
        cursor.zeros(1)?;
        (cursor.at == bytes.len()).then_some(Self {
            reference_count_at,
            references,
            history_at,
            kind,
            kind_at,
            kind_end,
            label: (!label.is_empty()).then_some(label),
            associated,
            state_at,
            results,
            slot,
            previous_history_at,
            companion,
            flags_at,
            timestamps,
            closing,
        })
    }
}

/// The members of the evaluation and item base types, from the evaluation
/// epoch to the record-timestamp table.
struct EvaluationMembers {
    companion: BlockReference,
    flags_at: usize,
    timestamps: BlockReference,
}

/// Null slots and construction references in the tail of a rigid-transform
/// record of type version 2.
const RIGID_TRANSFORM_SLOTS: usize = 7;
/// The slots of type version 3.
const RIGID_TRANSFORM_SLOTS_3: usize = 9;

/// The number of construction references in the tail at `at` that ends the
/// rigid-transform record of type version `version` at the end of `bytes`:
/// two zero bytes, one counted item reference, the nullable slots, the
/// members of the evaluation and item base types, a null reference and a
/// reference to the item.
pub(in crate::design::decode) fn rigid_transform_tail_references(
    bytes: &[u8],
    at: usize,
    version: u32,
    stream: StreamScopeForm,
) -> Option<usize> {
    let slots = match version {
        2 => RIGID_TRANSFORM_SLOTS,
        3 => RIGID_TRANSFORM_SLOTS_3,
        _ => return None,
    };
    let read = |form: ScopeBaseForm| {
        let mut cursor = Cursor { bytes, at };
        cursor.zeros(2)?;
        let items = cursor.references()?;
        let [Some(item)] = items.as_slice() else {
            return None;
        };
        let mut held = 0;
        for _ in 0..slots {
            held += usize::from(cursor.reference()?.is_some());
        }
        cursor.evaluation(form)?;
        cursor.zeros(1)?;
        let closing = cursor.reference()??;
        (closing.target == item.target && cursor.at == bytes.len()).then_some(held)
    };
    match stream {
        StreamScopeForm::Stated(form) => read(form),
        StreamScopeForm::Unstated | StreamScopeForm::Unspecified(_) => {
            ScopeBaseForm::ALL.into_iter().find_map(read)
        }
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn skip(&mut self, count: usize) -> Option<()> {
        self.at = self
            .at
            .checked_add(count)
            .filter(|at| *at <= self.bytes.len())?;
        Some(())
    }

    fn zeros(&mut self, count: usize) -> Option<()> {
        let start = self.at;
        self.skip(count)?;
        self.bytes
            .get(start..self.at)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())
    }

    fn word(&mut self) -> Option<u32> {
        let value = View::u32_le_at(self.bytes, self.at)?;
        self.skip(4)?;
        Some(value)
    }

    fn text(&mut self, units: usize) -> Option<String> {
        let (text, end) = lp_utf16_bounded(self.bytes, self.at, 0..=units)?;
        self.at = end;
        (!text.chars().any(char::is_control)).then_some(text)
    }

    /// A nullable reference to a record of the segment.
    fn reference(&mut self) -> Option<Option<BlockReference>> {
        let at = self.at;
        match take_reference(self.bytes, &mut self.at)? {
            Reference::Null => Some(None),
            Reference::Local {
                target,
                inline_type_guid,
            } => Some(Some(BlockReference {
                target: u32::try_from(target).ok().filter(|target| *target != 0)?,
                at,
                typed: inline_type_guid.is_some(),
            })),
            _ => None,
        }
    }

    fn evaluation(&mut self, form: ScopeBaseForm) -> Option<EvaluationMembers> {
        self.skip(4)?;
        let duration = View::f64_le_at(self.bytes, self.at)?;
        if !(duration.is_finite() && duration >= 0.0) {
            return None;
        }
        self.skip(8)?;
        if form.second_epoch {
            self.skip(4)?;
        }
        let companion = self.reference()??;
        if form.marker {
            (*self.bytes.get(self.at)? == 1).then_some(())?;
            self.skip(1)?;
        }
        let flags_at = self.at;
        self.skip(2)?;
        if self
            .bytes
            .get(flags_at..self.at)?
            .iter()
            .any(|flag| *flag > 1)
        {
            return None;
        }
        Some(EvaluationMembers {
            companion,
            flags_at,
            timestamps: self.reference()??,
        })
    }

    fn references(&mut self) -> Option<Vec<Option<BlockReference>>> {
        let count = self.word()?;
        let count = bounded_len(
            u64::from(count),
            LEAST_REFERENCE,
            self.bytes.len().checked_sub(self.at)?,
        )?;
        let mut out = Vec::new();
        for _ in 0..count {
            out.push(self.reference()?);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests;
