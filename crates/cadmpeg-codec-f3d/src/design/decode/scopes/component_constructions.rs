// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{lp_ascii_strict, lp_utf16_bounded, take_reference};

use super::derived_instance::{relations, Relation};
use super::occurrence_transfer::scope_prefix;
use super::shared_frames::{marked_record_reference, rigid_transform_at};
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;

use crate::design::decode::text::relaxed_guid_end;
use crate::design::decode::text::{fixed_guid_end, fixed_utf16_ascii_eq};
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::assembly_features;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertConstruction;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::feature::assembly_features::DesignCopyPasteComponentOperation;
use cadmpeg_f3d_native::records::feature::patterns;
use cadmpeg_f3d_native::records::feature::patterns::DesignRectangularPatternInstances;
use cadmpeg_f3d_native::records::feature::scope;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::report::loss::LossNote;

use crate::layout::component_insert_prologue_end as prologue_end;
use crate::layout::component_insert_unflagged_scope_381_prefix as unflagged;
use crate::loss::F3dLossCode;
use crate::xref::insert_carrier::{insert_carrier, OccurrenceBaseVersion};

/// The type versions of a `Component Insert` with a stated member list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertVersion {
    V1,
    V2,
    V3,
}

impl InsertVersion {
    fn of(version: u32) -> Option<Self> {
        match version {
            1 => Some(Self::V1),
            2 => Some(Self::V2),
            3 => Some(Self::V3),
            _ => None,
        }
    }

    fn has_leading_word(self) -> bool {
        self != Self::V1
    }
}

/// Length from the feature ordinal to the paired header in the frame that a
/// document of the corpus stores.
const PROVEN_TAIL_LEN: u64 = 88;

/// The type versions that select the members of a `Component Insert` and of
/// the occurrence placement that it names.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct InsertVersions {
    pub(crate) scope: Option<u32>,
    pub(crate) occurrence_base: Option<u32>,
}

/// What a `Component Insert` scope and its records state.
#[derive(Default)]
pub(crate) struct ComponentInsertReading {
    pub(crate) construction: Option<DesignComponentInsertConstruction>,
    pub(crate) placement: Option<assembly_features::DesignComponentInsertPlacement>,
}

pub(crate) fn component_insert(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    versions: InsertVersions,
    losses: &mut Vec<LossNote>,
) -> ComponentInsertReading {
    let mut reading = ComponentInsertReading::default();
    if scope.kind() != scope::DesignFeatureKind::ComponentInsert
        || scope.reference_members().len() != 1
    {
        return reading;
    }
    let prologue = insert_prologue(bytes, scope, versions.scope.and_then(InsertVersion::of));
    let Some(prologue) = prologue else {
        return reading;
    };
    let base = versions.occurrence_base.and_then(OccurrenceBaseVersion::of);
    let has_proven_tail = scope
        .paired_byte_offset()
        .checked_sub(scope.feature_ordinal_offset())
        == Some(PROVEN_TAIL_LEN);
    let mut is_proven = prologue.is_proven && has_proven_tail;
    if let Some((construction, is_carrier_proven)) =
        component_insert_construction(bytes, records, scope, &prologue, base)
    {
        is_proven &= is_carrier_proven;
        reading.construction = Some(construction);
    } else {
        reading.placement = Some(assembly_features::DesignComponentInsertPlacement {
            occurrence_identity: prologue.occurrence_identity,
            matrix: prologue.matrix,
            carrier_record_index: unresolved_component_insert_carrier(bytes, records, scope),
        });
    }
    if !is_proven {
        let version = |value: Option<u32>| {
            value.map_or_else(|| "unknown".to_owned(), |value| value.to_string())
        };
        losses.push(F3dLossCode::FeatureComponentInsertFrameFormAssumed.note(format!(
            "{}: the Component Insert has type version {} and its occurrence placement has base type version {}; the form of these records is assumed (DR-4360).",
            scope.id,
            version(versions.scope),
            version(versions.occurrence_base),
        )));
    }
    reading
}

struct InsertPrologue {
    occurrence_identity: u64,
    matrix: Option<Located<SketchPlacementMatrix>>,
    /// Whether a document of the corpus shows this form for this version.
    is_proven: bool,
}

/// The members between the header of a `Component Insert` and its reference
/// table: the form of `version`, else the one other form that fits.
fn insert_prologue(
    bytes: &[u8],
    scope: &DesignParameterScope,
    version: Option<InsertVersion>,
) -> Option<InsertPrologue> {
    let stated = version.map(InsertVersion::has_leading_word);
    let read = |leading_word| read_insert_prologue(bytes, scope, leading_word);
    if let Some(prologue) = stated.and_then(read) {
        return Some(InsertPrologue {
            is_proven: prologue.is_proven && version == Some(InsertVersion::V3),
            ..prologue
        });
    }
    let others = [false, true].into_iter().filter(|it| Some(*it) != stated);
    let prologue =
        sole(others.filter_map(read)).or_else(|| read_unflagged_prologue(bytes, scope))?;
    Some(InsertPrologue {
        is_proven: false,
        ..prologue
    })
}

fn read_insert_prologue(
    bytes: &[u8],
    scope: &DesignParameterScope,
    leading_word: bool,
) -> Option<InsertPrologue> {
    let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
    let bytes = bytes.get(..table_at)?;
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let relation_record_index = *scope.reference_members().values().next()?;
    let (_, at) = lp_ascii_strict(bytes, start, 3..=3)?;
    if View::u64_le_at(bytes, at)? != u64::from(scope.record_index) {
        return None;
    }
    let (_, at) = lp_ascii_strict(bytes, at.checked_add(8)?, 0..=256)?;
    if bytes.get(at) != Some(&0) {
        return None;
    }
    let properties = PropertyBlock::read(bytes, at + 1)?;
    let mut at = properties.end();
    let zero_word = |at: &mut usize| {
        let word = View::u32_le_at(bytes, *at)?;
        *at += 4;
        (word == 0).then_some(())
    };
    if leading_word {
        zero_word(&mut at)?;
    }
    let occurrence_identity = View::u64_le_at(bytes, at)?;
    at += 8;
    zero_word(&mut at)?;
    let (target, type_guid) = take_reference(bytes, &mut at)?.into_local()?;
    let has_proven_members = type_guid.is_none() && properties.count() == 0;
    if target != u64::from(relation_record_index)
        || type_guid.is_some_and(|guid| {
            !guid.eq_ignore_ascii_case(assembly_features::DERIVED_INSTANCE_RELATION_TYPE_GUID)
        })
        || bytes.get(at) != Some(&1)
    {
        return None;
    }
    at += 1;
    let matrix = crate::xref::insert_carrier::placement(bytes, &mut at)?.matrix();
    if bytes.len().checked_sub(at)? != prologue_end::LEN - prologue_end::NULL_GUID {
        return None;
    }
    let zeros_at = fixed_utf16_ascii_eq(bytes, at, NULL_COMPONENT_INSERT_GUID);
    let has_proven_end =
        zeros_at.is_some_and(|zeros_at| bytes[zeros_at..].iter().all(|byte| *byte == 0));
    Some(InsertPrologue {
        occurrence_identity,
        matrix,
        is_proven: has_proven_members && has_proven_end,
    })
}

const NULL_COMPONENT_INSERT_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// The insertion that `prologue`, the relation and the occurrence placement
/// state together, and whether the form of that placement is proven.
fn component_insert_construction(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    prologue: &InsertPrologue,
    occurrence_base: Option<OccurrenceBaseVersion>,
) -> Option<(DesignComponentInsertConstruction, bool)> {
    let relation = insert_relation(bytes, records, scope)?;
    let carrier_record_index = u32::try_from(relation.step.carrier.0).ok()?;
    let offsets = records.offsets(carrier_record_index);
    let headers = &offsets[..offsets.partition_point(|offset| *offset < relation.at)];
    let only = match headers {
        [at] => Some(*at),
        _ => None,
    };
    let relation_record_index = *scope.reference_members().values().next()?;
    let scope_matrix = |carrier_offset| {
        prologue
            .matrix
            .map(|scope| assembly_features::DesignComponentInsertMatrix {
                scope,
                carrier_offset,
            })
    };
    let Some(carrier) = only
        .and_then(|at| insert_carrier(bytes, at, u64::from(carrier_record_index), occurrence_base))
    else {
        let (role, role_offset, matrix_at) = role_without_members(
            bytes,
            *headers.first()?,
            relation.at,
            carrier_record_index,
            prologue.matrix.map(|matrix| matrix.value),
            only.is_some(),
        )?;
        let construction = DesignComponentInsertConstruction {
            relation_record_index,
            carrier_record_index,
            occurrence_identity: Some(prologue.occurrence_identity),
            neutron_role: role,
            neutron_role_offset: u64_from_index(role_offset),
            occurrence_key: None,
            placement: scope_matrix(matrix_at.map(u64_from_index)),
            current: None,
        };
        return Some((construction, false));
    };
    let (repeated, current) = match (prologue.matrix, carrier.placement.matrix()) {
        (Some(inserted), Some(carried)) if carried.value.agrees_with(inserted.value) => {
            (Some(carried.offset), None)
        }
        (None, None) => (None, None),
        _ => (None, Some(carrier.placement.located())),
    };
    let construction = DesignComponentInsertConstruction {
        relation_record_index,
        carrier_record_index,
        occurrence_identity: Some(prologue.occurrence_identity),
        neutron_role: carrier.role,
        neutron_role_offset: u64_from_index(carrier.role_offset),
        occurrence_key: Some(carrier.occurrence_key),
        placement: scope_matrix(repeated),
        current,
    };
    Some((construction, carrier.is_proven))
}

/// The prologue of a 381-byte frame, which stores its matrix without the
/// identity flag.
fn read_unflagged_prologue(bytes: &[u8], scope: &DesignParameterScope) -> Option<InsertPrologue> {
    if scope.canonical_name_frame_length() != Some(assembly_features::UNFLAGGED_INSERT_FRAME_LENGTH)
    {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let relation_record_index = *scope.reference_members().values().next()?;
    if empty_prologue_end(bytes, start)? != start + unflagged::OCCURRENCE_IDENTITY
        || View::u32_le_at(bytes, start + unflagged::ZERO_AFTER_IDENTITY)? != 0
        || marked_record_reference(bytes, start + unflagged::RELATION_REFERENCE)?
            != relation_record_index
        || bytes.get(start + unflagged::PRESENCE) != Some(&1)
    {
        return None;
    }
    let transform_at = start + unflagged::TRANSFORM;
    Some(InsertPrologue {
        occurrence_identity: View::u64_le_at(bytes, start + unflagged::OCCURRENCE_IDENTITY)?,
        matrix: Some(Located {
            value: rigid_transform_at(bytes, transform_at)?,
            offset: u64_from_index(transform_at),
        }),
        is_proven: false,
    })
}

/// The role of a carrier without a member list that fits, with its offset: the
/// one beside a matrix equal to `transform`, with the offset of that matrix,
/// else the link name of its source document. Only the role after a matrix is
/// read when several headers have the record index of the carrier.
fn role_without_members(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    transform: Option<SketchPlacementMatrix>,
    is_only_header: bool,
) -> Option<(String, usize, Option<usize>)> {
    let after_matrix =
        transform.and_then(|it| matrix_led_carrier(bytes, carrier_at, relation_at, it));
    if after_matrix.is_none() && !is_only_header {
        return None;
    }
    let beside = after_matrix.or_else(|| {
        role_led_carrier(
            bytes,
            carrier_at,
            relation_at,
            carrier_record_index,
            transform?,
        )
    });
    if let Some((role, role_at, matrix_at)) = beside {
        return Some((role, role_at, Some(matrix_at)));
    }
    let bytes = bytes.get(..relation_at)?;
    let (role, role_at) = crate::xref::insert_carrier::source_link_name(
        bytes,
        carrier_at,
        carrier_record_index.into(),
    )?;
    Some((role, role_at, None))
}

/// The role that follows a matrix equal to `transform`.
fn matrix_led_carrier(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    transform: SketchPlacementMatrix,
) -> Option<(String, usize, usize)> {
    const AFTER_ROLE: [u8; 12] = [0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let first = carrier_at.checked_add(11)?;
    let matrices: Vec<_> = (first..relation_at)
        .filter(|&at| {
            rigid_transform_at(bytes, at).is_some_and(|stored| stored.agrees_with(transform))
        })
        .collect();
    let roles = (first..relation_at).filter(|&at| {
        fixed_guid_end(bytes, at).and_then(|end| bytes.get(end..end.checked_add(AFTER_ROLE.len())?))
            == Some(&AFTER_ROLE[..])
    });
    let (role_at, matrix_at) = sole(roles.flat_map(|role_at| {
        let before = matrices.iter().take_while(move |&&at| at < role_at);
        before.map(move |&at| (role_at, at))
    }))?;
    let role = lp_utf16_bounded(bytes, role_at, 36..=36)?.0;
    Some((role, role_at + 4, matrix_at))
}

/// The role of a carrier that stores it before a matrix equal to `transform`,
/// with the offsets of both.
fn role_led_carrier(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    transform: SketchPlacementMatrix,
) -> Option<(String, usize, usize)> {
    let mut placements = Vec::new();
    for at in carrier_at + 11..relation_at {
        let Some(after_role) = relaxed_guid_end(bytes, at) else {
            continue;
        };
        let matrix_at = after_role + 2;
        if bytes.get(after_role..matrix_at) == Some(&[0, 0])
            && rigid_transform_at(bytes, matrix_at)
                .is_some_and(|stored| stored.agrees_with(transform))
        {
            let role = lp_utf16_bounded(bytes, at, 36..=38)?.0;
            placements.push((role, at + 4, matrix_at));
        }
    }
    placements.extend(legacy_component_insert_placements(
        bytes,
        carrier_at,
        relation_at,
        carrier_record_index,
        transform,
    ));
    sole(placements.into_iter())
}

fn unresolved_component_insert_carrier(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
) -> Option<u32> {
    let relation = insert_relation(bytes, records, scope)?;
    u32::try_from(relation.step.carrier.0).ok()
}

/// The relation of a `Component Insert`. It precedes the scope and names it.
fn insert_relation<'a>(
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    scope: &'a DesignParameterScope,
) -> Option<Relation<'a>> {
    sole(relations(
        bytes,
        records,
        *scope.reference_members().values().next()?,
        usize::try_from(scope.byte_offset()).ok()?,
        |step| {
            let (target, type_guid) = step.scope;
            step.is_settled()
                && target == u64::from(scope.record_index)
                && type_guid.is_none_or(|guid| {
                    super::parameter_scope::family::from_type_guid(guid)
                        == Some(scope::DesignFeatureKind::ComponentInsert)
                })
                && step.names_placement()
        },
    ))
}

fn legacy_component_insert_placements(
    bytes: &[u8],
    carrier_at: usize,
    relation_at: usize,
    carrier_record_index: u32,
    transform: SketchPlacementMatrix,
) -> Vec<(String, usize, usize)> {
    let Some((class_tag, after_tag)) =
        lp_ascii_filtered_view(bytes, carrier_at, 3..=3, u8::is_ascii_digit)
    else {
        return Vec::new();
    };
    if class_tag != "288"
        || after_tag != carrier_at + 7
        || View::u32_le_at(bytes, after_tag) != Some(carrier_record_index)
    {
        return Vec::new();
    }
    let mut placements = Vec::new();
    for first_at in carrier_at + 11..relation_at {
        let Some(role_at) = fixed_guid_end(bytes, first_at) else {
            continue;
        };
        let Some(after_role) = fixed_guid_end(bytes, role_at) else {
            continue;
        };
        if bytes.get(after_role..after_role + 14)
            != Some(&[1, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0])
        {
            continue;
        }
        let Some(after_asset_guid) = fixed_guid_end(bytes, after_role + 14) else {
            continue;
        };
        let Some((asset_identity, after_asset_identity)) =
            lp_utf16_bounded(bytes, after_asset_guid + 1, 37..=256)
        else {
            continue;
        };
        if !asset_identity
            .split_once('_')
            .is_some_and(|(guid, locator)| {
                cadmpeg_f3d_native::bytes::is_guid_relaxed(guid) && locator.starts_with("urn:")
            })
            || bytes.get(after_asset_guid) != Some(&0)
            || bytes.get(after_asset_identity) != Some(&0)
        {
            continue;
        }
        let carrier_transform_at = after_asset_identity + 1;
        let after_transform = carrier_transform_at + 16 * 8;
        let Some((repeated_identity, after_repeated_identity)) =
            lp_utf16_bounded(bytes, after_transform + 4, 37..=256)
        else {
            continue;
        };
        if rigid_transform_at(bytes, carrier_transform_at)
            .is_some_and(|stored| stored.agrees_with(transform))
            && repeated_identity == asset_identity
            && bytes.get(after_transform..after_transform + 4) == Some(&[0; 4])
            && bytes.get(after_repeated_identity..relation_at)
                == Some(&[0, 1, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        {
            let Some((role, _)) = lp_utf16_bounded(bytes, role_at, 36..=36) else {
                continue;
            };
            placements.push((role, role_at + 4, carrier_transform_at));
        }
    }
    placements
}

pub(super) fn exact_copy_paste_component_operation(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> Result<Option<DesignCopyPasteComponentOperation>, CodecError> {
    if scope.kind() != scope::DesignFeatureKind::CopyPaste {
        return Ok(None);
    }
    let parsed = (|| {
        let stream = native_stream(&scope.id)?;
        let mut members = scope.reference_members().values().copied();
        let (Some(relation_record_index), None) = (members.next(), members.next()) else {
            return None;
        };
        let prefix = scope_prefix(bytes, scope, relation_record_index)?;
        let source_transform = prefix.source_transform?;
        let copied_transform = prefix.target_transform?;
        let relation = sole(relations(
            bytes,
            records,
            relation_record_index,
            usize::try_from(scope.byte_offset()).ok()?,
            |step| {
                step.is_settled()
                    && step.scope.0 == u64::from(scope.record_index)
                    && step.names_placement()
            },
        ))?;
        let copied_occurrence_record_index = u32::try_from(relation.step.carrier.0).ok()?;
        let copied = sole(occurrences.iter().filter(|occurrence| {
            native_stream(&occurrence.id) == Some(stream)
                && occurrence.record_index == copied_occurrence_record_index
                && occurrence.byte_offset() < u64_from_index(relation.at)
                && occurrence.stands_at(copied_transform)
        }))?;
        let older = || {
            occurrences.iter().filter(|occurrence| {
                native_stream(&occurrence.id) == Some(stream)
                    && occurrence.byte_offset() < copied.byte_offset()
                    && occurrence
                        .component_guid
                        .as_str()
                        .eq_ignore_ascii_case(copied.component_guid.as_str())
            })
        };
        let mut at_source = older()
            .filter(|occurrence| occurrence.stands_at(source_transform))
            .peekable();
        let source = if at_source.peek().is_some() {
            sole(at_source)
        } else {
            sole(older().filter(|occurrence| occurrence.transform().is_none()))
        }?;
        Some(Ok(DesignCopyPasteComponentOperation {
            relation_record_index,
            source_occurrence_record_index: source.record_index,
            copied_occurrence_record_index,
            component_guid: copied.component_guid.clone(),
            source_occurrence_guid: source.occurrence_guid.clone(),
            copied_occurrence_guid: copied.occurrence_guid.clone(),
            source_transform,
            source_transform_offset: prefix.source_matrix_at.map(u64_from_index),
            copied_transform,
            copied_transform_offset: prefix.target_matrix_at.map(u64_from_index),
        }))
    })();
    parsed.transpose()
}

pub(super) fn bind_component_pattern_occurrences(
    scope: &mut DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> Result<(), CodecError> {
    let Some(stream) = native_stream(&scope.id) else {
        return Ok(());
    };
    let byte_offset = scope.byte_offset();
    let Some(instances) = scope
        .rectangular_pattern_construction()
        .and_then(|construction| construction.instances())
    else {
        return Ok(());
    };
    let mut component_guid = None;
    for (ordinal, frame) in instances.frames().enumerate().skip(1) {
        let expected_ordinal = u32::try_from(ordinal)
            .ok()
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| CodecError::malformed("F3D pattern occurrence ordinal exceeds u32"))?;
        let Some(candidate) =
            unique_pattern_occurrence(stream, frame, expected_ordinal, occurrences)
        else {
            return Ok(());
        };
        if let Some(first_guid) = component_guid {
            if !candidate
                .component_guid
                .as_str()
                .eq_ignore_ascii_case(first_guid)
            {
                return Ok(());
            }
        } else {
            component_guid = Some(candidate.component_guid.as_str());
        }
    }
    let Some(component_guid) = component_guid else {
        return Ok(());
    };
    let Some(seed) = sole(occurrences.iter().filter(|occurrence| {
        native_stream(&occurrence.id) == Some(stream)
            && occurrence.byte_offset() < byte_offset
            && occurrence
                .component_guid
                .as_str()
                .eq_ignore_ascii_case(component_guid)
            && matches!(
                occurrence.placement(),
                assembly_features::DesignComponentOccurrencePlacement::Base
            )
    })) else {
        return Ok(());
    };
    let Some(seed_frame) = instances.frames().next().copied() else {
        return Ok(());
    };
    let mut generated = Vec::new();
    for (ordinal, frame) in instances.frames().enumerate().skip(1) {
        let expected_ordinal = u32::try_from(ordinal)
            .ok()
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| CodecError::malformed("F3D pattern occurrence ordinal exceeds u32"))?;
        let candidate = unique_pattern_occurrence(stream, frame, expected_ordinal, occurrences)
            .ok_or_else(|| {
                CodecError::malformed("F3D pattern occurrence changed during binding")
            })?;
        generated.push(patterns::DesignPatternComponentInstance {
            instance: *frame,
            occurrence_guid: candidate.occurrence_guid.clone(),
        });
    }
    let bound = DesignRectangularPatternInstances::Components {
        component_guid: seed.component_guid.clone(),
        seed: patterns::DesignPatternComponentInstance {
            instance: seed_frame,
            occurrence_guid: seed.occurrence_guid.clone(),
        },
        generated,
    };
    if let Some(construction) = scope.rectangular_pattern_construction_mut() {
        construction
            .try_set_instances(Some(bound))
            .map_err(CodecError::malformed)?;
    }
    Ok(())
}

fn unique_pattern_occurrence<'a>(
    stream: &str,
    frame: &patterns::DesignPatternInstance,
    ordinal: u32,
    occurrences: &'a [DesignComponentOccurrence],
) -> Option<&'a DesignComponentOccurrence> {
    sole(occurrences.iter().filter(|occurrence| {
        native_stream(&occurrence.id) == Some(stream)
            && occurrence.transform().map(|frame| frame.offset) == Some(frame.transform.offset)
            && occurrence.occurrence_ordinal() == ordinal
    }))
}
