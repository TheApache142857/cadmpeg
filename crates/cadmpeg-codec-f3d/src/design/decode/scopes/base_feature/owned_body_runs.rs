// SPDX-License-Identifier: Apache-2.0

use super::{read_base_feature_entry_at, TimelineBodyOwner};
use crate::bytes::{take_reference, TYPED_LOCAL_REFERENCE_LEN};
use crate::layout::base_feature_result_body_entry as fixed_row;
use crate::layout::base_feature_result_body_prefix as prefix;
use crate::layout::timeline_owned_base_feature_typed_body_entry as typed_row;
use crate::metastream::IndexedRecordOffsets;
use crate::records::feature::base_feature::{local_reference_field, DesignBaseFeatureEntry};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::presentation::BODY_PRESENTATION_TYPE_GUID;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

pub(super) struct OwnedBodyRuns {
    pub(super) parameter_bodies: Vec<DesignBaseFeatureEntry<u64>>,
    pub(super) bodies: Vec<DesignBaseFeatureEntry<u64>>,
    pub(super) end: usize,
    pub(super) typed: bool,
}

pub(super) fn decode(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    scope: &DesignParameterScope,
    owner: TimelineBodyOwner,
) -> Result<Option<OwnedBodyRuns>, CodecError> {
    let Some(rows) = frame(stream, scope, owner.body_count) else {
        return Ok(None);
    };
    let typed = owner.paired && !owner.pastes && read_typed_entry(rows.window(), &mut 0).is_some();
    let width = if typed {
        typed_row::LEN
    } else {
        fixed_row::LEN
    };
    let Some(count) = rows.counted(u64_from_index(owner.body_count), 2 * width) else {
        return Ok(None);
    };
    let mut cursor = 0;
    let mut run = || -> Result<Option<Vec<DesignBaseFeatureEntry<u64>>>, CodecError> {
        let mut entries = ctx.alloc_filled_bounded(
            count,
            DesignBaseFeatureEntry {
                value: 0,
                offset: 0,
                field: [0; 6],
            },
            "decode F3D timeline-owned Base Feature body run",
        )?;
        for entry in &mut entries {
            let decoded = if typed {
                read_typed_entry(rows.window(), &mut cursor)
            } else {
                read_base_feature_entry_at(rows.window(), &mut cursor)
            };
            let Some(mut decoded) = decoded else {
                return Ok(None);
            };
            decoded.offset += u64_from_index(rows.position());
            *entry = decoded;
        }
        Ok(Some(entries))
    };
    let Some(parameter_bodies) = run()? else {
        return Ok(None);
    };
    let Some(bodies) = run()? else {
        return Ok(None);
    };
    Ok(Some(OwnedBodyRuns {
        parameter_bodies,
        bodies,
        end: rows.position() + cursor,
        typed,
    }))
}

/// Whether the records of each pair at the same position of the two runs name
/// each other as the parameter body and the design body.
pub(super) fn records_pair(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    parameter_bodies: &[DesignBaseFeatureEntry<u64>],
    bodies: &[DesignBaseFeatureEntry<u64>],
) -> bool {
    let companion = |record: u64| {
        let start = *records.offsets(u32::try_from(record).ok()?).first()?;
        companion_body(bytes.get(start..)?)
    };
    parameter_bodies.len() == bodies.len()
        && parameter_bodies.iter().zip(bodies).all(|(first, second)| {
            companion(first.value)
                .zip(companion(second.value))
                .is_some_and(|((one, target), (other, back))| {
                    one != other && target == second.value && back == first.value
                })
        })
}

/// The property name and the target of a body record whose one property names
/// the other body record.
fn companion_body(record: &[u8]) -> Option<(&str, u64)> {
    let mut at = crate::layout::indexed_design_record_header::LEN;
    if record.get(at..at.checked_add(9)?)? != [0; 9] || record.get(at + 9) != Some(&1) {
        return None;
    }
    at += 10;
    if View::u32_le_at(record, at)? != 1 {
        return None;
    }
    let (name, kind_at) = crate::bytes::lp_ascii_strict(record, at + 4, 1..=256)?;
    let (kind, reference_at) = crate::bytes::lp_ascii_strict(record, kind_at, 1..=256)?;
    if !matches!(name, "BASEFEAT_PM_BODY_REF" | "BASEFEAT_DM_BODY_REF")
        || kind != "PassiveRefMetaType"
    {
        return None;
    }
    let mut end = reference_at;
    let (target, _) = take_reference(record, &mut end)?.into_local()?;
    Some((name, target))
}

fn frame<'a>(
    stream: View<'a>,
    scope: &DesignParameterScope,
    body_count: usize,
) -> Option<View<'a>> {
    if scope.kind() != DesignFeatureKind::BaseFeature {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let paired = usize::try_from(scope.paired_byte_offset()).ok()?;
    let references = usize::try_from(scope.reference_count_offset()).ok()?;
    let mut frame = stream.child(start, paired)?.child(start, references)?;
    frame.skip(prefix::ZERO_RUN_8)?;
    if frame.take(prefix::BODY_COUNT_MARKER - prefix::ZERO_RUN_8)? != [0; 8]
        || frame.u8()? != 1
        || usize::try_from(frame.u32_le()?).ok()? != body_count.checked_mul(2)?
    {
        return None;
    }
    frame.child(frame.position(), references)
}

fn read_typed_entry(bytes: &[u8], cursor: &mut usize) -> Option<DesignBaseFeatureEntry<u64>> {
    let at = *cursor;
    let mut next = at;
    let (target, guid) = take_reference(bytes, &mut next)?.into_local()?;
    if next.checked_sub(at)? != TYPED_LOCAL_REFERENCE_LEN
        || !guid?.eq_ignore_ascii_case(BODY_PRESENTATION_TYPE_GUID)
    {
        return None;
    }
    let end = at.checked_add(typed_row::LEN)?;
    let field =
        local_reference_field(bytes.get(at.checked_add(typed_row::REFERENCE_FIELD)?..end)?)?;
    *cursor = end;
    Some(DesignBaseFeatureEntry {
        value: target,
        offset: u64_from_index(at + typed_row::REFERENCE_VALUE),
        field,
    })
}

#[cfg(test)]
mod tests {
    use super::{records_pair, DesignBaseFeatureEntry};
    use crate::metastream::IndexedRecordOffsets;
    use crate::records::presentation::BODY_PRESENTATION_TYPE_GUID;
    use crate::test_support::{indexed_header, typed_local_reference};

    const PM: &str = "BASEFEAT_PM_BODY_REF";
    const DM: &str = "BASEFEAT_DM_BODY_REF";

    #[test]
    fn body_runs_pair_when_the_records_of_each_pair_name_each_other() {
        let pairs = |rows: &[(u32, &str, &str, u32)]| {
            let mut bytes = Vec::new();
            for (index, name, kind, target) in rows {
                indexed_header(&mut bytes, *b"302", *index);
                bytes.extend_from_slice(&[0; 9]);
                bytes.push(1);
                bytes.extend_from_slice(&1_u32.to_le_bytes());
                for text in [name, kind] {
                    bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
                    bytes.extend_from_slice(text.as_bytes());
                }
                typed_local_reference(&mut bytes, u64::from(*target), BODY_PRESENTATION_TYPE_GUID);
            }
            let run = |values: [u64; 2]| {
                values.map(|value| DesignBaseFeatureEntry {
                    value,
                    offset: 0,
                    field: [0; 6],
                })
            };
            records_pair(
                &bytes,
                &IndexedRecordOffsets::build(&bytes),
                &run([71, 72]),
                &run([61, 62]),
            )
        };
        const KIND: &str = "PassiveRefMetaType";
        let named = [
            (71, PM, KIND, 61),
            (72, DM, KIND, 62),
            (61, DM, KIND, 71),
            (62, PM, KIND, 72),
        ];
        assert!(pairs(&named));
        for (at, row) in [
            (0, (71, PM, KIND, 62)),
            (2, (61, DM, KIND, 72)),
            (2, (61, PM, KIND, 71)),
            (1, (72, "BASEFEAT_BODY_REF", KIND, 62)),
            (1, (72, DM, "StrongRefMetaType", 62)),
        ] {
            let mut rows = named;
            rows[at] = row;
            assert!(!pairs(&rows), "{row:?}");
        }
        assert!(!pairs(&named[..3]));
    }
}
