// SPDX-License-Identifier: Apache-2.0
//! Synthetic `Component Insert` carriers, relations and scope frames, and the
//! reading of one.

use cadmpeg_core::decode::u64_from_index;

use super::{indexed_header, occurrence_reference, typed_local_reference};
use crate::design::decode::scopes::component_constructions::{
    component_insert, ComponentInsertReading, InsertVersions,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(crate) const ROLE: &str = "b2231f72-46dc-40fa-b8e8-10cd208d7df8";
pub(crate) const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
pub(crate) const TRANSFORM: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 2.5],
    [0.0, 0.0, 0.0, 1.0],
];

pub(crate) const MOVED: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 4.0],
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 2.5],
    [0.0, 0.0, 0.0, 1.0],
];
pub(crate) const CARRIER: u32 = 10;
pub(crate) const RELATION: u32 = 20;
pub(crate) const SCOPE: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TargetForm {
    Occurrence,
    Document,
}

impl TargetForm {
    fn bytes(self) -> Vec<u8> {
        const COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
        match self {
            Self::Occurrence => {
                let mut bytes = occurrence_reference(159, 0x0102_0304_0506_0708, COMPONENT);
                bytes.push(0);
                bytes
            }
            Self::Document => super::typed_cross_document_reference(159, COMPONENT, ROLE),
        }
    }
}

fn push_placement(bytes: &mut Vec<u8>, matrix: Option<[[f64; 4]; 4]>) {
    bytes.push(u8::from(matrix.is_none()));
    for value in matrix.into_iter().flatten().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The members of version 11 without the placement at the insertion, with the
/// zero control word of an attributed legacy placement (f3d.md §1.4).
pub(crate) const ATTRIBUTED: u32 = 0;

/// The occurrence placement `record` with the members of version `base` of its
/// base type (f3d.md, Component Insert), or of [`ATTRIBUTED`].
pub(crate) fn insert_carrier(
    record: u32,
    base: u32,
    target: TargetForm,
    role: &str,
    matrix: Option<[[f64; 4]; 4]>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"298", record);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend(target.bytes());
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    let empty_block = [1, 0, 0, 0, 0];
    match base {
        11 => bytes.extend(empty_block.into_iter().chain([1, 0])),
        ATTRIBUTED => bytes.extend(empty_block.into_iter().chain([0, 0])),
        _ => bytes.push(0),
    }
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    if base == 11 {
        push_placement(&mut bytes, Some(TRANSFORM));
    }
    for guid in [CARRIER_GUID, OCCURRENCE_KEY] {
        bytes.extend(cadmpeg_f3d_native::bytes::lp_utf16_bytes(guid).unwrap());
    }
    if matches!(base, 11 | ATTRIBUTED) {
        bytes.push(1);
        bytes.extend_from_slice(&17_u64.to_le_bytes());
        bytes.extend_from_slice(&[0, 1]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
    }
    if base != 5 {
        bytes.push(0);
    }
    bytes.extend(target.bytes());
    push_placement(&mut bytes, matrix);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend(cadmpeg_f3d_native::bytes::lp_utf16_bytes(role).unwrap());
    bytes.push(0);
    bytes.extend(super::local_reference(4));
    bytes
}

pub(crate) const CARRIER_GUID: &str = "11111111-2222-3333-4444-555555555555";
pub(crate) const OCCURRENCE_KEY: &str = "66666666-7777-8888-9999-aaaaaaaaaaaa";

pub(crate) const COMPONENT_INSERT_TYPE_GUID: &str = "428B5C6E-8F2C-42D7-83B7-2C09BD91F83E";
pub(crate) const COMPANION_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";

pub(crate) fn typed_reference(bytes: &mut Vec<u8>, target: u32, type_guid: &str) {
    typed_local_reference(bytes, u64::from(target), type_guid);
}

pub(crate) fn typed_relation(carrier_type: &str, scope_type: &str, scope: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"351", 20);
    bytes.extend_from_slice(&[0; 10]);
    typed_reference(&mut bytes, 10, carrier_type);
    bytes.extend_from_slice(&[0, 0]);
    typed_reference(&mut bytes, 21, COMPANION_TYPE_GUID);
    bytes.push(0);
    typed_reference(&mut bytes, scope, scope_type);
    indexed_header(&mut bytes, *b"266", 20);
    bytes
}

pub(crate) const IDENTITY: u64 = 0x1122_3344_5566_7788;

/// A `Component Insert` scope and the relation that it names.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Form {
    /// The zero word before the occurrence identity, from type version 2 on.
    pub(crate) leading_word: bool,
    /// A property block that is present and empty.
    pub(crate) marked: bool,
    /// References with inline type GUIDs.
    pub(crate) typed: bool,
    pub(crate) matrix: Option<[[f64; 4]; 4]>,
    pub(crate) tail: usize,
}

pub(crate) const MATRIX_FORM: Form = Form {
    leading_word: true,
    marked: true,
    typed: false,
    matrix: Some(TRANSFORM),
    tail: 88,
};

fn plain_relation(member_byte: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"304", RELATION);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend(super::local_reference(u64::from(CARRIER)));
    bytes.extend_from_slice(if member_byte { &[1, 0, 0] } else { &[0, 0] });
    bytes.extend(super::local_reference(11));
    bytes.push(0);
    bytes.extend(super::local_reference(u64::from(SCOPE)));
    bytes
}

/// `carrier`, a relation, a scope of `form`, and the offset of the relation.
pub(crate) fn fixture(carrier: &[u8], form: Form) -> (Vec<u8>, DesignParameterScope, u64) {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
    };
    let mut bytes = carrier.to_vec();
    let relation_at = u64_from_index(bytes.len());
    if form.typed {
        bytes.extend(typed_relation(
            OCCURRENCE_PLACEMENT_TYPE_GUID,
            COMPONENT_INSERT_TYPE_GUID,
            SCOPE,
        ));
    } else {
        bytes.extend(plain_relation(form.leading_word));
        indexed_header(&mut bytes, *b"260", RELATION);
    }
    let mut reference = Vec::new();
    if form.typed {
        typed_reference(
            &mut reference,
            RELATION,
            DERIVED_INSTANCE_RELATION_TYPE_GUID,
        );
    } else {
        reference.extend(super::local_reference(u64::from(RELATION)));
    }
    let mut prologue = vec![0; 9];
    prologue.push(u8::from(form.marked));
    if form.marked {
        prologue.extend_from_slice(&[0; 4]);
    }
    if form.leading_word {
        prologue.extend_from_slice(&[0; 4]);
    }
    prologue.extend_from_slice(&IDENTITY.to_le_bytes());
    prologue.extend_from_slice(&[0; 4]);
    prologue.extend_from_slice(&reference);
    prologue.push(1);
    push_placement(&mut prologue, form.matrix);
    prologue.extend(cadmpeg_f3d_native::bytes::lp_utf16_bytes(NULL_GUID).unwrap());
    let (scope, _) = push_scope(&mut bytes, *b"388", &prologue, &reference, form.tail);
    (bytes, scope, relation_at)
}

pub(crate) fn push_scope(
    bytes: &mut Vec<u8>,
    class_tag: [u8; 3],
    prologue: &[u8],
    reference: &[u8],
    tail: usize,
) -> (DesignParameterScope, usize) {
    push_scope_with(
        bytes,
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::ComponentInsert,
        class_tag,
        prologue,
        &[(20, reference.to_vec())],
        tail,
    )
}

pub(crate) fn push_scope_with(
    bytes: &mut Vec<u8>,
    kind: cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    class_tag: [u8; 3],
    prologue: &[u8],
    references: &[(u32, Vec<u8>)],
    tail: usize,
) -> (DesignParameterScope, usize) {
    let scope_at = bytes.len();
    indexed_header(bytes, class_tag, 30);
    bytes.extend_from_slice(prologue);
    bytes.extend_from_slice(&[0; 3]);
    let reference_count_at = bytes.len();
    bytes.extend_from_slice(&u32::try_from(references.len()).unwrap().to_le_bytes());
    let mut reference_offsets = Vec::new();
    for (_, reference) in references {
        reference_offsets.push(u64_from_index(bytes.len() + 1));
        bytes.extend_from_slice(reference);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    let kind_at = bytes.len();
    bytes.extend("Component Insert".encode_utf16().flat_map(u16::to_le_bytes));
    let ordinal_at = bytes.len();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.resize(ordinal_at + tail, 0);
    let frame_length = bytes.len() - scope_at;
    indexed_header(bytes, *b"260", 30);
    let scope = DesignParameterScope::try_new(
        cadmpeg_f3d_native::records::feature::scope::DesignParameterScopeDraft {
            id: "f3d:Design/BulkStream.dat:design-parameter-scope#30".into(),
            byte_offset: u64_from_index(scope_at),
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                String::from_utf8(class_tag.to_vec()).unwrap(),
            )
            .unwrap(),
            record_index: 30,
            frame_length: u64_from_index(frame_length),
            kind_offset: u64_from_index(kind_at),
            feature_ordinal: std::num::NonZeroU32::MIN,
            feature_ordinal_offset: u64_from_index(ordinal_at),
            label: None,
            history_state_id: None,
            previous_history_state_id: None,
            previous_history_state_id_offset: None,
            reference_count_offset: u64_from_index(reference_count_at),
            reference_members: cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
                references.iter().map(|(target, _)| *target).collect(),
                reference_offsets,
                "reference_members",
            )
            .unwrap(),
            payload: kind.try_into().unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "260".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: u64_from_index(scope_at + frame_length),
        },
    )
    .unwrap();
    (scope, scope_at)
}

/// The reading of `scope` with the type versions `(scope, occurrence base)`,
/// and whether it charges the assumed frame form.
pub(crate) fn read(
    bytes: &[u8],
    scope: &DesignParameterScope,
    versions: (Option<u32>, Option<u32>),
) -> (ComponentInsertReading, bool) {
    let mut losses = Vec::new();
    let reading = component_insert(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
        InsertVersions {
            scope: versions.0,
            occurrence_base: versions.1,
        },
        &mut losses,
    );
    let code = crate::loss::F3dLossCode::FeatureComponentInsertFrameFormAssumed.kind();
    assert!(losses.iter().all(|loss| loss.code == code) && losses.len() < 2);
    (reading, !losses.is_empty())
}
